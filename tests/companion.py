"""Read back native MCP delegation records. No credentials or network required."""
import json
import sys
from pathlib import Path

here = Path(__file__).resolve().parents[1] / "src" / "pylib"
reader = {"__name__": "test_companion", "request": {}}
for file in ("spindle_migrate.py", "usage_history.py", "connected.py"):
    exec(compile((here / file).read_text(encoding="utf-8"), file, "exec"), reader)

tool = "mcp__spindle_session__spindle_delegate"
args = {"model": "model-A", "task": "count"}
claude = [
    {"type": "assistant", "message": {"content": [
        {"type": "tool_use", "id": "a", "name": tool, "input": args},
        {"type": "tool_use", "id": "private", "name": "Read", "input": {}}]}},
    {"type": "user", "message": {"content": [
        {"type": "tool_result", "tool_use_id": "a", "content": [{"type": "text", "text": "42"}]},
        {"type": "tool_result", "tool_use_id": "private", "content": "hidden"}]}}]
claude += [dict(row, type="api-request-blob") for row in claude]
codex = [
    {"type": "response_item", "payload": {
        "type": "function_call", "call_id": "a", "name": tool, "arguments": json.dumps(args)}},
    {"type": "response_item", "payload": {
        "type": "function_call_output", "call_id": "a", "output": "42"}}]
for kind, rows in (("claude-code", claude), ("codex", codex)):
    result = {}
    assert list(reader["delegated_rows"](rows, kind, result)) == rows
    assert result["delegates"] == [dict(args, answer="42", failed=False)], kind
print("Claude and Codex fixtures: one result each, no unrelated tools or duplicate request records")

if len(sys.argv) > 1:
    path = Path(sys.argv[1])
    kind = "claude-code"
    entry = {}
    records = reader["delegated_rows"](reader["json_rows"](path), kind, entry)
    chat = reader["transcript"](kind, path, {}, records=records)
    assert chat["id"] == path.stem
    entry.update(key="test", folder=chat.get("cwd", ""))
    reader["request"]["loaded"] = {}
    reader["materialize"](entry, chat["messages"])
    jobs = entry["delegates"]
    assert len(jobs) == len({j["model"] for j in jobs}) == 3
    assert all(j["answer"] and not j["failed"] for j in jobs)
    assert all(any(name in line["content"] for line in entry["lines"] if line["role"] == "assistant")
               and any(name in j["answer"] for j in jobs)
               for name in ("Ember Relay", "Ember Vector", "Quartz Heron"))
    print("Signal Station: three matched worker replies and all three callsigns in the saved parent")
