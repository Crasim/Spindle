"""Read-only project timelines for local Connected chats.

Only requested projects are expanded. These records are display data, never
transcript lines, model context, project permissions or a source for native sends.
"""
from collections import defaultdict
import xml.etree.ElementTree as ET


def project_xml(text, kind):
    if len(text) > 1024 * 1024 or not text.lstrip().startswith("<" + kind):
        return None
    with contextlib.suppress(ET.ParseError, ValueError):
        root = ET.fromstring(text)
        if root.tag == kind:
            return root
    return None


def project_id(value):
    return value if isinstance(value, str) and re.fullmatch(r"[\w.:-]{1,180}", value) else ""


def channel_key(channel, folder):
    if project_id(channel):
        return "timeline:" + digest("claude-code", str(history_root("claude-code")), folder, channel)
    return ""


def wake_channel(row, text):
    if row.get("projectsSession") and row.get("projectsUserTurn"):
        root = project_xml(text, "wake")
        project = root.find("project") if root is not None else None
        if project is not None and project.get("type") == "project":
            return project_id(project.get("id"))
    return ""


def event_time(value):
    if isinstance(value, str):
        with contextlib.suppress(ValueError, OverflowError, OSError):
            return max(0, int(datetime.fromisoformat(value).timestamp() * 1000))
    return 0


def blank_project_record(line):
    # Some Claude files contain an entire zero-filled record between intact
    # JSON lines. Only skip a complete block, never guess at JSON boundaries.
    return line.startswith(b"\x00") and line.endswith(b"\n") and not line.strip(b"\x00\r\n")


def project_records(path, snapshot, sid):
    # Avoid deserializing compactions, wire requests and unrelated tool output.
    with path.open("rb", buffering=256 * 1024) as src:
        if not os.path.samestat(snapshot, os.fstat(src.fileno())):
            raise ValueError("Session changed")
        left = snapshot.st_size
        while left:
            line = src.readline(min(left, 64 * 1024 * 1024 + 1))
            if not line or len(line) > 64 * 1024 * 1024:
                raise ValueError("Incomplete session")
            left -= len(line)
            if blank_project_record(line):
                yield {"type": "gap"}
                continue
            if line.startswith(b'{"type":"api-request') or not line.strip():
                continue
            if line.endswith(b"\n") and not (b'"user"' in line[:128] or b'"assistant"' in line[:128]
                                            or b'"projectsSession"' in line):
                continue
            r = json.loads(line)
            if not isinstance(r, dict) or r.get("type") not in ("user", "assistant") or r.get("isSidechain"):
                continue
            if r.get("sessionId") and r["sessionId"] != sid:
                raise ValueError("Multiple sessions")
            if r.get("projectsSession"):
                yield r


def receipt(text):
    # Only parse the structured result of a previously observed, named call.
    # Claude wraps project reads in a child-session-output envelope.
    if len(text) > 2 * 1024 * 1024:
        return {}
    text = text.strip()
    if not text.startswith("{"):
        if "<child-session-output " not in text:
            return {}
        text = text[text.find("{"):]
    with contextlib.suppress(ValueError, RecursionError):
        result, _ = json.JSONDecoder().raw_decode(text)
        if isinstance(result, dict):
            return result
    return {}


def project_part(path, snapshot, entry):
    events, calls, titles, roots, triggers, agents = {}, {}, {}, set(), set(), []
    started, channel, task, rename = 0, "", "", ""
    parents, directory = set(), set()
    launches, routes = defaultdict(set), defaultdict(set)
    clipped = False
    reports = []
    coordinators, replies = {}, {}
    size = 0

    def add(mid, at, role, text, topic="", rank=1, local=False):
        nonlocal clipped, size
        if not (project_id(mid) and at and role and isinstance(text, str) and text.strip()):
            return
        if mid in events and events[mid]["rank"] >= rank:
            return
        if len(events) >= 5000 or size > 4_000_000 or len(text) > 100_000:
            clipped = True
            return
        size += len(text)
        events[mid] = dict(at=at, role=role, text=text.strip(), topic=project_id(topic),
                           rank=rank, local=local)

    def read_messages(data, topic):
        for m in data.get("messages", []):
            if not isinstance(m, dict) or not isinstance(m.get("body"), str):
                continue
            role = {"user": "You", "agent": "Claude"}.get(m.get("author"))
            if not role:
                continue
            text = m["body"]
            if role == "Claude" and text.startswith("{"):
                item = receipt(text)
                kind = item.get("kind")
                if kind in ("thread_started", "message_routed"):
                    root = project_id(item.get("thread_root_id"))
                    if root:
                        # A project-chat receipt is the actual delegation. Its
                        # id can differ from both the request and the thread.
                        # Keep these links separate from assignment matching.
                        if not topic and project_id(m.get("id")):
                            launches[m["id"]].add(root)
                            if kind == "thread_started" and project_id(item.get("ack_message_id")):
                                launches[item["ack_message_id"]].add(root)
                        ids = item.get("message_ids")
                        for msg in ids if isinstance(ids, list) else ():
                            if project_id(msg):
                                routes[msg].add(root)
                if kind not in ("message", "text", "onboarding", "thread_started", "message_routed"):
                    continue
                text = item.get("text")
            # A project message may also be quoted in read_thread. Prefer
            # its main-chat copy regardless of which file was synced last.
            add(m.get("id"), event_time(m.get("created_at")), role, text, topic, 3 if topic else 4)

    for r in project_records(path, snapshot, entry["sid"]):
        if r["type"] == "gap":
            clipped = True
            continue
        at = event_time(r.get("timestamp"))
        if at and not started:
            started = at
        content = (r.get("message") or {}).get("content")
        user = r["type"] == "user"
        if user and r.get("projectsUserTurn"):
            text = body(content)
            current = wake_channel(r, text)
            if current:
                if channel_key(current, entry["folder"]) != entry["timeline"]:
                    raise ValueError("Project changed")
                channel = current
                project = project_xml(text, "wake").find("project")
                for thread in project.findall("thread"):
                    if project_id(thread.get("ts")):
                        roots.add(thread.get("ts"))
                for m in project.iter("message"):
                    mid = project_id(m.get("id"))
                    if m.get("from") == "human" and mid and m.get("trigger") == "true":
                        triggers.add(mid)
                        add(mid, event_time(m.get("sent-at")), "You", m.text)
        if user and (r.get("isMeta") or r.get("turnOrigin") == "peer"):
            relay = project_xml(body(content), "relay")
            if relay is not None and relay.get("from") == "coordinator":
                if relay.get("reason") == "spawn":
                    if parent := project_id(relay.get("session")):
                        parents.add(parent)
                    task = task or (relay.findtext("note") or "").strip()[:1800]
                if project_id(r.get("hearthRelayThreadTs")):
                    roots.add(r["hearthRelayThreadTs"])
                for item in r.get("hearthRelayRows", []):
                    if item.get("where") == "timeline":
                        role = {"owner":"You", "agent":"Claude"}.get(item.get("author_kind"))
                        add(item.get("id"), event_time(item.get("written_at")), role, item.get("text"), rank=5)
                        if project_id(item.get("id")) and project_id(item.get("in_reply_to")):
                            replies[item["id"]] = item["in_reply_to"]
                for m in relay.iter("cited"):
                    if m.get("where") == "timeline":
                        role = {"user":"You", "coordinator":"Claude"}.get(m.get("author"))
                        add(m.get("id"), event_time(m.get("at")), role, m.text, rank=2)
                        if role == "Claude" and project_id(m.get("id")) and project_id(m.get("session")):
                            coordinators[m.get("id")] = m.get("session")
        if not isinstance(content, list):
            continue
        for c in content:
            if not isinstance(c, dict):
                continue
            if not user and c.get("type") == "tool_use":
                name = c.get("name", "")
                args = c.get("input")
                if (name in ("Agent","Task","mcp__claude-code-remote__send_message")
                        or name.startswith("mcp__hearthbot__")) and isinstance(args, dict) and project_id(c.get("id")):
                    calls[c["id"]] = (name.split("__")[-1], args, at)
            if not user or c.get("type") != "tool_result":
                continue
            call = calls.pop(c.get("tool_use_id"), None)
            if not call or c.get("is_error"):
                continue
            name, args, call_at = call
            if name in ("Agent", "Task"):
                agents.append(dict(at=call_at, task=label(args.get("description"))[:150] or name,
                                   answer=body(c.get("content"))[:6000]))
                continue
            data = receipt(body(c.get("content")))
            topic = project_id(data.get("thread_id"))
            if name == "send_message" and args.get("session_id") == "@parent" and not args.get("live_status"):
                message = args.get("message")
                if data.get("status") == "delivered" and data.get("to") == "@parent" and isinstance(message, str):
                    reports.append(dict(at=call_at, text=message[:12000]))
            elif name == "list_threads":
                for row in data.get("sessions", []):
                    tid = project_id(row.get("thread_id"))
                    session = project_id(row.get("session_id"))
                    if tid and session:
                        titles[tid] = [at, readable_title(row.get("title"))[:150]]
                        # A launch relay calls a directory session session_X.
                        # Accept only the complete, case-sensitive Claude ID.
                        if re.fullmatch(r"cse_[A-Za-z0-9]{24}", session):
                            directory.add(("session_" + session[4:], tid))
            elif name == "read_project_chat":
                read_messages(data, "")
            elif name == "read_thread" and topic:
                read_messages(data, topic)
            elif name == "post_message" and topic and project_id(data.get("message_id")):
                roots.add(topic)
                add(data["message_id"], call_at, "Claude", args.get("text"), topic, 6, True)
            elif name == "rename_thread":
                rename = readable_title(args.get("title"))[:150]
    if not channel:
        raise ValueError("Project identity unavailable")
    if len(roots) == 1 and rename:
        titles[next(iter(roots))] = [at, rename]
    parent = next(iter(parents)) if len(parents) == 1 else ""
    return dict(stamp=entry["stamp"], channel=channel, started=started, parent=parent, task=task,
                directory=sorted(directory),
                roots=sorted(roots), triggers=sorted(triggers), events=events, agents=agents,
                titles=titles, routes={k: sorted(v) for k, v in routes.items()},
                launches={k: sorted(v) for k, v in launches.items()},
                reports=reports, clipped=clipped,
                coordinators=coordinators, replies=replies)


def assemble_project(book, paths, key, old):
    """Keep main chat separate from work. The same trigger may spawn many tasks."""
    files = {k: book["entries"][k] for k in paths if book["entries"][k].get("timeline") == key}
    if not files:
        return
    cache, titles, groups, routes, events = {}, {}, defaultdict(list), defaultdict(set), {}
    directory, observed, launches = defaultdict(set), defaultdict(set), defaultdict(set)
    missing, repeats, conflicts, size = 0, 0, 0, 0
    coordinators, replies = {}, {}
    ordered = sorted(files, key=lambda k: (files[k]["updated"], k))
    for k in ordered:
        entry = files[k]
        part = old.get(k)
        if not part or part.get("stamp") != entry["stamp"]:
            try:
                path = paths[k]
                snapshot = path.stat()
                entry["stamp"] = file_stamp(snapshot)
                part = project_part(path, snapshot, entry)
                after = path.stat()
                if file_stamp(after) != entry["stamp"]:
                    if not os.path.samestat(snapshot, after) or after.st_size <= snapshot.st_size:
                        raise ValueError("Session replaced")
                    part["stamp"] = ""  # Retry a growing source on the next pass.
            except (ValueError, OSError, TypeError, KeyError, AttributeError, RecursionError, IndexError):
                part = old.get(k)
        if not part:
            missing += 1
            continue
        size += len(json.dumps(part, ensure_ascii=False).encode())
        if size > 32 * 1024 * 1024:
            missing += 1
            continue
        cache[k] = part
        coordinators.update(part["coordinators"])
        replies.update(part["replies"])
        if part["clipped"] or part["stamp"] != entry["stamp"]:
            missing += 1
        for topic, (at, title) in part["titles"].items():
            if title and at >= titles.get(topic, (0, ""))[0]:
                titles[topic] = (at, title)
        for mid, topics in part["routes"].items():
            routes[mid].update([topics] if isinstance(topics, str) else topics)
        for mid, topics in part.get("launches", {}).items():
            launches[mid].update(topics)
        # Rebuild from this project's current files, including unchanged
        # cached parts. A late listing can resolve a previously unlinked task.
        if part["stamp"] == entry["stamp"]:
            for parent, topic in part["directory"]:
                directory[parent].add(topic)
        if part["parent"]:
            observed[part["parent"]].update(part["roots"])
        for mid, event in part["events"].items():
            prior = events.get(mid)
            if prior:
                repeats += 1
                if prior["role"] != event["role"] or (prior["topic"] and event["topic"] and prior["topic"] != event["topic"]):
                    conflicts += 1
                if prior["rank"] > event["rank"]:
                    continue
            events[mid] = dict(event, source=k)
    # Explicit thread receipts outrank inferred membership. An unconfirmed
    # session remains a distinct assignment, even if its prompt is identical.
    for k in ordered:
        part = cache.get(k, {})
        matches = set(part.get("roots", []))
        if not matches:
            for mid in part.get("triggers", []):
                matches.update(routes.get(mid, ()))
                if mid in titles:
                    matches.add(mid)
        via_parent = False
        if not matches:
            parent = part.get("parent")
            choices = directory.get(parent)
            # A coordinator may own multiple topics. Never infer a thread
            # from siblings alone, or override conflicting direct evidence.
            if choices and len(choices) == 1 and observed[parent] <= choices:
                matches = choices
                via_parent = True
        topic = next(iter(matches)) if len(matches) == 1 else ""
        groups[topic or "unlinked/" + k].append(dict(
            key=k, at=part.get("started", 0), task=part.get("task", ""),
            agents=part.get("agents", []), parent=part.get("parent", ""), via_parent=via_parent,
            reports=part.get("reports", []),
            triggers=part.get("triggers", []),
            unavailable=not part or part["clipped"] or part["stamp"] != files[k]["stamp"]))
    by_topic = defaultdict(list)
    last = ""
    distinct = {}
    for mid, event in sorted(events.items(), key=lambda v: (v[1]["at"], v[0])):
        post = dict(event, id=mid, gap=mid in replies and replies[mid] not in events)
        if not event["topic"]:
            targets = launches.get(mid, set()) | routes.get(mid, set())
            if targets:
                post["calls"] = sorted(targets)
        if not event["topic"] and mid in coordinators:
            session = coordinators[mid]
            if session != last:
                post["coordinator"] = distinct.setdefault(session, len(distinct)+1)
                last = session
        by_topic[event["topic"]].append(post)
    topics = []
    for topic in set(groups) | set(titles) | (set(by_topic) - {""}):
        sources = sorted(groups[topic], key=lambda x: (x["at"], x["key"]))
        first = sources[0] if sources else None
        title = titles.get(topic, (0, ""))[1]
        if not title and first:
            title = request_title(first["task"])[:96] or files[first["key"]]["title"]
        if not title and topic in events:
            title = request_title(events[topic]["text"])[:96]
        posts = by_topic[topic]
        topics.append(dict(id=topic, title=title or "Untitled thread", sources=sources, posts=posts,
                           unlinked=topic.startswith("unlinked/"),
                           updated=max([s["at"] for s in sources]+[m["at"] for m in posts]+[0])))
    topics.sort(key=lambda t: (t["unlinked"], -t["updated"], t["id"]))
    book["timeline"] = dict(key=key, title=files[ordered[0]]["project"], cache=cache,
                            channel=next((p["channel"] for p in cache.values() if p.get("channel")), ""),
                            topics=topics, main=by_topic[""], missing=missing,
                            repeats=repeats, conflicts=conflicts)
