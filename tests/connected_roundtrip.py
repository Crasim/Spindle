"""Manual integration QA. No signed-in profile or hosted provider required.

Run with the Rust test executable and 'codex', 'claude-code' or 'handoff' as arguments.
Serve canned replies on loopback, then verify native -> Spindle -> native.
"""
import http.server
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import threading


class Model(http.server.BaseHTTPRequestHandler):
    def log_message(self,*args):
        pass

    def send(self,data,status=200,typ="application/json"):
        payload=data.encode()
        self.send_response(status)
        self.send_header("Content-Type",typ)
        self.send_header("Content-Length",str(len(payload)))
        self.end_headers()
        self.wfile.write(payload)

    def do_GET(self):
        self.send('{"data":[],"models":[]}')

    def do_CONNECT(self):
        self.send("{}",403)

    def do_POST(self):
        body=self.rfile.read(int(self.headers["Content-Length"])).decode()
        try:
            req=json.loads(body)
        except ValueError:
            self.send("{}")
            return
        if "count_tokens" in self.path:
            self.send('{"input_tokens":50}')
            return
        if not any(x in self.path for x in ("responses","messages")):
            self.send("{}")
            return
        turn=next((x for x in ("THIRD","SECOND","FIRST") if "LANTERN_"+x in body),None)
        if turn:
            self.server.observed[turn]=("LANTERN_REPLY_ONE" in body,"LANTERN_REPLY_TWO" in body)
        n={"FIRST":"ONE","SECOND":"TWO","THIRD":"THREE"}.get(turn,"AUX")
        text="LANTERN_REPLY_"+n
        uid="msg_"+n
        events=[]
        if "responses" in self.path:
            item=dict(type="message",role="assistant",id=uid,status="in_progress",content=[])
            part=dict(type="output_text",text=text,annotations=[])
            rid="resp_"+n
            events=[
                dict(type="response.created",response=dict(id=rid,status="in_progress",output=[])),
                dict(type="response.output_item.added",output_index=0,item=item),
                dict(type="response.content_part.added",output_index=0,item_id=uid,content_index=0,part=dict(part,text="")),
                dict(type="response.output_text.delta",output_index=0,item_id=uid,content_index=0,delta=text),
                dict(type="response.output_text.done",output_index=0,item_id=uid,content_index=0,text=text),
                dict(type="response.content_part.done",output_index=0,item_id=uid,content_index=0,part=part),
                dict(type="response.output_item.done",output_index=0,item=dict(item,status="completed",content=[part])),
                dict(type="response.completed",response=dict(id=rid,status="completed",output=[dict(item,status="completed",content=[part])],
                    usage=dict(input_tokens=50,output_tokens=5,total_tokens=55)))]
        else:
            msg=dict(type="message",role="assistant",id=uid,model=req.get("model"),content=[],
                     stop_reason=None,stop_sequence=None,usage={"input_tokens":50,"output_tokens":0})
            if not req.get("stream"):
                self.send(json.dumps(dict(msg,content=[dict(type="text",text=text)],stop_reason="end_turn")))
                return
            events=[dict(type="message_start",message=msg),
                    dict(type="content_block_start",index=0,content_block=dict(type="text",text="")),
                    dict(type="content_block_delta",index=0,delta=dict(type="text_delta",text=text)),
                    dict(type="content_block_stop",index=0),
                    dict(type="message_delta",delta=dict(stop_reason="end_turn",stop_sequence=None),usage=dict(output_tokens=5)),
                    dict(type="message_stop")]
        self.send("".join("event: "+e["type"]+"\ndata: "+json.dumps(e)+"\n\n" for e in events),typ="text/event-stream")


def run(binpath,kind,home,server):
    assert kind in ("codex","claude-code","handoff")
    project=home/"work"
    project.mkdir()
    (home/"test-only").touch()
    codex=kind!="claude-code"
    cli=shutil.which("codex.exe" if codex else "claude.exe") if os.name=="nt" else shutil.which("codex" if codex else "claude")
    assert cli,"Install the native CLI for this check"
    base="http://127.0.0.1:%d"%server.server_port
    if codex:
        (home/"config.toml").write_text('model = "gpt-5"\nmodel_provider = "fixture"\n'
            '[model_providers.fixture]\nname = "Fixture"\nwire_api = "responses"\n'
            'env_key = "OPENAI_API_KEY"\nsupports_websockets = false\nbase_url = "'+base+'/v1"\n')
    env={k:v for k,v in os.environ.items() if k.upper() in (
        "SYSTEMROOT","WINDIR","SYSTEMDRIVE","COMSPEC","PATHEXT","PATH","PROGRAMFILES","PROGRAMFILES(X86)","TEMP","TMP","LANG")}
    env.update(CODEX_HOME=str(home),CLAUDE_CONFIG_DIR=str(home),USERPROFILE=str(home),HOME=str(home),
               LOCALAPPDATA=str(home),APPDATA=str(home),SPINDLE_DATA_DIR=str(home/"spindle"),
               SPINDLE_TEST_LIBRARY=str(home),SPINDLE_TEST_SOURCE=kind,NO_PROXY="127.0.0.1,localhost",
               HTTP_PROXY=base,HTTPS_PROXY=base,no_proxy="127.0.0.1,localhost",
               OPENAI_BASE_URL=base+"/v1",OPENAI_API_KEY="test-only",CODEX_API_KEY="test-only",
               ANTHROPIC_BASE_URL=base,ANTHROPIC_API_KEY="test-only",CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC="1",
               DISABLE_AUTOUPDATER="1",DISABLE_TELEMETRY="1",NO_COLOR="1")
    env["PATH"]=str(Path(cli).parent)+os.pathsep+env["PATH"]
    def call(args,prompt=None):
        p=subprocess.run(args,env=env,cwd=project,input=prompt or "",text=True,encoding="utf8",errors="replace",
                         stdout=subprocess.PIPE,stderr=subprocess.PIPE,timeout=60)
        if p.returncode:
            raise RuntimeError((p.stdout[-1100:],p.stderr[-650:]))
        return p.stdout
    def direct(prompt,sid=None,codex=codex,cli=cli):
        if codex:
            args=[cli,"exec","--json","--skip-git-repo-check","--sandbox","read-only"]
            if sid:
                args+=["resume",sid]
            args+=["-"]
        else:
            args=[cli,"--print","--output-format","json","--tools","","--disable-slash-commands","--strict-mcp-config",
                  "--settings",'{"disableAllHooks":true}',"--permission-mode","dontAsk"]
            if sid:
                args+=["--resume",sid]
        return call(args,prompt)
    first=direct("LANTERN_FIRST")
    assert "LANTERN_REPLY_ONE" in first,first[-400:]
    if codex:
        sid=next(json.loads(l)["thread_id"] for l in first.splitlines() if '"thread_id"' in l)
    else:
        sid=json.loads(first)["session_id"]
    print(kind,"created a session",flush=True)
    if kind=="handoff":
        claude=shutil.which("claude.exe" if os.name=="nt" else "claude")
        assert claude,"Install Claude Code for the cross-app check"
        env["PATH"]=str(Path(claude).parent)+os.pathsep+env["PATH"]
        assert "LANTERN_REPLY_AUX" in direct("DESTINATION_ONLY",codex=False,cli=claude)
        call([binpath,"libraries::handoff::tests::isolated_native_handoff","--exact","--ignored","--nocapture"])
        assert server.observed["SECOND"][0] and server.observed["THIRD"]==(True,True),server.observed
        print("Codex -> Claude Code -> Codex verified in temporary native sessions using loopback")
        return
    call([binpath,"libraries::tests::isolated_real_cli","--exact","--ignored","--nocapture"])
    assert server.observed["SECOND"][0],server.observed
    third=direct("LANTERN_THIRD",sid)
    assert "LANTERN_REPLY_THREE" in third and server.observed["THIRD"]==(True,True),server.observed
    print(kind,"three turns in the same session, both prior replies in final native context")


if __name__=="__main__":
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as d, http.server.ThreadingHTTPServer(("127.0.0.1",0),Model) as srv:
        srv.observed={}
        threading.Thread(target=srv.serve_forever,daemon=True).start()
        try:
            run(str(Path(sys.argv[1]).resolve()),sys.argv[2],Path(d),srv)
        finally:
            srv.shutdown()
