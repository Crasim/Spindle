# Loaded with spindle_migrate.py under the isolated Python runtime.
# Only selected local sources are scanned. Never return transcript content.

from datetime import datetime
import math


def digest(*parts):
    return hashlib.sha256(json.dumps(parts, separators=(",", ":")).encode()).hexdigest()[:32]


def timestamp(value):
    if isinstance(value, str):
        with contextlib.suppress(ValueError, OverflowError, OSError):
            return int(datetime.fromisoformat(value).timestamp())
    if isinstance(value, (int, float)) and math.isfinite(value):
        return int(value / 1000 if value > 10**11 else value)
    return 0


def history_root(name):
    home = Path.home()
    env, default = {
        "codex": ("CODEX_HOME", home / ".codex"),
        "claude-code": ("CLAUDE_CONFIG_DIR", home / ".claude"),
        "hermes": ("HERMES_HOME", home / ".hermes"),
        "opencode": ("OPENCODE_DATA_DIR", Path(os.environ.get("XDG_DATA_HOME") or home / ".local/share") / "opencode")
    }[name]
    root = Path(os.environ.get(env) or default).expanduser()
    if not root.is_absolute() or not regular(root, True):
        raise FileNotFoundError
    return root


def merge_event(events, key, at, model, counts, cost=None):
    if not counts or not request["since"] <= at <= request["now"] + 120:
        return
    if not isinstance(cost, (float, int)) or not math.isfinite(cost) or not 0 <= cost < 1e9:
        cost = None
    event = events.setdefault(key, [at // 3600 * 3600, label(model) or "Unknown", {}, cost])
    for k, v in counts.items():
        event[2][k] = max(event[2].get(k, 0), v)
    if cost is not None:
        event[3] = max(event[3] or 0, cost)


def consume(kind, obj, state, offset):
    at = timestamp(obj.get("timestamp"))
    typ = obj.get("type")
    data = obj.get("payload") or {}
    events = state["events"]
    if kind == "codex":
        if typ == "session_meta" and not state.get("session"):
            state["session"] = digest(data.get("id") or state["file"])
            if data.get("forked_from_id") or isinstance(data.get("source"),dict) and data["source"].get("subagent"):
                state["fork"] = at
        elif typ == "turn_context":
            state["model"] = label(data.get("model"))
        elif at and at >= state.get("fork", 0):
            session = state.get("session", state["file"])
            model = state.get("model")
            running = state.setdefault("total", {})
            if typ == "token_usage_record":
                bits = usage_counts(data.get("usage") or {}, kind)
                ident = digest(session, data.get("response_id") or offset)
                # Some versions emit the cumulative event first. A matching
                # delta at the same time belongs to this response, even if
                # the append was split across two scans.
                pending = state.pop("pending", None)
                if pending and pending[0] == at and pending[1] in events:
                    delta = events[pending[1]][2]
                    if all(k in bits and bits[k] == delta.get(k) for k in ("input","output")):
                        events[ident] = events.pop(pending[1])
                before = events.get(ident, [0, "", {}])[2].copy()
                merge_event(events, ident, at, model, bits)
                for k, count in bits.items():
                    running[k] = running.get(k, 0) + max(0, count - before.get(k, 0))
            elif data.get("type") == "token_count":
                info = data.get("info") or {}
                cumulative = usage_counts(info.get("total_token_usage") or {}, kind)
                if cumulative:
                    diff = {k: max(0, n - running.get(k, 0)) for k, n in cumulative.items()}
                    for k, n in cumulative.items():
                        running[k] = max(n, running.get(k, 0))
                    if diff.get("input") or diff.get("output"):
                        key = digest(session, cumulative)
                        merge_event(events, key, at, model, diff)
                        state["pending"] = [at, key]
                elif info.get("last_token_usage"):
                    merge_event(events, digest(session, at, info["last_token_usage"]), at, model,
                                usage_counts(info["last_token_usage"], kind))
        return
    m = obj.get("message") or obj
    if m.get("role") != "assistant" or obj.get("isMeta") or m.get("model") == "<synthetic>":
        return
    usage = m.get("usage") or {}
    ident = digest(m.get("id"),obj.get("requestId")) if m.get("id") or obj.get("requestId") else digest(state["file"],offset)
    merge_event(events, ident, at or timestamp(m.get("timestamp")), m.get("model"), usage_counts(usage,kind),obj.get("costUSD"))
    for i, advisor in enumerate(usage.get("iterations") or []):
        if advisor.get("type") == "advisor_message":
            merge_event(events, digest(ident,i), at, advisor.get("model"),usage_counts(advisor,kind))


def read_lines(name, path, old, fid):
    with path.open("rb") as f:
        st = os.fstat(f.fileno())
        ident = digest(st.st_dev,st.st_ino)
        if old and old["id"] == ident:
            if st.st_size == old["size"] and st.st_mtime_ns == old["mtime"] and not old.get("partial"):
                return old
            pos = old["pos"]
            if st.st_size > old["size"] and pos:
                f.seek(max(0,pos-4096))
                if hashlib.sha256(f.read(min(pos,4096))).hexdigest() == old["guard"]:
                    f.seek(pos)
                else:
                    old = None
            else:
                old = None
        else:
            old = None
        if not old:
            f.seek(0)
        state = old or dict(id=ident,events={},file=fid,skipped=0)
        state.update(size=st.st_size,mtime=st.st_mtime_ns,partial=False)
        while f.tell() < st.st_size:
            pos = f.tell()
            line = f.readline(min(64*1024*1024, st.st_size-pos))
            if not line:
                break
            if not line.endswith(b"\n"):
                # Re-read the tail after the writing process completes it.
                if len(line)>=64*1024*1024:
                    raise ValueError("record too large")
                if f.tell()==st.st_size:
                    with contextlib.suppress(ValueError, TypeError, AttributeError):
                        consume(name,json.loads(line),state,pos)
                        break
                state["partial"] = True
                f.seek(pos)
                break
            if b"usage" not in line and b"turn_context" not in line and b"session_meta" not in line:
                continue
            try:
                consume(name,json.loads(line),state,pos)
            except (TypeError, ValueError, AttributeError, OverflowError, RecursionError):
                state["skipped"] += 1
        pos = f.tell()
        f.seek(max(0,pos-4096))
        state.update(pos=pos,guard=hashlib.sha256(f.read(min(pos,4096))).hexdigest())
    return state

def db_events(name, path):
    events = {}
    uri = path.resolve().as_uri() + "?mode=ro"
    with contextlib.closing(sqlite3.connect(uri,uri=True,timeout=1)) as db:
        db.execute("PRAGMA trusted_schema=OFF")
        db.execute("PRAGMA query_only=ON")
        db.execute("PRAGMA temp_store=MEMORY")
        db.setlimit(sqlite3.SQLITE_LIMIT_LENGTH,64*1024*1024)
        if name=="hermes":
            fields={r[1] for r in db.execute("PRAGMA table_info(sessions)")}
            clock=next((c for c in ("ended_at","updated_at","started_at","created_at") if c in fields),None)
            if clock is None:
                raise ValueError("No activity timestamp")
            clocks=[k for k in ("ended_at","updated_at","started_at","created_at") if k in fields]
            stamp="coalesce("+",".join(clocks+["0"])+")"
            for sid,at,model,i,o in db.execute("SELECT id,"+stamp+",model,input_tokens,output_tokens FROM sessions"):
                merge_event(events,digest(sid),timestamp(at),model,usage_counts(dict(input=i,output=o),name))
        else:
            for mid,at,info in db.execute("SELECT id,time_created,data FROM message WHERE time_created>=?",(request["since"]*1000,)):
                m=json.loads(info)
                if m.get("role")!="assistant":
                    continue
                u=m.get("tokens") or {}
                c=u.get("cache") or {}
                bits=usage_counts(dict(input=u.get("input"),output=u.get("output"),
                    cache_read_input_tokens=c.get("read"),cache_creation_input_tokens=c.get("write"),
                    reasoning=u.get("reasoning")),"claude-code")
                merge_event(events,digest(mid),timestamp(at),m.get("modelID"),bits,m.get("cost"))
    return dict(events=events, skipped=0)


def collect(name):
    buckets={}
    events={}
    cache={}
    previous=request["cache"].get(name) or {}
    skipped=0
    try:
        root=history_root(name)
        patterns={"claude-code":["projects/*/*.jsonl","projects/*/*/subagents/*.jsonl"],
                  "hermes":["state.db"],"opencode":["opencode.db"]}.get(name,PATTERNS[name])
        for pattern in patterns:
            for path in children(root,pattern):
                fid=digest(str(path))
                try:
                    if path.suffix==".db":
                        item=db_events(name,path)
                    else:
                        if path.stat().st_mtime < request["since"]-86400:
                            continue
                        item=read_lines(name,path,previous.get(fid),fid)
                except (ValueError, OSError, sqlite3.Error, TypeError, AttributeError):
                    skipped+=1
                    if fid not in previous:
                        continue
                    item=previous[fid]
                cache[fid]=item
                skipped+=item["skipped"]
                for key, row in item["events"].items():
                    merge_event(events,key,*row)
    except (OSError,ValueError,RuntimeError):
        return dict(unavailable=True)
    for at,model,bits,cost in events.values():
        # Priced and unpriced records need independent counters.
        totals=buckets.setdefault((at,model,cost is not None),collections.Counter())
        totals.update(calls=1,metered=int("input" in bits or "output" in bits),
                      cache_reports=int("cached" in bits),write_reports=int("write" in bits),
                      reasoning_reports=int("reasoning" in bits))
        for field,count in bits.items():
            totals["read" if field=="cached" else field]+=count
        if cost is not None:
            totals.update(reported_calls=1,reported=cost)
    return dict(checked=request["now"],cache=cache,files=len(cache),skipped=skipped,
                unavailable=not cache,rows=[dict(hour=t,source=name,model=m,totals=v) for (t,m,_),v in sorted(buckets.items())])


if __name__=="usage_reader":
    print(json.dumps({name:collect(name) for name in request["sources"]},separators=(",",":")))
