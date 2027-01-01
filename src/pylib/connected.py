"""Read live local sessions. Loaded with the migration and usage readers under -I -S.
Only selected threads and opted-in shares return message text.
"""
import itertools


def file_stamp(st):
    return digest(st.st_dev, st.st_ino, st.st_size, st.st_mtime_ns)


def version_of(path):
    return file_stamp(path.stat())


# Most bytes in a large Codex log are compactions, reasoning and tool records.
# Recognize the native envelope only. Fall back to JSON for other layouts.
_ENVELOPE = re.compile(rb'^\{"timestamp":"[^"\\]{1,64}",(?:"ordinal":\d+,)?"type":"(\w+)","payload":\{"(?:type":"(\w+)")?')


def codex_skip(line, preview):
    fields = _ENVELOPE.match(line, 0, 256)
    if not fields:
        return False
    tag, kind = fields.groups()
    if tag == b"response_item":
        if kind in (b"function_call", b"function_call_output", b"tool_use", b"tool_result"):
            return preview
        return kind is not None and kind != b"message"
    if tag == b"event_msg":
        if kind == b"item_completed":
            return preview or b'McpToolCall' not in line
        return kind is not None and kind not in (b"task_started", b"user_message", b"agent_message")
    return tag in (b"compacted", b"token_usage_record", b"world_state")


def json_rows(path, preview=False, end=None, *, codex=False, snapshot=None, project_entry=None):
    with path.open("rb", buffering=256*1024) as f:
        if snapshot is not None:
            end = snapshot.st_size
            if not os.path.samestat(snapshot, os.fstat(f.fileno())):
                raise ValueError("Session replaced")
        offset = 0
        while end is None or offset < end:
            limit = 64 * 1024 * 1024 + 1
            if snapshot is not None:
                limit = min(limit, end-offset)
            if preview:
                limit = min(limit, 2 * 1024 * 1024 - offset)
                if not limit:
                    return
            line = f.readline(limit)
            if not line:
                if end is not None:
                    raise ValueError("Incomplete history prefix")
                break
            offset += len(line)
            if end is not None and offset > end:
                raise ValueError("Invalid history boundary")
            if len(line) > 64 * 1024 * 1024:
                raise ValueError("large line")
            if codex and line.endswith(b"\n") and codex_skip(line, preview):
                continue
            if project_entry is not None and blank_project_record(line):
                project_entry["recovered"] = True
                continue
            if not line.strip():
                continue
            try:
                obj = json.loads(line)
            except (ValueError, UnicodeError):
                if not line.endswith(b"\n") and preview:
                    return
                raise
            if isinstance(obj, dict):
                yield obj


def check_snapshot(path, before, stamp, entry):
    # An active writer can append several times while we are reading. Show
    # the completed prefix and schedule another pass using the older stamp.
    after = path.stat()
    if file_stamp(after) == stamp:
        return
    if os.path.samestat(before, after) and after.st_size > before.st_size:
        entry["catching_up"] = True
        return
    raise ValueError("Session replaced or rewritten")


def claude_name(path):
    # The rename event is usually the last record, even on very large chats.
    with path.open("rb") as f:
        start = max(0, f.seek(0,2) - 65536)
        f.seek(start)
        lines = f.read(65536).splitlines()
    fallback = ""
    for line in reversed(lines[int(start > 0):]):
        if b'"custom-title"' not in line and b'"ai-title"' not in line:
            continue
        with contextlib.suppress(ValueError, UnicodeError):
            row = json.loads(line)
            if not isinstance(row,dict):
                continue
            if row.get("type") == "custom-title" and (title := readable_title(row.get("customTitle"))):
                return title
            if row.get("type") == "ai-title":
                fallback = fallback or readable_title(row.get("aiTitle"))
    return fallback


def claude_request_id(text):
    # Same wake can be delivered to many sessions. Never group by title alone.
    if not text.lstrip().startswith("<wake") or len(text)>65536:
        return ""
    import xml.etree.ElementTree as xml
    try:
        project = xml.fromstring(text).find("project")
        if project is not None and project.get("id"):
            for msg in project.iter("message"):
                if msg.get("from")=="human" and msg.get("trigger")=="true" and msg.get("id"):
                    return digest("request",project.get("id"),msg.get("id"))
    except (xml.ParseError, ValueError):
        pass
    return ""


def header(kind, path, names):
    family = ""
    channel = parent = relation = ""
    project_session = False
    folder, sid, title, first, model = "", "", "", "", ""
    for row in json_rows(path, True, codex=kind=="codex"):
        data = row.get("payload") or {}
        tag = row.get("type")
        if kind == "codex":
            if tag == "session_meta":
                source = data.get("source")
                if data.get("thread_source") == "guardian_review" or (
                        isinstance(source,dict) and source.get("subagent",{}).get("other") == "guardian_review"):
                    return
                sid = data.get("id")
                spawn = source.get("subagent") if isinstance(source, dict) else None
                spawn = spawn.get("thread_spawn") if isinstance(spawn, dict) else None
                if isinstance(spawn, dict):
                    parent = project_id(spawn.get("parent_thread_id"))
                    relation = "Subagent"
                elif data.get("forked_from_id"):
                    parent = project_id(data.get("forked_from_id"))
                    relation = "Branch"
                folder = data.get("cwd") or ""
                title = readable_title(names.get(sid)) or readable_title(data.get("title"))
            elif tag == "turn_context":
                model = data.get("model") or model
            elif data.get("type") == "user_message":
                first = first or request_title(data.get("message"))
            elif data.get("role") == "user":
                first = first or request_title(body(data.get("content")))
        else:
            project_session |= row.get("projectsSession") is True
            if row.get("isSidechain") or row.get("isMeta"):
                continue
            sid = sid or row.get("sessionId")
            folder = folder or row.get("cwd")
            if tag in ("custom-title","ai-title"):
                title = readable_title(row.get("customTitle") or row.get("aiTitle")) or title
            if tag == "user":
                text = body((row.get("message") or {}).get("content"))
                channel = channel or wake_channel(row, text)
                family = family or claude_request_id(text)
                first = first or request_title(text)
        if first and first.startswith(CONTROL):
            first = ""
        if sid and (first or title) and (folder or kind=="codex"):
            break
    if sid:
        if kind == "claude-code":
            # Some workers receive assignment and tool calls before the
            # first human turn, beyond the regular 2 MiB title preview.
            if project_session and not channel:
                for row in project_records(path, path.stat(), sid):
                    if row.get("type") == "user" and row.get("projectsUserTurn"):
                        text = body((row.get("message") or {}).get("content"))
                        channel = wake_channel(row, text)
                        if channel:
                            family = claude_request_id(text)
                            first = request_title(text) or first
                            break
            title = claude_name(path) or title
        return dict(id=sid, title=title or first, cwd=folder, model=model, family=family,
                    channel=channel, parent=parent, relation=relation)


def metadata(kind, root, meta, stamp, time, archived=False):
    sid = meta.get("id")
    if not isinstance(sid,str) or not 1 <= len(sid) <= 150 or not sid.isprintable():
        return
    folder = meta.get("cwd") or meta.get("directory") or ""
    if not isinstance(folder,str) or len(folder)>4096 or not folder.isprintable():
        folder = ""
    if os.name=="nt" and folder.startswith("\\\\?\\") and re.match(r"^[A-Za-z]:[\\/]",folder[4:]):
        folder=folder[4:]
    # Group by full path. Never turn a harness working directory into a trusted project.
    project_name = folder.replace("\\","/").rstrip("/").rsplit("/",1)[-1]
    return dict(key=digest(kind,str(root),sid),kind=kind,sid=sid,folder=folder,family=meta.get("family",""),
                timeline=channel_key(meta.get("channel"), folder),
                parent=digest(kind,str(root),meta["parent"]) if meta.get("parent") else "",
                relation=meta.get("relation",""),
                project=label(project_name or meta.get("project_id")) or "Unassigned",
                title=label(meta.get("title"))[:110] or "Untitled conversation",
                model=label(meta.get("model")),stamp=stamp,updated=time,archived=bool(archived))


def materialize(entry, messages):
    lines = list(visible(messages))
    if not any(line["role"]=="user" for line in lines):
        raise ValueError("empty")
    if sum(len(x["content"].encode()) for x in lines)>32*1024*1024:
        raise ValueError("too large")
    entry["revision"] = digest(entry["key"],entry["folder"],lines)
    if request["loaded"].get(entry["key"]) != entry["revision"]:
        entry["lines"] = lines


def codex_ancestors(meta, root, paths, seen, budget=LIMIT):
    """Resolve a paginated fork strictly within the indexed local library."""
    base = meta.get("history_base")
    if not base:
        return
    sid = base.get("thread_id")
    end = base.get("end_byte_offset")
    ordinal = base.get("end_ordinal_exclusive")
    if (meta.get("history_mode") != "paginated" or not isinstance(sid, str)
            or sid != meta.get("forked_from_id") or sid in seen
            or len(seen) > 8 or type(end) is not int or not 0 < end <= budget
            or type(ordinal) is not int or ordinal != meta.get("forked_from_ordinal_exclusive")):
        raise ValueError("Invalid history base")
    path = paths.get(digest("codex", str(root), sid))
    if not path or not regular(path):
        raise ValueError("Parent unavailable")
    records = json_rows(path, end=end)
    first = next(records, {})
    parent = first.get("payload", {})
    if first.get("type") != "session_meta" or parent.get("id") != sid:
        raise ValueError("Parent changed")
    yield from codex_ancestors(parent, root, paths, seen | {sid}, budget - end)
    last = None
    for row in itertools.chain([first], records):
        last = row.get("ordinal")
        if type(last) is not int or last >= ordinal:
            raise ValueError("Invalid parent ordinal")
        yield row
    if last != ordinal - 1:
        raise ValueError("Incomplete parent history")


def local_codex_history(records, root, paths, entry):
    """Parent text is for local display only. Never fold it into shared lines."""
    first = next(records, None)
    if first is None:
        return
    meta = first.get("payload") or {}
    prior = {}
    if first.get("type") == "session_meta" and meta.get("history_base"):
        try:
            ancestors = codex_ancestors(meta, root, paths, {entry["sid"]})
            chat = transcript("codex", None, {}, records=delegated_rows(ancestors, "codex", prior))
            lines = list(visible(chat["messages"]))
            if sum(len(line["content"].encode()) for line in lines) > 32*1024*1024:
                raise ValueError("Parent too large")
            entry["inherited"] = lines
        except (ValueError, OSError, TypeError, AttributeError, RecursionError):
            entry["history_gap"] = True
            prior.clear()
    yield from delegated_rows(itertools.chain([first], records), "codex", entry)
    if prior.get("delegates"):
        own = entry["delegates"]
        entry["delegates"] = (prior["delegates"] + own)[-64:]
        entry["inherited_jobs"] = len(entry["delegates"]) - len(own)


def delegate_reply(call, result, failed, error=None):
    if isinstance(result, dict):
        failed = failed or result.get("isError") or result.get("is_error")
        result = result.get("content")
    try:
        answer = body(result)
    except (TypeError, AttributeError):
        answer = ""
    if isinstance(error, dict):
        error = error.get("message")
    if not answer and failed and isinstance(error, str):
        answer = error
    call.update(answer=answer[:32000], failed=bool(failed))


def delegated_rows(rows, kind, entry):
    """Display-only native activity. Never materialize it as transcript lines."""
    offset = 0
    activity = {}
    posts = {}
    post_bytes = 0
    calls = {}
    completed = set()
    tool = "mcp__spindle_session__spindle_delegate"
    for row in rows:
        yield row
        if row.get("isMeta") or row.get("isSidechain"):
            continue
        tag = row.get("type")
        if kind == "claude-code" and tag in ("user", "assistant"):
            message = row.get("message") or {}
            parts = message.get("content")
            if next(visible([message]), None):
                offset += 1
        elif kind == "codex" and tag == "response_item":
            parts = [row.get("payload")]
        elif kind == "codex" and tag == "event_msg":
            event = row.get("payload")
            if not isinstance(event, dict) or event.get("type") != "item_completed":
                continue
            item = event.get("item")
            if (not isinstance(item, dict) or item.get("type") != "McpToolCall"
                    or item.get("server") != "spindle_session" or item.get("tool") != "spindle_delegate"):
                continue
            parts = [item]
        else:
            continue  # Includes Claude's duplicate API request records
        for item in parts if isinstance(parts, list) else ():
            if not isinstance(item, dict):
                continue
            code = item.get("type")
            native = tag == "event_msg"
            agent = False
            if kind == "claude-code" and code == "tool_use":
                name = item.get("name")
                agent = name in ("Task","Agent")
                if not agent and name != tool:
                    # Count tool use, without retaining input, output or thinking.
                    if len(activity) < 8192:
                        activity.setdefault(offset,dict(at=offset, tools=0, posts=[]))["tools"] += 1
                    ident = item.get("id")
                    args = item.get("input")
                    if (name=="mcp__hearthbot__post_message" and isinstance(args,dict)
                            and isinstance(ident,str) and 0<len(ident)<=256 and len(posts)<64
                            and isinstance(args.get("text"),str)):
                        posts[ident] = (offset,clean(args["text"][:32000]))
                    continue
            if native or agent or (code in ("tool_use", "function_call") and item.get("name") == tool):
                key = item.get("id") if native else item.get("call_id") or item.get("id")
                if not isinstance(key, str) or not 0 < len(key) <= 256 or key in completed:
                    continue
                args = item.get("arguments") if native else item.get("input") or item.get("arguments")
                if isinstance(args, str):
                    try:
                        args = json.loads(args)
                    except (ValueError, RecursionError):
                        continue
                if agent and isinstance(args,dict):
                    args = dict(model=args.get("subagent_type") or "Agent",
                                task=args.get("description") or args.get("prompt"))
                if (not isinstance(args, dict) or not isinstance(args.get("task"), str)
                        or not isinstance(args.get("model"), str)):
                    continue
                if key not in calls and len(calls) >= 64:
                    oldest = next(iter(calls))
                    del calls[oldest]
                    completed.discard(oldest)
                if native or key not in calls:
                    calls[key] = dict(model=args["model"][:160], task=args["task"][:6000],
                                      answer="", failed=False)
                    if kind=="claude-code":
                        calls[key].update(at=offset, native_agent=agent)
                        calls[key]["task"] = clean(calls[key]["task"])
                if native:
                    # The completed event has both halves. A duplicate legacy pair
                    # must not replace its answer or clear its failure status.
                    failed = item.get("status") != "completed" or item.get("error")
                    delegate_reply(calls[key], item.get("result"), failed, item.get("error"))
                    completed.add(key)
            elif code in ("tool_result", "function_call_output"):
                key = item.get("tool_use_id") or item.get("call_id")
                if isinstance(key,str) and key in posts:
                    at,post = posts.pop(key)
                    if not item.get("is_error") and post and post_bytes<2*1024*1024 and len(activity)<8192:
                        activity.setdefault(at,dict(at=at, tools=0, posts=[]))["posts"].append(post)
                        post_bytes += len(post.encode())
                if isinstance(key, str) and key in calls and key not in completed:
                    result = item.get("content", item.get("output"))
                    if calls[key].get("native_agent") and isinstance(row.get("toolUseResult"),dict):
                        result = row["toolUseResult"].get("content") or result
                    delegate_reply(calls[key], result, item.get("is_error"))
                    if kind=="claude-code":
                        calls[key]["answer"] = clean(calls[key]["answer"])
    if kind=="claude-code":
        entry["activity"] = list(activity.values())
    entry["delegates"] = list(calls.values())


def needs_text(book, key, entry):
    if request["stamps"].get(key) == entry["stamp"] and request["loaded"].get(key):
        entry["revision"] = request["loaded"][key]
        return False
    if key not in wanted and (book["_count"] >= 64 or book["_bytes"] >= 8*1024*1024):
        book["remaining"] += 1
        entry.pop("revision", None)
        return False
    return True


def count_background(book, key, entry):
    if key not in wanted and "lines" in entry:
        size = len(json.dumps(entry["lines"],ensure_ascii=False,separators=(",",":")).encode())
        if size > 32*1024*1024:
            entry.pop("lines")
            raise ValueError("too large to share")
        book["_bytes"] += size
        book["_count"] += 1


def focus_paths(kind, root, sid):
    # Only search the normal library tree. A session ID from an import is
    # never interpreted as a pathname, regular expression or glob.
    def visit(folder, depth, files):
        if not regular(folder, True):
            return
        with os.scandir(folder) as it:
            for child in it:
                if depth and child.is_dir(follow_symlinks=False):
                    yield from visit(Path(child.path), depth-1, True)
                elif files and child.name.endswith(".jsonl") and (
                        child.name[:-6] == sid or child.name[:-6].endswith("-"+sid)):
                    path = Path(child.path)
                    if regular(path):
                        yield path
    if kind == "codex":
        yield from visit(root/"sessions", 4, True)
        yield from visit(root/"archived_sessions", 0, True)
    elif regular(root/"projects", True):
        yield from visit(root/"projects", 1, False)
    elif root.name.casefold() == "projects":
        yield from visit(root, 1, False)
    elif root.name.casefold() not in ("subagents", ".claude"):
        yield from visit(root, 0, True)


def file_sessions(kind,root,book):
    names = {}
    focus = request.get("focus")
    if not focus and kind == "codex" and regular(root/"session_index.jsonl"):
        with contextlib.suppress(OSError, ValueError):
            for row in json_rows(root/"session_index.jsonl"):
                if row.get("thread_name") and isinstance(row.get("id"),str):
                    names[row["id"]] = label(row["thread_name"])
    listing = book["entries"]
    paths = {}
    candidates = focus_paths(kind, root, focus) if focus else session_paths_for(kind, root)
    if request.get("project_ids") is not None:
        # Only enumerate native library files. Imported IDs are never paths.
        # Include siblings for new continuations, then match by channel ID.
        ids = set(request["project_ids"])
        candidates = list(candidates)
        folders = {p.parent for p in candidates if kind == "claude-code" and p.stem in ids}
        candidates = (p for p in candidates if p.parent in folders)
    for path in candidates:
        try:
            fid = digest(str(path))
            stamp = version_of(path)
            entry = request["index"].get(fid)
            if not entry or entry["stamp"] != stamp or (
                    entry.get("title") != "Untitled conversation" and not readable_title(entry.get("title"))):
                meta = header(kind,path,names)
                if not meta:
                    continue
                entry = metadata(kind,root,meta,stamp,int(path.stat().st_mtime),
                                 path.parent.name=="archived_sessions")
                if not entry:
                    continue
                entry["fid"] = fid
            if focus and entry["sid"] != focus:
                continue
            if readable_title(names.get(entry["sid"])):
                entry["title"] = names[entry["sid"]][:110]
            key = entry["key"]
            before = listing.get(key)
            if before and (not before["archived"],before["updated"]) >= (
                    not entry["archived"],entry["updated"]):
                continue
            listing[key] = entry
            paths[key] = path
        except (ValueError, OSError, TypeError, AttributeError, RecursionError):
            book["skipped"] += 1
    timeline = request.get("selected", "")
    if kind == "claude-code" and not focus and timeline.startswith("timeline:"):
        assemble_project(book, paths, timeline, request.get("project_cache") or {})
    if focus:
        # Rust falls back to normal discovery for nonstandard filenames.
        request["selected"] = digest(kind, str(root), focus)
        wanted.add(request["selected"])
    # Keep the foreground thread responsive. A bulk scan adds a bounded batch
    # of new or changed transcripts across all providers, newest first.
    bulk = kind in request.get("bulk", ())
    keys = paths.keys() if bulk else paths.keys() & wanted
    for key in sorted(keys, key=lambda k: (k not in wanted, -listing[k]["updated"], k)):
        entry = listing[key]
        path = paths[key]
        if entry.get("recovered") and (key != request.get("selected") or
                                       request["stamps"].get(key) == entry["stamp"]):
            continue
        if not needs_text(book, key, entry):
            continue
        try:
            snapshot = path.stat()
            entry["stamp"] = file_stamp(snapshot)
            entry["updated"] = int(snapshot.st_mtime)
            records = json_rows(path, codex=kind=="codex", snapshot=snapshot,
                                project_entry=entry if entry.get("timeline") else None)
            if key == request.get("selected"):
                records = (local_codex_history(records, root, paths, entry) if kind == "codex"
                           else delegated_rows(records, kind, entry))
            chat = transcript(kind,path,names,records=records)
            if not chat or chat.get("id") != entry["sid"]:
                raise ValueError("session changed")
            check_snapshot(path, snapshot, entry["stamp"], entry)
            entry["model"] = label(chat.get("model")) or entry["model"]
            if readable_title(chat.get("title")):
                entry["title"] = readable_title(chat["title"])[:110]
            if not entry.get("inherited") or any(m.get("role") == "user" for m in chat["messages"]):
                materialize(entry,chat["messages"])
            if entry.get("recovered"):
                # No usable revision for sends, shares, handoffs or branches.
                entry["revision"] = ""
                if key != request.get("selected"):
                    entry.pop("lines", None)
            count_background(book, key, entry)
        except (ValueError, OSError, TypeError, AttributeError, RecursionError):
            for field in ("delegates", "activity", "inherited", "inherited_jobs"):
                entry.pop(field, None)
            entry["unavailable"] = True
            book["skipped"] += 1


def database_messages(db,kind,sid,v2):
    if kind=="hermes":
        for role,text in db.execute("SELECT role,content FROM messages WHERE session_id=? "
                "AND role IN ('user','assistant') ORDER BY id",(sid,)):
            if isinstance(text,str) and text.startswith("[{"):
                with contextlib.suppress(ValueError):
                    text = json.loads(text)
            yield dict(role=role,content=text)
        return
    query = ("SELECT id,type,data FROM session_message WHERE session_id=? ORDER BY seq,id"
             if v2 else "SELECT id,NULL,data FROM message WHERE session_id=? ORDER BY time_created,id")
    for mid,kind2,data in db.execute(query,(sid,)):
        m = json.loads(data)
        role = kind2 or m.get("role")
        if role not in ("user","assistant"):
            continue
        if v2 and role=="user":
            yield dict(role=role,content=m.get("text") or m.get("content") or m.get("prompt"))
            continue
        pieces = []
        sql = ("SELECT type,data FROM session_part WHERE message_id=? ORDER BY ordinal"
               if v2 else "SELECT NULL,data FROM part WHERE message_id=? ORDER BY id")
        for typ,raw in db.execute(sql,(mid,)):
            part = json.loads(raw)
            if typ:
                part["type"] = typ
            pieces.append(part)
        if v2 and isinstance(m.get("content"),list):
            pieces.extend(m["content"])
        yield dict(role=role,parts=pieces)


def database_version(path):
    if not regular(path):
        raise FileNotFoundError()
    versions = [version_of(path)]
    for suffix in ("-wal","-shm","-journal"):
        aux = Path(str(path)+suffix)
        if os.path.lexists(aux):
            if not regular(aux):
                raise ValueError("unsafe sidecar")
            if suffix!="-shm":
                versions.append(version_of(aux))
    return digest(versions)


def session_versions(db, tables):
    """Session-level invalidation on databases with per-message update clocks.
    Older schemas lack these clocks. For those keep the whole-file stamp."""
    versions = {}
    for table in tables:
        cols = {r[1] for r in db.execute("PRAGMA table_info("+table+")")}
        if not {"session_id","time_updated"} <= cols:
            return None
        for sid,count,updated in db.execute("SELECT session_id,count(*),max(time_updated) FROM "+table+" GROUP BY session_id"):
            versions.setdefault(sid, []).append((table, count, updated))
    return versions


def database_sessions(kind,root,book):
    path = root/("state.db" if kind=="hermes" else "opencode.db")
    stamp = database_version(path)
    # Opening even a read-only WAL database can create empty sidecars on a
    # closed source. Use an immutable read for a quiet file, and discard that
    # snapshot if a writer arrived. Live WAL readers must see committed frames.
    wal = Path(str(path)+"-wal")
    journal = Path(str(path)+"-journal")
    live = any(p.exists() and p.stat().st_size for p in (wal,journal))
    if live and wal.exists() and not regular(Path(str(path)+"-shm")):
        raise ValueError("Waiting for the source to open its WAL index")
    uri = path.resolve().as_uri()+"?mode=ro"+("" if live else "&immutable=1")
    with contextlib.closing(sqlite3.connect(uri,uri=True,timeout=1)) as db:
        db.execute("PRAGMA trusted_schema=OFF")
        db.execute("PRAGMA query_only=ON")
        db.execute("PRAGMA temp_store=MEMORY")
        db.setlimit(sqlite3.SQLITE_LIMIT_LENGTH,64*1024*1024)
        db.execute("BEGIN")
        tables = {r[0] for r in db.execute("SELECT name FROM sqlite_schema WHERE type='table' AND sql NOT LIKE 'CREATE VIRTUAL%'")}
        variants = []
        if kind=="hermes" and {"sessions","messages"}<=tables:
            variants.append("sessions")
        if kind=="opencode":
            if {"session_v2","session_message","session_part"}<=tables:
                variants.append("session_v2")
            if {"session","message","part"}<=tables:
                variants.append("session")
        if not variants:
            raise ValueError("unsupported database")
        pending = {}
        bulk = kind == "opencode" and kind in request.get("bulk", ())
        v2_present = None
        if len(variants) > 1:
            v2_present = {sid for sid, in db.execute("SELECT DISTINCT session_id FROM session_message")}
            legacy = {sid for sid, in db.execute("SELECT id FROM session")}
        for table in variants:
            versions = None
            if bulk:
                versions = session_versions(db, ("session_message","session_part") if table=="session_v2" else ("message","part"))
            cols = {r[1] for r in db.execute("PRAGMA table_info("+table+")")}
            fields = [n for n in ("id","title","cwd","directory","project_id","model","time_updated",
                      "updated_at","started_at","ended_at","time_archived") if n in cols]
            for row in db.execute("SELECT "+",".join(fields)+" FROM "+table):
                meta = dict(zip(fields,row))
                sid = meta["id"]
                # During a v1 -> v2 migration a shell can precede its history.
                # Prefer one complete timeline, never concatenate both copies.
                if table=="session_v2" and v2_present is not None and sid not in v2_present and sid in legacy:
                    continue
                time = timestamp(meta.get("time_updated") or meta.get("updated_at") or
                                 meta.get("ended_at") or meta.get("started_at"))
                entry = metadata(kind,root,meta,stamp,time,meta.get("time_archived"))
                if not entry or entry["key"] in book["entries"]:
                    continue
                key = entry["key"]
                book["entries"][key] = entry
                if key in wanted or bulk:
                    if key not in wanted and versions is not None:
                        entry["stamp"] = digest(table, sid, meta.get("time_updated"), versions.get(sid, []))
                    pending[key] = (entry,table=="session_v2")
        for key in sorted(pending, key=lambda k: (k not in wanted, -pending[k][0]["updated"], k)):
            entry,v2 = pending[key]
            if not needs_text(book,key,entry):
                continue
            try:
                materialize(entry,database_messages(db,kind,entry["sid"],v2))
                count_background(book,key,entry)
            except (ValueError,TypeError,AttributeError,RecursionError):
                entry["unavailable"] = True
                book["skipped"] += 1
    if not live and stamp != database_version(path):
        raise ValueError("Source changed during the read")


def library():
    book = dict(entries={},errors={},skipped=0,remaining=0,_count=0,_bytes=0)
    for kind in request["sources"]:
        try:
            root = history_root(kind)
            if kind in ("codex","claude-code"):
                file_sessions(kind,root,book)
            elif kind in ("opencode","hermes"):
                database_sessions(kind,root,book)
        except (OSError, ValueError, sqlite3.Error, RuntimeError):
            book["entries"] = {k:v for k,v in book["entries"].items() if v["kind"]!=kind}
            book["errors"][kind]="Unavailable. Check the history folder, permissions or database version."
    del book["_count"], book["_bytes"]
    return book


if __name__=="connected_reader":
    wanted = set(request["wanted"])
    print(json.dumps(library(),separators=(",",":"),ensure_ascii=False))
