"""Synthetic source fixtures for the exact process used by Connected chats."""
import json
import os
import sqlite3
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

LIB=Path(__file__).resolve().parents[1]/"src"/"pylib"
CODE="\n".join((LIB/name).read_text(encoding="utf8") for name in (
    "spindle_migrate.py","usage_history.py","project_history.py","connected.py"))
SOURCES=["codex","claude-code","opencode","hermes"]
RUN="import sys,json; code,payload=json.load(sys.stdin); exec(code,{'__name__':'connected_reader','request':payload})"
SID="802159f8-241f-4964-9144-0733d741ab5f"

def append(path,*rows):
    with path.open("a",encoding="utf-8") as f:
        for row in rows:
            f.write(json.dumps(row)+"\n")


def create(root):
    co=root/"sessions"/"2026"/"01"/"01"/"example.jsonl"
    co.parent.mkdir(parents=True)
    cl=root/"projects"/"sample"/(SID+".jsonl")
    cl.parent.mkdir(parents=True)
    append(co,dict(type="session_meta",payload=dict(id=SID,cwd=str(root))),
           dict(type="event_msg",payload=dict(type="user_message",message="first")),
           dict(type="event_msg",payload=dict(type="agent_message",message="secret reply")))
    append(root/"session_index.jsonl",dict(id=SID,thread_name="Alpha"))
    append(cl,dict(type="user",sessionId=SID,cwd=str(root),message=dict(role="user",content="first")),
           dict(type="assistant",sessionId=SID,message=dict(role="assistant",content=[
               dict(type="thinking",text="private thinking"),dict(type="text",text="secret reply")])))
    oc=sqlite3.connect(root/"opencode.db")
    oc.executescript("""
        PRAGMA journal_mode=WAL;
        CREATE TABLE session(id TEXT,title TEXT,directory TEXT,time_updated INT);
        CREATE TABLE message(id TEXT,session_id TEXT,data TEXT,time_created INT);
        CREATE TABLE part(id TEXT,message_id TEXT,data TEXT);
        CREATE TABLE session_v2(id TEXT,title TEXT,directory TEXT,time_updated INT);
        CREATE TABLE session_message(id TEXT,session_id TEXT,type TEXT,data TEXT,seq INT);
        CREATE TABLE session_part(ordinal INT,message_id TEXT,type TEXT,data TEXT);
        INSERT INTO session VALUES('ses_before','OpenCode 1','/test',100);
        INSERT INTO message VALUES('a','ses_before','{"role":"user"}',1),('b','ses_before','{"role":"assistant"}',2);
        INSERT INTO part VALUES('1','a','{"type":"text","text":"first"}'),('2','b','{"type":"text","text":"secret reply"}');
        INSERT INTO session_v2 VALUES('ses_after','OpenCode 2','/test',101);
        INSERT INTO session_message VALUES('x','ses_after','user','{"text":"first"}',1),('y','ses_after','assistant','{}',2);
        INSERT INTO session_part VALUES(1,'y','text','{"text":"secret reply"}');
    """)
    h=sqlite3.connect(root/"state.db")
    h.executescript("""
        PRAGMA journal_mode=WAL;
        CREATE TABLE sessions(id TEXT,title TEXT,model TEXT,started_at INT);
        CREATE TABLE messages(id INT,role TEXT,content TEXT,session_id TEXT);
        INSERT INTO sessions VALUES('20260101_143000_abc123','Hermes','m',102);
        INSERT INTO messages VALUES(1,'user','first','20260101_143000_abc123'),(2,'assistant','secret reply','20260101_143000_abc123');
    """)
    return co,cl,oc,h


class Connected(unittest.TestCase):
    def setUp(self):
        tmp=tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root=Path(tmp.name)
        self.env=dict(os.environ,CODEX_HOME=tmp.name,CLAUDE_CONFIG_DIR=tmp.name,
                      OPENCODE_DATA_DIR=tmp.name,HERMES_HOME=tmp.name)
        self.co,self.cl,self.oc,self.h=create(self.root)
        self.addCleanup(self.h.close)
        self.addCleanup(self.oc.close)

    def scan(self,previous=None,sources=SOURCES,bulk=(),wanted=None,selected="",focus=None,project_ids=None):
        prev=(previous or {}).get("entries",{})
        req=dict(sources=sources,wanted=list(prev) if wanted is None else wanted,bulk=bulk,selected=selected,focus=focus,project_ids=project_ids,
            index={v["fid"]:{i:j for i,j in v.items() if i not in (
                "lines","delegates","activity","inherited","inherited_jobs","history_gap")} for v in prev.values() if "fid" in v},
            loaded={k:v["revision"] for k,v in prev.items() if v.get("lines")},
            stamps={k:v["stamp"] for k,v in prev.items() if v.get("lines") and
                    (k!=selected or "delegates" in v or v["kind"] not in ("codex","claude-code"))})
        if (previous or {}).get("timeline",{}).get("key")==selected:
            req["project_cache"]=previous["timeline"]["cache"]
        data=subprocess.check_output([sys.executable,"-I","-S","-X","utf8","-c",RUN],
            input=json.dumps([CODE,req]).encode(),env=self.env)
        self.assertNotIn(b"private thinking",data)
        return json.loads(data)

    def worker(self,sid,topic="",day=1,project="A",title="Shared label",parent="parent",directory=()):
        file=self.cl.with_name(sid+".jsonl")
        t=f"2026-01-{day:02d}T00:01:00Z"
        base=dict(sessionId=sid,cwd="/work/farm",timestamp=t,projectsSession=True)
        wake=f'<wake><project type="project" id="{project}"><message from="human" trigger="true" id="request" sent-at="2026-01-01T00:00:00Z">Start {project} 🌾</message></project></wake>'
        relay=f'<relay from="coordinator" session="{parent}" reason="spawn"><note>Task {sid}</note></relay>'
        append(file, dict(base,type="user",isMeta=True,hearthRelayThreadTs=topic,
                         message=dict(role="user",content=relay)),
               dict(base,type="user",projectsUserTurn=True,message=dict(role="user",content=wake)))
        def call(name,args,data,key):
            append(file,dict(base,type="assistant",message=dict(role="assistant",content=[
                       dict(type="tool_use",id=key,name="mcp__hearthbot__"+name,input=args)])),
                       dict(base,type="user",message=dict(role="user",content=[
                       dict(type="tool_result",tool_use_id=key,content=json.dumps(data))])))
        if directory or topic:
            entries=[dict(thread_id=t,session_id=s,title=title) for t,s in directory]
            if topic:
                entries.append(dict(thread_id=topic,session_id="remote-"+topic,title=title))
            call("list_threads",{},dict(sessions=entries),"l")
        if topic:
            call("post_message",dict(text="Reply "+sid),dict(message_id="posted-"+sid,thread_id=topic),"p")
            call("read_project_chat",{},dict(messages=[
                dict(id="msg",created_at=t,author="agent",body="I'm on it."),
                dict(id="hidden",created_at=t,author="agent",body='{"kind":"status","text":"internal"}')]),"h")
        return file

    def test_saved_project_preview_only_reads_the_matching_directory_and_channel(self):
        source=self.worker("original","topic")
        self.worker("continuation","topic",day=2)
        self.worker("separate","topic",project="B")
        outside=self.worker("elsewhere","topic")
        other=source.parent.parent/"another"
        other.mkdir()
        outside.rename(other/outside.name)
        def preview(selected="", ids=("original",)):
            return self.scan(sources=["claude-code"],wanted=[],selected=selected,project_ids=ids)
        book=preview()
        entries={row["sid"]:row for row in book["entries"].values()}
        self.assertNotIn("elsewhere",entries)
        timeline=preview(entries["original"]["timeline"])["timeline"]
        self.assertEqual(set(timeline["cache"]),{entries[s]["key"] for s in ("original","continuation")})
        self.assertEqual(preview(ids=("../elsewhere",))["entries"],{})

    def test_assignment_requires_unique_project_scoped_parent_directory_match(self):
        core="01Ab"*6
        parent="session_"+core
        alias="cse_"+core
        self.worker("first",parent=parent)
        self.worker("short",parent=parent[:-1])
        self.worker("case",parent=parent.lower())
        self.worker("elsewhere","other",project="B",directory=[("foreign",alias)])
        book=self.scan(sources=["claude-code"])
        key=next(e["timeline"] for e in book["entries"].values() if e["sid"]=="first")
        def advance():
            nonlocal book
            book=self.scan(book,["claude-code"],wanted=[],selected=key)
            return {book["entries"][s["key"]]["sid"]:(t["id"] if not t["unlinked"] else "",s["via_parent"])
                    for t in book["timeline"]["topics"] for s in t["sources"]}
        self.assertEqual(advance()["first"],("",False))
        listing=self.worker("directory","other",directory=[("one",alias)])
        result=advance()
        self.assertEqual(result["first"],("one",True))
        self.assertEqual(result["case"],("",False))
        self.assertEqual(result["short"],("",False))
        self.assertNotIn("elsewhere",result)
        self.assertEqual(advance(),result)
        conflict=self.worker("different","third",directory=[("two",alias)])
        self.assertEqual(advance()["first"],("",False))
        conflict.unlink()
        self.assertEqual(advance()["first"],("one",True))
        direct=self.worker("explicit","two",parent=parent)
        result=advance()
        self.assertEqual(result["explicit"],("two",False))
        self.assertEqual(result["first"],("",False))
        direct.unlink()
        listing.unlink()
        self.assertEqual(advance()["first"],("",False))

    def test_topic_copy_never_displaces_identical_main_message(self):
        main=self.worker("first","topic1")
        file=self.worker("copy")
        base=dict(sessionId="copy",projectsSession=True,timestamp="2026-01-01T00:04:00Z")
        append(file,dict(base,type="assistant",message=dict(role="assistant",content=[
                   dict(type="tool_use",id="threadread",name="mcp__hearthbot__read_thread",input={})])),
               dict(base,type="user",message=dict(role="user",content=[
                   dict(type="tool_result",tool_use_id="threadread",content=json.dumps(dict(
                       thread_id="topic1",messages=[dict(id="msg",author="agent",body="I'm on it.",
                       created_at=base["timestamp"])])))])))
        for offset in [5,-5]:
            stamp=main.stat().st_mtime+offset
            os.utime(file,(stamp,stamp))
            book=self.scan(sources=["claude-code"])
            key=next(e["timeline"] for e in book["entries"].values() if e["sid"]=="first")
            view=self.scan(book,["claude-code"],wanted=[],selected=key)["timeline"]
            self.assertEqual([m["id"] for m in view["main"]],["request","msg"])
            self.assertEqual([m["id"] for t in view["topics"] for m in t["posts"]],["posted-first"])

    @unittest.skipUnless(os.environ.get("SPINDLE_LIBRARY_TEST_BIN"),"Requires the compiled Spindle test executable")
    def test_automatic_project_refresh(self):
        (self.root/"test-only").touch()
        core="01Xy"*6
        self.worker("first",parent="session_"+core)
        self.worker("topic","topic2",day=2,directory=[("topic1","cse_"+core)]).rename(self.root/"topic.jsonl")
        self.worker("next","topic1",day=3).rename(self.root/"next.jsonl")
        run=subprocess.run([os.environ["SPINDLE_LIBRARY_TEST_BIN"],
                            "desktop::connected::timeline::tests::automatic_project_refresh",
                            "--exact","--ignored","--nocapture"],
                           env=dict(self.env,SPINDLE_LIBRARY_FIXTURE=str(self.root)),capture_output=True,text=True,timeout=45)
        self.assertEqual(run.returncode,0,run.stdout+run.stderr)
        self.assertIn("1 passed",run.stdout)
        self.assertIn("Automatic scan for 3 sessions",run.stdout)

    def test_project_links_use_the_actual_call_ids_and_routed_messages(self):
        file=self.worker("one","topic1")
        def record(kind, **args):
            return json.dumps(dict(kind=kind,thread_root_id="topic1",text="Assigned",**args))
        def row(mid,body):
            return dict(id=mid,body=body,created_at="2026-01-01T00:00:00Z",author="agent")
        msgs=[row("start",record("thread_started",ack_message_id="ack")),row("ack","Working"),
              row("forward",record("message_routed",message_ids=["msg","msg"])),
              row("forward2",record("message_routed",message_ids="bad-id")),
              row("bad-id","No match"),row("same-text","Assigned")]
        base=dict(sessionId="one",projectsSession=True,timestamp="2026-01-02T00:00:00Z")
        append(file,dict(base,type="assistant",message=dict(role="assistant",content=[
            dict(type="tool_use",id="read-again",name="mcp__hearthbot__read_project_chat",input={})])),
            dict(base,type="user",message=dict(role="user",content=[
            dict(type="tool_result",tool_use_id="read-again",content=json.dumps(dict(messages=msgs)))])))
        index=self.scan(sources=["claude-code"])
        key=next(s["timeline"] for s in index["entries"].values() if s["sid"]=="one")
        book=self.scan(index,["claude-code"],wanted=[],selected=key)
        by_id={m["id"]:m.get("calls",[]) for m in book["timeline"]["main"]}
        for mid in ("start","ack","msg","forward","forward2"):
            self.assertEqual(by_id[mid],["topic1"])
        self.assertFalse(by_id["bad-id"] or by_id["same-text"])

    def test_dynamic_project_is_scoped_by_channel_and_topic_not_parent_or_title(self):
        self.worker("second","topic1",3)
        self.worker("first","topic1",2)
        self.worker("other","topic2",4)
        self.worker("separate",day=5)
        self.worker("foreign","topic1",project="B")
        index=self.scan(sources=["claude-code"])
        lookup={e["sid"]:e["timeline"] for e in index["entries"].values()}
        self.assertNotEqual(lookup["first"],lookup["foreign"])
        self.assertNotIn("timeline",index)
        book=self.scan(index,["claude-code"],wanted=[],selected=lookup["first"])
        self.assertFalse(any("lines" in e for e in book["entries"].values()))
        timeline=book["timeline"]
        self.assertEqual([m["text"] for m in timeline["main"]],["Start A 🌾","I'm on it."])
        self.assertNotIn("foreign", json.dumps(timeline))
        self.assertNotIn("internal", json.dumps(timeline))
        self.assertEqual(len(timeline["topics"]),3)
        self.assertEqual(sum(t["unlinked"] for t in timeline["topics"]),1)
        topic=next(t for t in timeline["topics"] if t["id"]=="topic1")
        self.assertEqual([p["task"] for p in topic["sources"]],["Task first","Task second"])
        self.assertEqual([p["text"] for p in topic["posts"]],["Reply first","Reply second"])

    def test_dynamic_blank_record_recovers_display_only_and_flags_scope(self):
        file=self.worker("first","topic1")
        with file.open("ab") as stream:
            stream.write(b"\0"*241313+b"\n")
        append(file,dict(type="assistant",sessionId="first",projectsSession=True,
                         message=dict(role="assistant",content="After the gap")))
        book=self.scan(sources=["claude-code"])
        key=next(k for k,v in book["entries"].items() if v["sid"]=="first")
        project=book["entries"][key]["timeline"]
        view=self.scan(book,["claude-code"],wanted=[],selected=project)["timeline"]
        self.assertEqual(view["missing"],1)
        self.assertTrue(view["topics"][0]["sources"][0]["unavailable"])
        self.assertEqual(len(view["main"]),2)
        bulk=self.scan(book,["claude-code"],wanted=[],bulk=["claude-code"])
        self.assertFalse(bulk["entries"][key].get("revision"))
        self.assertNotIn("lines",bulk["entries"][key])
        row=self.scan(bulk,["claude-code"],selected=key)["entries"][key]
        self.assertTrue(row["recovered"])
        self.assertFalse(row["revision"])
        self.assertEqual(row["lines"][-1]["content"],"After the gap")
        with file.open("ab") as stream:
            stream.write(b"\0bad json\n")
        self.assertTrue(self.scan(book,["claude-code"],selected=key)["entries"][key]["unavailable"])

    def test_dynamic_refresh_growth_partial_write_and_deleted_session(self):
        file=self.worker("first","topic1")
        index=self.scan(sources=["claude-code"])
        key=next(e["timeline"] for e in index["entries"].values() if e["timeline"])
        def load(book):
            return self.scan(book,["claude-code"],wanted=[],selected=key)
        first=load(index)
        self.assertEqual(first["timeline"],load(first)["timeline"])
        with file.open("ab") as f:
            f.write(b'{"type":"user",')
        pending=load(first)
        self.assertEqual(pending["timeline"]["missing"],1)
        self.assertEqual(pending["timeline"]["main"],first["timeline"]["main"])
        with file.open("ab") as f:
            f.write(b'"projectsSession":true}\n')
        self.worker("another","topic1",day=2)
        self.worker("third","topic2",day=3)
        refreshed=load(pending)
        self.assertEqual(len(refreshed["timeline"]["topics"]),2)
        self.assertEqual(refreshed["timeline"]["missing"],0)
        self.assertEqual(len(refreshed["timeline"]["cache"]),3)
        file.unlink()
        self.assertEqual(len(load(refreshed)["timeline"]["cache"]),2)

    def test_codex_keeps_forks_and_agents_distinct(self):
        for child,metadata in (("branch",dict(forked_from_id=SID)),
                               ("worker",dict(source={"subagent":{"thread_spawn":{"parent_thread_id":SID}}}))):
            append(self.co.with_name(child+".jsonl"),
                dict(type="session_meta",payload=dict(id=child,cwd=str(self.root),**metadata)),
                dict(type="event_msg",payload=dict(type="user_message",message="child task")))
        rows={e["sid"]:e for e in self.scan(sources=["codex"])["entries"].values()}
        self.assertEqual(rows["worker"]["parent"],rows[SID]["key"])
        self.assertEqual(rows["branch"]["parent"],rows[SID]["key"])
        self.assertEqual(rows["worker"]["relation"],"Subagent")
        self.assertEqual(rows["branch"]["relation"],"Branch")

    def test_claude_project_wake_and_late_title(self):
        self.cl.write_bytes(b"")
        text = '<wake><project><message trigger="true" from="human">Let&#39;s try 🌊</message></project></wake>'
        append(self.cl,dict(type="user",sessionId=SID,cwd="C:/work/GDOT",message=dict(role="user",content=text)),
               dict(type="assistant",sessionId=SID,cwd="C:/work/GDOT/temp",message=dict(role="assistant",content="Ok")))
        book=self.scan(sources=["claude-code"])
        key,entry=next(iter(book["entries"].items()))
        self.assertEqual((entry["project"],entry["title"]),("GDOT","Let's try 🌊"))
        entry["title"]="<wake>old"
        self.assertEqual(self.scan(book,sources=["claude-code"])["entries"][key]["title"],"Let's try 🌊")
        append(self.cl,dict(type="custom-title",customTitle="氷の森 🧊"))
        self.assertEqual(self.scan(book,sources=["claude-code"])["entries"][key]["title"],"氷の森 🧊")

    def test_single_thread_uses_verified_id_and_ignores_unrelated_logs(self):
        self.co=self.co.rename(self.co.with_name("rollout-2026-"+SID+".jsonl"))
        other=self.co.with_name("rollout-else.jsonl")
        other.write_bytes(self.co.read_bytes())
        with self.co.open("a",encoding="utf8") as f:
            for i,(kind,payload) in enumerate([
                ("compacted",{"message":"must not appear","replacement_history":["x"*500000]}),
                ("response_item",{"type":"reasoning","content":"private thinking"}),
                ("response_item",{"type":"custom_tool_call_output","output":"private thinking"}),
                ("event_msg",{"type":"task_started"}),
                ("response_item",{"type":"message","role":"user","content":"new"}),
                ("response_item",{"type":"message","role":"assistant","content":"answer"}),
            ]):
                f.write(json.dumps(dict(timestamp="2027-01-01",ordinal=i,type=kind,payload=payload),
                                   separators=(",",":"))+"\n")
        before=self.files()
        opened=self.scan(sources=["codex"],focus=SID)
        self.assertEqual(len(opened["entries"]),1)
        key,row=next(iter(opened["entries"].items()))
        self.assertEqual([m["content"] for m in row["lines"]],["first","secret reply","new","answer"])
        warm=self.scan(opened,sources=["codex"],focus=SID,selected=key)
        self.assertNotIn("lines",warm["entries"][key])
        for invalid in ("else","../"+SID,"*"):
            self.assertFalse(self.scan(sources=["codex"],focus=invalid)["entries"])
        self.assertEqual(before,self.files())

    def test_concurrent_append_returns_the_completed_prefix_then_catches_up(self):
        helpers={"__name__":"test"}
        exec(CODE,helpers)
        before=self.co.stat()
        stamp=helpers["file_stamp"](before)
        append(self.co,dict(type="event_msg",payload=dict(type="agent_message",message="after")))
        entry={}
        prefix=list(helpers["json_rows"](self.co,snapshot=before,codex=True))
        helpers["check_snapshot"](self.co,before,stamp,entry)
        self.assertTrue(entry["catching_up"])
        self.assertNotIn("after",json.dumps(prefix))
        self.assertIn("after",json.dumps(list(helpers["json_rows"](self.co))))
        self.co.write_bytes(b"{}\n")
        with self.assertRaises(ValueError):
            helpers["check_snapshot"](self.co,before,stamp,{})

    def test_codex_mixed_history_and_local_delegates(self):
        item=dict(type="McpToolCall",id="job",server="spindle_session",tool="spindle_delegate",
                  arguments=dict(model="worker",task="count"),status="completed",
                  result=dict(content=[dict(type="text",text="local worker answer")],isError=False))
        append(self.co,dict(type="event_msg",payload=dict(type="task_started")),
               dict(type="response_item",payload=dict(type="message",role="user",content="next")),
               dict(type="event_msg",payload=dict(type="item_completed",item=item)),
               dict(type="response_item",payload=dict(type="message",role="assistant",content="summary")))
        catalog=self.scan(sources=["codex"])
        key=next(iter(catalog["entries"]))
        shared=self.scan(catalog,sources=["codex"],bulk=["codex"],wanted=[])
        self.assertNotIn("local worker answer",json.dumps(shared))
        self.assertEqual([m["content"] for m in shared["entries"][key]["lines"]],
                         ["first","secret reply","next","summary"])
        opened=self.scan(shared,sources=["codex"],selected=key)["entries"][key]
        self.assertEqual(opened["revision"],shared["entries"][key]["revision"])
        self.assertEqual(opened["delegates"],[dict(model="worker",task="count",
                                                   answer="local worker answer",failed=False)])
        self.assertNotIn("lines",opened)

    def test_paginated_codex_fork_only_shows_local_prefix(self):
        def job(n):
            return dict(type="event_msg",payload=dict(type="item_completed",item=dict(
                type="McpToolCall",id=str(n),server="spindle_session",tool="spindle_delegate",
                arguments=dict(model="worker",task="count"),status="completed",
                result=dict(content=[dict(type="text",text=str(n))]))))

        rows=[json.loads(line) for line in self.co.read_bytes().splitlines()]+[job(1)]
        self.co.write_bytes(b"")
        append(self.co,*(dict(row,ordinal=i) for i,row in enumerate(rows)))
        end=self.co.stat().st_size
        append(self.co,dict(job(2),ordinal=len(rows)))
        child=self.co.with_name("fork.jsonl")
        def write_fork(parent,offset):
            child.write_bytes(b"")
            append(child,dict(type="session_meta",payload=dict(id="branch",history_mode="paginated",
                       forked_from_id=parent,forked_from_ordinal_exclusive=len(rows),
                       history_base=dict(thread_id=parent,end_byte_offset=offset,end_ordinal_exclusive=len(rows)))),
                   dict(type="event_msg",payload=dict(type="user_message",message="child")),job(3))

        write_fork(SID,end)
        catalog=self.scan(sources=["codex"])
        key=next(k for k,v in catalog["entries"].items() if v["sid"]=="branch")
        def read(selected):
            return self.scan(catalog,sources=["codex"],wanted=[key],selected=selected)["entries"][key]

        local=read(key)
        self.assertEqual([m["content"] for m in local["inherited"]],["first","secret reply"])
        self.assertEqual([m["answer"] for m in local["delegates"]],["1","3"])
        self.assertEqual(local["inherited_jobs"],1)
        shared=read("")
        self.assertNotIn("inherited",shared)
        self.assertNotIn("delegates",shared)
        self.assertEqual([m["content"] for m in shared["lines"]],["child"])
        self.assertEqual(local["revision"],shared["revision"])
        for parent,offset in ((SID,end-1),(SID,self.co.stat().st_size),("branch",end),("../outside",end)):
            write_fork(parent,offset)
            partial=read(key)
            self.assertTrue(partial["history_gap"])
            self.assertNotIn("inherited",partial)
            self.assertEqual([m["answer"] for m in partial["delegates"]],["3"])

    def test_claude_groups_by_request_and_keeps_native_activity_local(self):
        def line(role,content,**fields):
            return dict(type=role,sessionId=SID,cwd="/local",message=dict(role=role,content=content),**fields)
        def call(key,name,args):
            return line("assistant",[dict(type="tool_use",id=key,name=name,input=args)])
        def result(key,text,failed=False):
            return line("user",[dict(type="tool_result",tool_use_id=key,content=text,is_error=failed)])
        wake='<wake><project id="shared"><message from="human" trigger="true" id="request-1">Explore</message></project></wake>'
        self.cl.write_bytes(b"")
        append(self.cl,line("user",wake),line("assistant","Progress"),
               call("a","Agent",dict(subagent_type="Explore",description="Summarize",prompt="private worker prompt")),
               result("a","summary"),call("b","Task",dict(prompt="Report")),result("b","failed",True),
               call("x","Bash",dict(command="secret command")),result("x","private log"),
               call("p","mcp__hearthbot__post_message",dict(text="Final post")),result("p","ack"),
               call("q","mcp__hearthbot__post_message",dict(text="unsent")),result("q","error",True),
               call("r","mcp__claude-code-remote__send_message",dict(message="private relay")),result("r","ack"),
               line("assistant","Finished"))
        for i in range(2):
            append(self.cl.parent/f"peer{i}.jsonl",dict(line("user",wake.replace("request-1",f"request-{i+1}")),sessionId=f"peer{i}"))
        catalog=self.scan(sources=["claude-code"])
        by_id={s["sid"]:s for s in catalog["entries"].values()}
        key=by_id[SID]["key"]
        self.assertTrue(by_id[SID]["family"])
        self.assertEqual(by_id[SID]["family"],by_id["peer0"]["family"])
        self.assertNotEqual(by_id[SID]["family"],by_id["peer1"]["family"])
        bulk=self.scan(catalog,bulk=["claude-code"],wanted=[])
        local=self.scan(catalog,selected=key)["entries"][key]
        self.assertEqual(local["lines"],bulk["entries"][key]["lines"])
        self.assertEqual(local["revision"],bulk["entries"][key]["revision"])
        self.assertEqual(local["activity"],[dict(at=2,tools=4,posts=["Final post"])])
        self.assertEqual([(job["native_agent"],job["at"],job["failed"]) for job in local["delegates"]],
                         [(True,2,False),(True,2,True)])
        self.assertNotIn("Final post",json.dumps(bulk))
        self.assertNotIn("delegates",bulk["entries"][key])
        for hidden in ("private worker prompt","secret command","private log","unsent","private relay"):
            self.assertNotIn(hidden,json.dumps(local))

    def test_opencode_sync_all_two_schemas_and_migration(self):
        self.oc.executescript("""
          ALTER TABLE session_v2 ADD COLUMN time_archived INT;
          INSERT INTO session_v2 VALUES('ses_before','Empty migration shell','/test',102,NULL);
          UPDATE session_v2 SET time_archived=303 WHERE id='ses_after';
        """)
        for i in range(67):
            sid=f"ses_{i}"
            self.oc.execute("INSERT INTO session_v2 VALUES(?,?,?,?,NULL)",(sid,sid,"/test",i+110))
            self.oc.execute("INSERT INTO session_message VALUES(?,?,?,?,?)",(sid,sid,"user",'{"text":"new"}',1))
        self.oc.commit()
        before=self.files()
        opts=dict(bulk=["opencode"],wanted=[])
        prev=None
        loaded={}
        for remaining in [5,0,0]:
            book=self.scan(prev,**opts)
            self.assertFalse(book["errors"])
            self.assertEqual(book["remaining"],remaining)
            batch={k:v for k,v in book["entries"].items() if v.get("lines")}
            self.assertTrue(all(r["kind"]=="opencode" for r in batch.values()))
            self.assertFalse(loaded.keys() & batch.keys())
            loaded.update(batch)
            book["entries"].update(loaded)
            prev=book
        self.assertEqual(len(loaded),69)
        self.assertEqual(sum(s["archived"] for s in loaded.values()),1)
        self.assertEqual(self.files(),before)
        key=next(k for k,s in loaded.items() if s["sid"]=="ses_before")
        self.assertEqual(len(loaded[key]["lines"]),2)
        self.oc.executescript("""INSERT INTO session_message VALUES('later','ses_before','user','{"text":"migrated"}',1);""")
        changed=self.scan(prev,**opts)
        self.assertEqual(changed["entries"][key]["lines"],[dict(role="user",content="migrated")])
        self.assertEqual(sum(bool(s.get("lines")) for s in changed["entries"].values()),1)

    def test_live_wal_and_all_four(self):
        self.assertFalse(self.scan(sources=[])["entries"])
        catalog=self.scan()
        self.assertEqual(len(catalog["entries"]),5,catalog)
        self.assertNotIn("secret reply",json.dumps(catalog))
        opened=self.scan(catalog)
        for row in opened["entries"].values():
            self.assertEqual([m["content"] for m in row["lines"]],["first","secret reply"])
        self.assertNotIn("secret reply",json.dumps(self.scan(opened)))
        append(self.co,dict(type="event_msg",payload=dict(type="user_message",message="second")))
        append(self.cl,dict(type="user",sessionId=SID,message=dict(role="user",content="second")))
        self.oc.executescript("""
          INSERT INTO message VALUES('c','ses_before','{"role":"user"}',3);
          INSERT INTO part VALUES('3','c','{"type":"text","text":"second"}');
          INSERT INTO session_message VALUES('z','ses_after','user','{"text":"second"}',3);
        """)
        self.h.execute("INSERT INTO messages VALUES(3,'user','second','20260101_143000_abc123')")
        self.h.commit()
        synced=self.scan(opened)
        for key,row in synced["entries"].items():
            self.assertEqual(row["lines"][-1]["content"],"second",row)
            self.assertNotEqual(row["revision"],opened["entries"][key]["revision"])

    def test_sync_all_batches_archived_and_future_chats_without_loading_other_sources(self):
        archive=self.root/"archived_sessions"
        archive.mkdir()
        for i in range(70):
            co=(archive if i%2 else self.co.parent)/f"{i}.jsonl"
            append(co,dict(type="session_meta",payload=dict(id=f"codex-{i}",cwd=str(self.root))),
                   dict(type="event_msg",payload=dict(type="user_message",message=f"Codex {i}")))
            append(self.cl.parent/f"{i}.jsonl",dict(type="user",sessionId=f"claude-{i}",
                   message=dict(role="user",content=f"Claude {i}")))
        before=self.files()
        options=dict(bulk=["codex","claude-code"],wanted=[])
        prev=None
        loaded={}
        for remaining in (78,14,0,0):
            result=self.scan(prev,**options)
            self.assertEqual(result["remaining"],remaining)
            batch={k:s for k,s in result["entries"].items() if s.get("lines")}
            self.assertLessEqual(len(batch),64)
            self.assertFalse(loaded.keys() & batch.keys())
            loaded.update(batch)
            # Mirror the Rust controller's reuse of unchanged transcripts.
            result["entries"].update(loaded)
            prev=result
        self.assertEqual(len(loaded),142)
        self.assertEqual(sum(row["archived"] for row in loaded.values()),35)
        self.assertEqual({s["kind"] for s in loaded.values()},set(options["bulk"]))
        self.assertEqual(self.files(),before)
        append(self.cl.parent/"later.jsonl",dict(type="user",sessionId="later",
               message=dict(role="user",content="new after opt-in")))
        append(self.co,dict(type="event_msg",payload=dict(type="agent_message",message="continued")))
        later=self.scan(prev,**options)
        self.assertEqual({s["lines"][-1]["content"] for s in later["entries"].values() if s.get("lines")},
                         {"continued","new after opt-in"})
        only=self.scan(bulk=["claude-code"],wanted=[])
        self.assertEqual({s["kind"] for s in only["entries"].values() if s.get("lines")},{"claude-code"})

    def test_unfinished_append_and_recovery(self):
        before=self.scan(self.scan())
        key=next(k for k,v in before["entries"].items() if v["kind"]=="codex")
        with self.co.open("a") as f:
            f.write('{"type":"event_msg","payload":')
        partial=self.scan(before)
        self.assertTrue(partial["entries"][key]["unavailable"])
        with self.co.open("a") as f:
            f.write('{"type":"agent_message","message":"recovered"}}\n')
        self.assertEqual(self.scan(partial)["entries"][key]["lines"][-1]["content"],"recovered")

    def test_source_isolation_and_renames(self):
        catalog=self.scan(sources=["codex"])
        self.assertEqual(len(catalog["entries"]),1)
        key=next(iter(catalog["entries"]))
        append(self.root/"session_index.jsonl",dict(id=SID,thread_name="New name"))
        self.assertEqual(self.scan(catalog,["codex"])["entries"][key]["title"],"New name")
        self.co.unlink()
        self.assertEqual(self.scan(catalog,["codex"])["entries"],{})

    def files(self):
        # The live SQLite SHM file is a transient reader lock table.
        # Check all directory entries, timestamps and durable data byte-for-byte.
        return {p.relative_to(self.root): None if p.name.endswith("-shm")
                else (p.stat().st_mtime_ns,p.read_bytes())
                for p in self.root.rglob("*") if p.is_file()}

    def test_reading_live_and_closed_profiles_never_edits_history(self):
        for active in (True,False):
            if not active:
                self.oc.close()
                self.h.close()
            before=self.files()
            opened=self.scan(self.scan())
            self.assertEqual(len(opened["entries"]),5)
            self.assertTrue(all(len(v["lines"])==2 for v in opened["entries"].values()))
            self.assertEqual(before,self.files())

    @unittest.skipUnless(os.environ.get("SPINDLE_LIBRARY_TEST_BIN"),"Set SPINDLE_LIBRARY_TEST_BIN to the compiled Rust test executable")
    def test_compiled_branches_leave_all_sources_unchanged(self):
        (self.root/"test-only").touch()
        before=self.files()
        run=subprocess.run([os.environ["SPINDLE_LIBRARY_TEST_BIN"],"libraries::tests::isolated_read_only_branches",
                            "--exact","--ignored","--nocapture"],
                           env=dict(self.env,SPINDLE_LIBRARY_FIXTURE=str(self.root)),capture_output=True,text=True,timeout=45)
        self.assertEqual(run.returncode,0,run.stdout+run.stderr)
        self.assertIn("1 passed",run.stdout)
        self.assertEqual(before,self.files())


if __name__=="__main__":
    unittest.main()
