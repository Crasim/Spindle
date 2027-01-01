"""Read back native MCP delegation records. No credentials or network required."""
import json
import sys
from pathlib import Path

here = Path(__file__).resolve().parents[1] / "src" / "pylib"
reader = {"__name__": "test_companion", "request": {}}
for file in ("spindle_migrate.py", "usage_history.py", "project_history.py", "connected.py"):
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
    extra = dict(at=0, native_agent=False) if kind=="claude-code" else {}
    assert result["delegates"] == [dict(args, answer="42", failed=False, **extra)], kind
print("Claude and Codex fixtures: one result each, no unrelated tools or duplicate request records")


def completed(**changes):
    item = dict(type="McpToolCall", server="spindle_session", tool="spindle_delegate",
                id="a", arguments=args, status="completed",
                result=dict(content=[dict(type="text", text="42")], isError=False))
    item.update(changes)
    return dict(type="event_msg", payload=dict(type="item_completed", item=item))


def jobs_for(rows):
    entry = {}
    assert list(reader["delegated_rows"](iter(rows), "codex", entry)) == rows
    return entry["delegates"]


expected = [dict(args, answer="42", failed=False)]
assert jobs_for([completed()]) == expected
assert jobs_for([completed(), completed(), *codex]) == expected
assert jobs_for([*codex, completed()]) == expected
assert jobs_for([completed(server="other"), completed(tool="other"),
                 completed(arguments={"task": "missing model"}), completed(id=None),
                 dict(completed(), isSidechain=True), dict(completed(), isMeta=True),
                 dict(completed(), type="response_item"),
                 dict(type="event_msg", payload=dict(type="item_started",
                      item=completed()["payload"]["item"]))]) == []
errors = [completed(status="failed", result=None, error={"message": "offline"}),
          completed(id="b", result=dict(isError=True, content=[dict(type="text", text="limit")]))]
assert jobs_for([*errors, *codex]) == [dict(args, answer=s, failed=True) for s in ("offline", "limit")]
assert jobs_for([completed(result=None)]) == [dict(args, answer="", failed=False)]
jobs = jobs_for([completed(id=str(i)) for i in range(65)] + [completed(id="64")])
assert len(jobs) == 64
print("Codex completed MCP events: deduplication, scope, failures and limits passed")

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
