"""Offline checks. No home directory, installed harness or real vault is read."""
import importlib.util
import json
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
import unittest
import zipfile

SCRIPT = Path(__file__).resolve().parents[1] / "src/pylib/spindle_migrate.py"
spec = importlib.util.spec_from_file_location("migrate", SCRIPT)
m = importlib.util.module_from_spec(spec)
spec.loader.exec_module(m)


class ImportTest(unittest.TestCase):
    def setUp(self):
        d = tempfile.TemporaryDirectory()
        self.addCleanup(d.cleanup)
        self.root = Path(d.name)
        self.book = m.Inventory()

    def write(self, name, data):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(data, encoding="utf8")
        return path

    def session(self, path, *rows):
        return self.write(path, "\n".join(map(json.dumps, rows)))

    def test_claude_folder_levels_and_session_consistent(self):
        path="d/projects/c--work-GDOT/main.jsonl"
        msg=dict(type="user",sessionId="one",cwd="C:/work/GDOT",message=dict(role="user",
            content='<wake reason="mention"><project><message from="human">Hello &amp; 你好</message></project></wake>'))
        self.session(path,msg,dict(msg,cwd="C:/work/GDOT/temp"))
        self.session("d/projects/c--work-GDOT/main/subagents/agent.jsonl",dict(msg,sessionId="helper"))
        for folder in ("d","d/projects","d/projects/c--work-GDOT",path):
            book=m.Inventory()
            book.scan("claude-code",self.root/folder)
            group,=book.groups.values()
            self.assertEqual(group["name"],"GDOT")
            chat,=group["chats"]
            self.assertEqual((chat["origin"],chat["title"]),("claude-code:one","Hello & 你好"))
        self.session("d/projects/other/main.jsonl",dict(msg,sessionId="two",cwd="D:/elsewhere/GDOT"))
        self.book.scan("claude-code",self.root/"d")
        self.assertEqual(len(self.book.groups),2)

    def test_chatgpt_export_title_recovery(self):
        for raw in ('{"key":"value"}',"9cd10eac-203d-4257-975b-28830cf45b1d","ðŸ broken","作品 🦉"):
            book=m.Inventory()
            book.add("openai",dict(title=raw,conversation_id="a",current_node="x",mapping={
                "x":dict(message=dict(author=dict(role="user"),content=dict(parts=["## My request for Codex:\n你好 🦊"])))}))
            self.assertEqual(next(iter(book.groups.values()))["chats"][0]["title"],
                raw if raw.startswith("作品") else "你好 🦊")

    def test_folder_group_titles_redaction_and_references(self):
        self.session("c/session_index.jsonl", dict(id="a", thread_name="Review"))
        self.session("c/sessions/2026/12/18/one.jsonl",
                     dict(type="session_meta", payload=dict(id="a", cwd="C:\\Work\\Garden")),
                     dict(type="event_msg", timestamp="2026-12-01T01:00:00Z",
                          payload=dict(type="user_message", message="Check sk-0123456789abcdef")),
                     dict(type="event_msg", timestamp="2026-12-01T01:01:00Z",
                          payload=dict(type="agent_message", message="Done")),
                     dict(type="event_msg", payload=dict(type="token_count",
                          info=dict(total_token_usage=dict(input_tokens=24, output_tokens=6)))))
        self.write("c/auth.json", "BAD CREDENTIAL")
        self.write("c/vault.kdbx", "FAKE FILE")
        self.write("c/skills/plan/SKILL.md", "Idea")
        self.session("d/projects/same/t.jsonl",
                     dict(type="user", sessionId="b", cwd="c:/work/garden", message=dict(role="user", content="Hi")),
                     dict(type="assistant", isSidechain=True, message=dict(role="assistant", content="hidden")),
                     dict(type="assistant", message=dict(role="assistant", content=[
                         dict(type="thinking", text="hidden"), dict(type="text", text="Hey")])))
        self.book.scan("codex", self.root / "c", True)
        self.book.scan("claude-code", self.root / "d")
        self.book.scan("codex", self.root / "c")
        result = self.book.result()
        self.assertEqual(len(result["groups"]), 1)
        a, b = result["groups"][0]["chats"]
        self.assertEqual([a["title"], b["origin"]], ["Review", "claude-code:b"])
        self.assertEqual(a["usage"], dict(input=24, output=6, seconds=60))
        self.assertEqual(len(result["notes"]), 1)
        for secret in ("hidden", "BAD CREDENTIAL", "FAKE FILE", "0123456789"):
            self.assertNotIn(secret, json.dumps(result))
        self.assertEqual(self.book.skipped["duplicate"], 1)
        with self.assertRaises(ValueError):
            self.book.scan("codex", self.root/"c/vault.kdbx")

    def test_account_exports_branch_and_split(self):
        def node(role, text, parent=None):
            return dict(parent=parent, message=dict(author=dict(role=role), content=dict(parts=[text])))
        a = dict(id="a", title="Chat", project_id="p", mapping={
            "r": node("system","hidden"),"u":node("user","Prompt","r"),"a":node("assistant","Reply","u"),
            "b": node("assistant","other","u")}, current_node="a")
        with zipfile.ZipFile(self.root/"snapshot.zip","w") as z:
            z.writestr("x/conversations-001.json",json.dumps([a]))
            z.writestr("x/conversations-002.json",json.dumps([dict(a,id="b")]))
            z.writestr("../secrets.json", "never read")
        self.book.scan("openai",self.root/"snapshot.zip")
        g, = self.book.groups.values()
        self.assertEqual(len(g["chats"]),2)
        self.assertEqual([r["content"] for r in g["chats"][0]["messages"]],["Prompt","Reply"])
        self.book.scan("claude",self.write("claude.json",json.dumps([dict(uuid="u",project_uuid="p",
                    chat_messages=[dict(sender="human",text="Hello")])])))
        self.assertEqual(len(self.book.groups),2)

    def test_hermes_and_opencode_sqlite_snapshots(self):
        db=sqlite3.connect(self.root/"state.db")
        db.executescript("""
            CREATE TABLE sessions(id TEXT,title TEXT,model TEXT,input_tokens INT,output_tokens INT);
            INSERT INTO sessions VALUES ('a','Ideas','model',100,4);
            CREATE TABLE messages(id INTEGER,session_id TEXT,role TEXT,content TEXT);
            INSERT INTO messages VALUES (1,'a','user','Hello'),(2,'a','tool','hidden'),(3,'a','assistant','Hi');
        """)
        db.close()
        db=sqlite3.connect(self.root/"opencode.db")
        db.executescript("""
            CREATE TABLE session(id TEXT,title TEXT,directory TEXT);
            INSERT INTO session VALUES ('abc','Fix','/src/notes');
            CREATE TABLE message(id TEXT,session_id TEXT,time_created INTEGER,data TEXT);
            INSERT INTO message VALUES ('m','abc',1,'{"role":"user"}');
            CREATE TABLE part(id TEXT,message_id TEXT,data TEXT);
            INSERT INTO part VALUES ('p','m','{"type":"text","text":"check it"}');
        """)
        db.close()
        before={p:p.read_bytes() for p in self.root.iterdir()}
        self.book.scan("hermes",self.root)
        self.book.scan("opencode",self.root)
        a,b = self.book.groups.values()
        self.assertEqual(a["chats"][0]["usage"],dict(input=100,output=4))
        self.assertEqual(len(a["chats"][0]["messages"]),2)
        self.assertEqual(b["name"],"notes")
        self.assertEqual({p:p.read_bytes() for p in self.root.iterdir()},before)
        self.write("state.db-wal","pending")
        with self.assertRaises(ValueError):
            self.book.scan("hermes",self.root)

    def test_openclaw_and_portable_cli(self):
        self.session("agents/one/sessions/session.jsonl",
                     dict(type="session",id="123",cwd="/data/prism"),
                     dict(type="message",message=dict(role="user",content="Check it")),
                     dict(type="message",message=dict(role="assistant",content="Done",usage=dict(input=3,output=6))))
        self.write("another.json",json.dumps(dict(info=dict(id="other",directory="/else/prism"),
                   messages=[dict(info=dict(role="user"),parts=[dict(type="text",text="Elsewhere")])])))
        cmd=[sys.executable,"-I","-S",str(SCRIPT),"--source","openclaw",str(self.root),
             "--source","opencode",str(self.root/"another.json")]
        preview=subprocess.check_output(cmd,text=True)
        self.assertIn("2 groups",preview)
        self.assertNotIn("Check it",preview)
        options=["--project",preview.split()[0],"--out",str(self.root/"transfer.json")]
        subprocess.check_call(cmd+options)
        data=json.loads((self.root/"transfer.json").read_text(encoding="utf8"))
        g,=data["groups"]
        self.assertEqual(g["chats"][0]["usage"],dict(input=3,output=6))
        self.assertNotEqual(subprocess.run(cmd+options,capture_output=True).returncode,0)

    def test_untagged_account_chats_can_be_selected_independently(self):
        self.book.scan("openai", self.write("conversations.json", json.dumps([
            dict(id="one", messages=[dict(role="user", content="Technical review")]),
            dict(id="two", messages=[dict(role="user", content="Household chat")])
        ])))
        self.assertEqual(len(self.book.groups), 2)
        first = next(iter(self.book.groups))
        data = json.dumps(self.book.result([first]))
        self.assertIn("Technical review", data)
        self.assertNotIn("Household chat", data)

    def test_optional_references_and_idle_gaps(self):
        self.write("workspace/SOUL.md", "Do not activate")
        self.session("agents/one/sessions/ex.jsonl",
                     dict(type="session", id="one"),
                     dict(type="message", timestamp="2026-12-01T00:00:00Z",
                          message=dict(role="user", content="Hello")),
                     dict(type="message", timestamp="2026-12-01T00:00:04Z",
                          message=dict(role="assistant", content="Hi")),
                     dict(type="message", timestamp="2026-12-02T00:00:00Z",
                          message=dict(role="user", content="Another day")))
        self.book.scan("openclaw", self.root)
        self.assertFalse(self.book.notes)
        g, = self.book.groups.values()
        self.assertEqual(g["chats"][0]["usage"], {"seconds":4})
        self.assertNotIn("Do not activate", json.dumps(g))
        self.book.scan("openclaw", self.root, True)
        self.assertEqual(len(self.book.notes),1)

if __name__ == "__main__":
    unittest.main()
