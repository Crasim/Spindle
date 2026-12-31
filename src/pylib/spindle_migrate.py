"""Read selected, offline AI harness snapshots into Spindle project groups.

No discovery outside the supplied roots. With no --out, print inventory only.
Run with Python 3.11+ and -I -S. The desktop uses the same code over a pipe.
"""
import argparse
import collections
import contextlib
import hashlib
import html
import json
import os
from pathlib import Path
import re
import sqlite3
import stat
import sys
import zipfile

SOURCES = ("codex", "claude-code", "claude", "openai", "openclaw", "hermes", "opencode")
LIMIT = 256 * 1024 * 1024
MASK = re.compile(r"(?i)\b(?:sk-[a-z0-9_-]{12,}|gh[pousr]_[a-z0-9_]{16,}|github_pat_[a-z0-9_]{16,}|bearer\s+\S+)|(?:api[_-]?key|access[_-]?token|password|secret)[\"']?\s*[:=]\s*[\"']?[^\s,\"']+")
CONTROL = ("# AGENTS.md instructions", "<environment_context>", "<user_action>",
           "<local-command-stdout>", "<local-command-caveat>", "<command-name>")


def clean(value):
    return MASK.sub("[redacted]", value) if isinstance(value, str) else ""


def label(value):
    return " ".join(clean(value).split())[:240]


def readable_title(value):
    text = label(value)
    if (not text or text.casefold().rstrip("!.?") in {
            "guardian review", "untitled", "untitled conversation", "new chat", "new conversation",
            "imported conversation", "continue", "resume", "retry", "try again"}
            or text.startswith(("<", "{", "[{", '["', "\x60\x60\x60", "# Files mentioned", "# AGENTS.md", "## My request", "eyJ"))
            or "\ufffd" in text or any(s in text for s in ("â€", "ðŸ", "Ã©", "Ã¼"))
            or re.fullmatch(r"(?i)(?:[a-z]+[_:-])?[a-z0-9_-]{24,}", text) and any(c.isdigit() for c in text)):
        return ""
    return text


def request_title(value):
    if not isinstance(value, str):
        return ""
    text = value[:65536].strip()
    if text.startswith(("<wake ", "<wake>", "<relay ")):
        if text.startswith("<wake"):
            parts = re.findall(r"<message\b([^>]*)>(.*?)</message>", text, re.S)
            humans = [(attrs, body) for attrs, body in parts if 'from="human"' in attrs]
            text = next((v for a,v in humans if 'trigger="true"' in a), humans[0][1] if humans else "")
        else:
            text = text.partition(">")[2].partition("</relay>")[0]
        text = html.unescape(text.strip())
    if "## My request" in text:
        text = text.split("## My request",1)[1].lstrip().removeprefix("for Codex").lstrip(": ")
    if text.startswith(CONTROL):
        return ""
    for line in text.splitlines():
        title = readable_title(line)
        if title:
            return title
    return ""


def session_paths_for(kind, root):
    # Claude home, projects directory or one selected session folder.
    # Never recursively harvest tool output or subagent transcripts.
    patterns = PATTERNS[kind]
    if kind == "claude-code" and not regular(root/"projects", True):
        if root.name.casefold() == "projects":
            patterns = ["*/*.jsonl"]
        elif root.name.casefold() not in ("subagents", ".claude"):
            patterns = ["*.jsonl"]
        else:
            patterns = []
    return (p for pat in patterns for p in children(root, pat))


def regular(path, directory=False):
    try:
        info = path.lstat()
    except FileNotFoundError:
        return False
    if getattr(info, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT:
        return False
    return (stat.S_ISDIR if directory else stat.S_ISREG)(info.st_mode)


def children(root, pattern):
    """Only fixed, relative glob segments. Don't descend through links or junctions."""
    part, _, rest = pattern.partition("/")
    if not regular(root, True):
        return
    for path in sorted(root.glob(part)):
        if rest:
            yield from children(path, rest)
        elif regular(path):
            yield path


def read(path, limit=LIMIT):
    if not regular(path):
        raise ValueError("Choose a regular file")
    with path.open("rb") as f:
        data = f.read(limit + 1)
    if len(data) > limit:
        raise ValueError("Source file is too large. Split the export into smaller files.")
    return data.decode("utf-8-sig")


def rows(path):
    with path.open("rb") as f:
        while line := f.readline(64 * 1024 * 1024 + 1):
            if len(line) > 64 * 1024 * 1024:
                raise ValueError("Session record over 64 MiB")
            if line.strip():
                yield json.loads(line)


def body(value):
    if isinstance(value, str):
        return value
    if isinstance(value, dict):
        value = value.get("parts", [])
    if not isinstance(value, list):
        return ""
    pieces = []
    for part in value:
        if isinstance(part, str):
            pieces.append(part)
        elif (isinstance(part, dict) and part.get("type") in ("input_text", "output_text", "text")
              and not part.get("synthetic") and not part.get("ignored")):
            pieces.append(part.get("text", ""))
    return "\n".join(pieces)


def visible(messages):
    for row in messages:
        info = row.get("info") or row
        role = info.get("role") or info.get("sender") or (info.get("author") or {}).get("role")
        if role == "human":
            role = "user"
        if (role not in ("user", "assistant") or row.get("isMeta") or row.get("isSidechain")
                or (row.get("metadata") or {}).get("is_visually_hidden_from_conversation")
                or row.get("recipient", "all") not in (None, "all")
                or row.get("channel") == "analysis"):
            continue
        text = body(row.get("content")) or body(row.get("parts")) or body(row.get("text"))
        if text.strip() and not (role == "user" and text.lstrip().startswith(CONTROL)):
            yield {"role": role, "content": clean(text)}


def branch(chat):
    nodes = chat["mapping"]
    at = chat.get("current_node")
    if not at:
        at = max(nodes, key=lambda key: (nodes[key].get("message") or {}).get("create_time") or 0)
    seen, chain = set(), []
    while at:
        if at in seen or at not in nodes:
            raise ValueError("Invalid conversation branch")
        seen.add(at)
        node = nodes[at]
        if node.get("message"):
            chain.append(node["message"])
        at = node.get("parent")
    return reversed(chain)


def usage_counts(usage, kind):
    """Return gross input and inclusive output. A missing metric stays unknown."""
    def valid(*keys):
        for key in keys:
            n = usage.get(key)
            if type(n) is int and 0 <= n < 10**15:
                return n
    fields = dict(input=valid("input_tokens", "input"), output=valid("output_tokens", "output"),
                  cached=valid("cache_read_input_tokens", "cached_input_tokens"),
                  write=valid("cache_creation_input_tokens", "cache_write_input_tokens"),
                  reasoning=valid("reasoning_output_tokens", "reasoning"))
    details = usage.get("output_tokens_details")
    if isinstance(details, dict) and type(details.get("thinking_tokens")) is int:
        fields["reasoning"] = max(0, details["thinking_tokens"])
    if kind == "claude-code" and fields["input"] is not None:
        fields["input"] += (fields["cached"] or 0) + (fields["write"] or 0)
    return {k: v for k, v in fields.items() if v is not None}


def codex_turn_messages(messages, events):
    # Older clients write visible message events. Newer turns in the same
    # thread can have only response items, so choose once per turn.
    if events and any(m["role"] == "user" for m in events) and (
            any(m["role"] == "assistant" for m in events) or not any(m.get("role") == "assistant" for m in messages)):
        return events
    return messages


def transcript(kind, path, names, *, records=None):
    meta, messages, events, previous = {}, [], [], []
    requests = {}
    for row in (rows(path) if records is None else records):
        tag = row.get("type")
        payload = row.get("payload") or {}
        if kind == "codex":
            if tag == "session_meta":
                source = payload.get("source")
                if (payload.get("thread_source") == "guardian_review" or
                        isinstance(source, dict) and source.get("subagent", {}).get("other") == "guardian_review"):
                    return None
                meta = payload
            elif tag == "event_msg" and payload.get("type") == "task_started":
                previous.extend(codex_turn_messages(messages, events))
                messages, events = [], []
            elif tag == "turn_context" and payload.get("model"):
                meta["model"] = payload["model"]
            elif tag == "event_msg" and payload.get("type") in ("user_message", "agent_message"):
                role = "user" if payload["type"] == "user_message" else "assistant"
                events.append({"role": role, "content": payload.get("message"), "timestamp": row.get("timestamp")})
            elif tag == "response_item" and payload.get("type") == "message":
                messages.append(dict(payload, timestamp=row.get("timestamp")))
            elif tag == "token_usage_record" and isinstance(payload.get("usage"), dict):
                key = payload.get("response_id") or len(requests)
                requests[key] = usage_counts(payload["usage"], kind)
            elif tag == "event_msg" and payload.get("type") == "token_count":
                totals = (payload.get("info") or {}).get("total_token_usage")
                if totals:
                    meta["usage"] = totals
        elif kind == "claude-code":
            if row.get("isSidechain") or row.get("isMeta"):
                continue
            if tag in ("custom-title", "ai-title"):
                candidate = readable_title(row.get("customTitle") or row.get("aiTitle"))
                if candidate and (tag == "custom-title" or not meta.get("title")):
                    meta["title"] = candidate
            if tag in ("user", "assistant"):
                meta["id"] = meta.get("id") or row.get("sessionId")
                meta["cwd"] = meta.get("cwd") or row.get("cwd")
                messages.append(dict(row.get("message") or {}, timestamp=row.get("timestamp"),
                                     requestId=row.get("requestId")))
        elif tag == "session":
            meta = row
        elif tag == "message" and row.get("message"):
            messages.append(dict(row["message"], timestamp=row["message"].get("timestamp") or row.get("timestamp")))
        elif row.get("role"):
            messages.append(row)
    if kind == "codex" and requests:
        # Cumulative snapshots can describe the very same response IDs.
        counts = usage_counts(meta.get("usage") or {}, kind)
        for key in set().union(*(r.keys() for r in requests.values())):
            counts[key] = max(counts.get(key, 0), sum(r.get(key, 0) for r in requests.values()))
        meta["usage"] = counts
    if kind == "codex":
        previous.extend(codex_turn_messages(messages, events))
        messages = previous
    return dict(meta, messages=messages, title=readable_title(names.get(meta.get("id"))) or readable_title(meta.get("title")))


def exports(path):
    if path.suffix.lower() == ".zip":
        total = 0
        with zipfile.ZipFile(path) as archive:
            for entry in archive.infolist():
                if not re.fullmatch(r"conversations(?:[-_]\d+)?\.json", entry.filename.split("/")[-1]):
                    continue
                total += entry.file_size
                if total > LIMIT:
                    raise ValueError("Conversation export exceeds 256 MiB")
                yield from records(json.loads(archive.read(entry)))
            if not total:
                raise ValueError("No conversations JSON in this ZIP")
    else:
        yield from records(json.loads(read(path)))


def records(value):
    if isinstance(value, dict):
        value = value.get("conversations", value.get("sessions", [value]))
    if value and isinstance(value, list) and isinstance(value[0], dict) and "role" in value[0]:
        yield {"messages": value}
    else:
        yield from value


def database(kind, path):
    """Only read an offline snapshot. Never create a database, lock or checkpoint."""
    if any(p.exists() and p.stat().st_size for p in (Path(str(path) + "-wal"), Path(str(path) + "-journal"))):
        raise ValueError("Close the harness and make a consistent database backup first")
    uri = path.resolve().as_uri() + "?mode=ro&immutable=1"
    with contextlib.closing(sqlite3.connect(uri, uri=True)) as db:
        db.execute("PRAGMA trusted_schema=OFF")
        db.execute("PRAGMA query_only=ON")
        db.execute("PRAGMA temp_store=MEMORY")
        db.setlimit(sqlite3.SQLITE_LIMIT_LENGTH, 64 * 1024 * 1024)
        tables = {t for t, in db.execute("SELECT name FROM sqlite_schema WHERE type='table' AND sql NOT LIKE 'CREATE VIRTUAL%'")}
        if kind == "hermes" and {"sessions", "messages"} <= tables:
            columns = {r[1] for r in db.execute("PRAGMA table_info(sessions)")}
            fields = [k for k in ("id", "title", "cwd", "project_id", "model", "input_tokens", "output_tokens") if k in columns]
            time_field = "timestamp" if any(r[1] == "timestamp" for r in db.execute("PRAGMA table_info(messages)")) else "NULL"
            for row in db.execute("SELECT " + ",".join(fields) + " FROM sessions ORDER BY id"):
                chat = dict(zip(fields, row))
                messages = []
                for role, content, timestamp in db.execute(
                        f"SELECT role,content,{time_field} FROM messages WHERE session_id=? AND role IN ('user','assistant') ORDER BY id",
                        (chat["id"],)):
                    if isinstance(content, str) and content.startswith('[{'):
                        with contextlib.suppress(json.JSONDecodeError):
                            content = json.loads(content)
                    messages.append({"role": role, "content": content, "timestamp": timestamp})
                yield dict(chat, messages=messages)
        elif kind == "opencode" and {"session", "message", "part"} <= tables:
            for sid, title, folder in db.execute("SELECT id,title,directory FROM session ORDER BY id"):
                messages = []
                for mid, data in db.execute(
                        "SELECT id,data FROM message WHERE session_id=? ORDER BY time_created,id", (sid,)):
                    parts = [json.loads(s) for s, in db.execute(
                        "SELECT data FROM part WHERE message_id=? ORDER BY id", (mid,))]
                    messages.append({"info": json.loads(data), "parts": parts})
                yield {"id": sid, "title": title, "directory": folder, "messages": messages}
        else:
            raise ValueError("Unsupported database schema. Use the harness JSON export.")


PATTERNS = {
    "codex": ["sessions/" + "*/" * n + "*.jsonl" for n in range(5)] + ["archived_sessions/*.jsonl"],
    "claude-code": ["projects/*/*.jsonl"],
    "openclaw": ["agents/*/sessions/*.jsonl", "sessions/*.jsonl"],
    "hermes": ["state.db", "sessions/*.json", "sessions/*.jsonl"],
    "opencode": ["opencode.db", "exports/*.json"],
    "openai": ["conversations.json", "conversations-*.json", "conversations_*.json"],
    "claude": ["conversations.json"],
}
NOTES = {
    "codex": ["AGENTS.md"],
    "claude-code": ["CLAUDE.md", "agents/*.md", "commands/*.md", "projects/*/memory/*.md"],
    "openclaw": ["workspace*/" + p for p in ("AGENTS.md", "SOUL.md", "USER.md", "IDENTITY.md",
                 "MEMORY.md", "memory/*.md", "skills/*/SKILL.md")],
    "hermes": ["SOUL.md", "memories/*.md"],
    "opencode": ["AGENTS.md", "agents/*.md", "commands/*.md"],
}

def history_stats(chat, messages):
    """Keep reported counts separate from a bounded, approximate activity time."""
    from datetime import datetime
    info = chat.get("usage") or {}
    stats = {}
    stamps = []
    seen = {}
    for message in messages:
        meta = message.get("info") or message
        if (meta.get("role") or meta.get("sender") or (meta.get("author") or {}).get("role")) not in ("user", "human", "assistant"):
            continue
        usage = meta.get("usage") or meta.get("tokens") or {}
        if meta.get("role") == "assistant":
            key = (meta.get("id"), meta.get("requestId"))
            previous = seen.setdefault(key, {}) if any(key) and all(isinstance(k, (str,type(None))) for k in key) else {}
            for name, count in usage_counts(usage, "claude-code" if "requestId" in meta else "").items():
                stats[name] = stats.get(name, 0) + max(0, count - previous.get(name, 0))
                previous[name] = max(count, previous.get(name, 0))
        t = (meta.get("timestamp") or meta.get("create_time") or meta.get("created_at")
             or (meta.get("time") or {}).get("created"))
        with contextlib.suppress(ValueError, TypeError, OverflowError, OSError):
            if isinstance(t, str):
                t = datetime.fromisoformat(t).timestamp()
            if isinstance(t, (float, int)):
                stamps.append(int(t / 1000 if t > 10**11 else t))
    for name in ("input", "output", "cached", "write", "reasoning"):
        count = info.get(name + "_tokens", info.get(name, chat.get(name + "_tokens")))
        if type(count) is int and 0 <= count < 10**15:
            stats[name] = count
    gaps = [b - a for a, b in zip(stamps, stamps[1:]) if 0 <= b - a <= 900]
    if gaps:
        stats["seconds"] = sum(gaps)
    return stats


def project(kind, chat, fallback):
    meta = chat.get("info") or chat
    folder = label(meta.get("cwd") or meta.get("directory") or meta.get("workspace"))
    group = meta.get("project")
    pid = meta.get("project_id") or meta.get("project_uuid") or meta.get("gizmo_id") or meta.get("projectID")
    title = meta.get("project_name")
    if isinstance(group, dict):
        pid = group.get("id") or group.get("uuid") or pid
        title = group.get("name") or title
    elif isinstance(group, str):
        title = group
    if folder:
        path = folder.replace("\\", "/").removeprefix("//?/").rstrip("/")
        # Don't coalesce independent repositories with the same leaf name.
        key = path.casefold() if re.match(r"^[A-Za-z]:/", path) or path.startswith("//") else path
        return "folder:" + key, label(title) or path.split("/")[-1] or kind, folder
    if pid or title:
        return kind + ":" + str(pid or title), label(title) or f"{kind} {pid}", ""
    return f"{kind}:unassigned:{fallback}", fallback or f"{kind} • Unassigned", ""


class Inventory:
    def __init__(self):
        self.groups = {}
        self.seen = set()
        self.skipped = collections.Counter()
        self.notes = []
        self.size = 0

    def account(self, n):
        self.size += n
        if self.size > LIMIT:
            raise ValueError("Preview exceeds 256 MiB. Select a smaller snapshot.")

    def add(self, kind, chat, fallback="", archived=False):
        if not chat:
            self.skipped["internal or empty"] += 1
            return
        meta = chat.get("info") or chat
        messages = list(branch(chat)) if "mapping" in chat else chat.get("messages") or chat.get("chat_messages") or []
        visible_messages = list(visible(messages))
        prompt = next((m["content"] for m in visible_messages if m["role"] == "user"), None)
        if not prompt:
            self.skipped["no visible prompt"] += 1
            return
        key, name, folder = project(kind, chat, fallback)
        identity = meta.get("conversation_id") or meta.get("uuid") or meta.get("session_id") or meta.get("id")
        if not identity:
            identity = hashlib.sha256(json.dumps([key, visible_messages], sort_keys=True).encode()).hexdigest()
        if len(str(identity).encode()) > 128 or not str(identity).isprintable():
            identity = hashlib.sha256(str(identity).encode()).hexdigest()
        origin = kind + ":" + str(identity)
        if origin in self.seen:
            self.skipped["duplicate"] += 1
            return
        self.seen.add(origin)
        model = meta.get("model") or meta.get("default_model_slug") or next(
            ((r.get("info") or r).get("model") or (r.get("info") or r).get("modelID")
             for r in reversed(messages) if (r.get("info") or r).get("role") == "assistant"), None)
        title = readable_title(meta.get("title")) or readable_title(meta.get("name"))
        if not title:
            title = next((t for m in visible_messages if m["role"]=="user" and (t:=request_title(m["content"]))), "Untitled conversation")
        item = dict(origin=origin, title=title[:96],
                    archived=bool(archived or meta.get("is_archived") or meta.get("archived")),
                    messages=visible_messages, usage=history_stats(meta, messages),
                    model=label(model))
        # An account export can mix family and development chats. Never pre-group
        # unrelated loose conversations just because they came from one account.
        if key == f"{kind}:unassigned:":
            key += origin
            name = item["title"] or name
        self.account(len(json.dumps(item, ensure_ascii=False).encode()))
        gid = hashlib.sha256(key.encode()).hexdigest()[:16]
        group = self.groups.setdefault(gid, dict(id=gid, name=label(name)[:100], folder=folder, chats=[]))
        group["chats"].append(item)

    def scan(self, kind, root, notes=False):
        names = {}
        if regular(root, True):
            paths = session_paths_for(kind, root)
            if kind == "codex" and regular(root / "session_index.jsonl"):
                names = {x.get("id"): x.get("thread_name") for x in rows(root / "session_index.jsonl")}
            if notes and kind in NOTES:
                for pattern in NOTES[kind] + ["skills/*/SKILL.md", "skills/*/*/SKILL.md"]:
                    for doc in children(root, pattern):
                        content = clean(read(doc, 1024 * 1024))
                        self.account(len(content.encode()))
                        self.notes.append(dict(name=f"{kind}/{doc.relative_to(root).as_posix()}", text=content))
        elif regular(root) and root.suffix.lower() in (".json", ".jsonl", ".zip", ".db"):
            if root.name.lower() in ("auth.json", "credentials.json", "secrets.json", "config.json", "settings.json"):
                raise ValueError("Choose a transcript or a conversation export")
            paths = [root]
        else:
            raise ValueError("Choose a harness folder, transcript, offline database or account export")
        for path in paths:
            ext = path.suffix.lower()
            fallback = ""
            if kind == "openclaw" and path.parent.name == "sessions":
                fallback = "OpenClaw " + path.parent.parent.name
            if ext == ".db":
                if kind not in ("opencode", "hermes") or path.name not in PATTERNS[kind]:
                    raise ValueError("Choose only state.db for Hermes or opencode.db for OpenCode")
                chats = database(kind, path)
            elif ext == ".jsonl":
                chats = [transcript(kind, path, names)]
            else:
                chats = exports(path)
            for chat in chats:
                self.add(kind, chat, fallback, path.parent.name == "archived_sessions")

    def result(self, selected=None):
        return dict(format="spindle-harness", version=1,
                    groups=[v for k, v in self.groups.items() if not selected or k in selected],
                    skipped=dict(self.skipped), notes=self.notes)


def main():
    if sys.version_info < (3, 11):
        sys.exit("Use Python 3.11 or later, or install Spindle’s Python runtime.")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", nargs=2, action="append", required=True, metavar=("HARNESS", "ROOT"),
                        help="Repeat to combine snapshots. Sources include " + ", ".join(SOURCES))
    parser.add_argument("--notes", action="store_true", help="Include allowlisted Markdown references for separate review")
    parser.add_argument("--project", action="append", help="Project ID from preview. Repeat for multiple groups.")
    parser.add_argument("--out", type=Path, help="Write selected groups to a new, private JSON transfer file")
    parser.add_argument("--pipe", action="store_true", help=argparse.SUPPRESS)
    args = parser.parse_args()
    book = Inventory()
    for kind, root in args.source:
        if kind not in SOURCES:
            parser.error("Unknown harness")
        book.scan(kind, Path(root), args.notes)
    if args.project and not set(args.project) <= book.groups.keys():
        parser.error("Project ID missing. Preview the sources again.")
    if args.out or args.pipe:
        if args.out and (not args.project or args.out.suffix.lower() != ".json"):
            parser.error("Use --project ID with a new .json destination")
        data = json.dumps(book.result(args.project), ensure_ascii=False, separators=(",", ":")).encode()
        if len(data) > LIMIT:
            raise ValueError("Transfer exceeds 256 MiB")
        if args.pipe:
            sys.stdout.buffer.write(data)
        else:
            with os.fdopen(os.open(args.out, os.O_WRONLY | os.O_CREAT | os.O_EXCL | getattr(os, "O_BINARY", 0), 0o600), "wb") as out:
                out.write(data)
        return
    for item in book.groups.values():
        print(item["id"], len(item["chats"]), "chats", item["name"], item["folder"])
    print(len(book.groups), "groups,", len(book.notes), "references. Skipped", dict(book.skipped))


if __name__ == "__main__":
    try:
        main()
    except (json.JSONDecodeError, UnicodeError, KeyError, TypeError, AttributeError, IndexError, RecursionError, zipfile.BadZipFile):
        sys.exit("Invalid transcript or archive. Check the selected source format.")
    except (OSError, sqlite3.Error, RuntimeError):
        sys.exit("Could not read the selected snapshot or create a new transfer file. Check access and schema.")
    except ValueError as error:
        sys.exit(str(error) if type(error) is ValueError else "Invalid source.")
