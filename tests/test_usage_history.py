"""Run the embedded usage scan against disposable directories and databases."""
import datetime
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
import time
import unittest


LIB = Path(__file__).resolve().parents[1] / "src/pylib"
CODE = "\n".join((LIB / path).read_text(encoding="utf-8") for path in
                 ("spindle_migrate.py", "usage_history.py"))
RUN = "import sys,json; code,payload=json.load(sys.stdin); exec(code,{'__name__':'usage_reader','request':payload})"


class UsageHistory(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.env = dict(os.environ, CODEX_HOME=temp.name, CLAUDE_CONFIG_DIR=temp.name,
                        HERMES_HOME=temp.name, OPENCODE_DATA_DIR=temp.name)
        self.now = int(time.time())
        self.at = datetime.datetime.fromtimestamp(self.now,datetime.timezone.utc).isoformat()
        self.cache = {}

    def scan(self, name):
        payload = dict(now=self.now, since=self.now-92*86400, sources=[name], cache=self.cache)
        data = subprocess.check_output([sys.executable,"-I","-S","-X","utf8","-c",RUN],
            input=json.dumps([CODE,payload]).encode(),env=self.env)
        self.assertNotIn(b"secret_chat_text",data)
        self.assertNotIn(b"private_request_id",data)
        report = json.loads(data)[name]
        self.cache[name] = report.pop("cache")
        return report["rows"][0]["totals"]

    def test_claude_append_partial_rewrite_and_repeated_block(self):
        f=self.root/"projects/temp/one.jsonl"
        f.parent.mkdir(parents=True)
        def block(n,out):
            return json.dumps(dict(type="assistant",timestamp=self.at,requestId="private_request_id",
                message=dict(id=n,role="assistant",content="secret_chat_text",model="alpha",
                    usage=dict(input_tokens=100,cache_read_input_tokens=800,cache_creation_input_tokens=100,
                               output_tokens=out))))+"\n"
        f.write_text(block("a",10))
        self.assertEqual(self.scan("claude-code")["input"],1000)
        with f.open("a") as file:
            file.write(block("a",50)+block("b",15)[:70])
        first=self.scan("claude-code")
        self.assertEqual((first["input"],first["output"],first["calls"]),(1000,50,1))
        with f.open("a") as file:
            file.write(block("b",15)[70:])
        second=self.scan("claude-code")
        self.assertEqual((second["output"],second["calls"]),(65,2))
        self.assertEqual(second,self.scan("claude-code"))
        f.write_text(block("c",20))
        self.assertEqual(self.scan("claude-code")["output"],20)

    def test_codex_snapshot_and_copy(self):
        f=self.root/"sessions/a.jsonl"
        f.parent.mkdir()
        u=dict(input_tokens=1000,cached_input_tokens=800,output_tokens=50,reasoning_output_tokens=20)
        rows=[dict(type="session_meta",payload=dict(id="s")),dict(type="turn_context",payload=dict(model="m")),
              dict(timestamp=self.at,type="token_usage_record",payload=dict(usage=u,response_id="private_request_id")),
              dict(timestamp=self.at,type="event_msg",payload=dict(type="token_count",info=dict(total_token_usage=u)))]
        text="\n".join(map(json.dumps,rows))+"\n"
        f.write_text(text)
        (f.parent/"b.jsonl").write_text(text)
        t=self.scan("codex")
        self.assertEqual((t["input"],t["output"],t["read"],t["reasoning"],t["calls"]),(1000,50,800,20,1))
        # Cumulative then per-response, split across an incremental check.
        (f.parent/"b.jsonl").unlink()
        f.write_text("\n".join(map(json.dumps,rows[:2]+rows[3:]))+"\n")
        self.assertEqual(self.scan("codex")["calls"],1)
        with f.open("a") as file:
            file.write(json.dumps(rows[2])+"\n")
        self.assertEqual(self.scan("codex"),t)

    def test_sqlite_summaries(self):
        db=sqlite3.connect(self.root/"state.db")
        db.execute("create table sessions(id text, model text, updated_at int,input_tokens int,output_tokens int)")
        db.execute("insert into sessions values('s','m',?,100,10)",(self.now,))
        db.commit()
        db.close()
        self.assertEqual(self.scan("hermes")["input"],100)
        db=sqlite3.connect(self.root/"opencode.db")
        db.execute("create table message(id text, time_created int, data text)")
        row=dict(role="assistant",modelID="m",tokens=dict(input=100,output=50,cache=dict(read=20,write=10)),cost=0.02)
        db.execute("insert into message values('m',?,?)",(self.now*1000,json.dumps(row)))
        db.commit()
        db.close()
        t=self.scan("opencode")
        self.assertEqual((t["input"],t["reported"]),(130,0.02))


if __name__=="__main__":
    unittest.main()
