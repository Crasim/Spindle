"""Exercise the packaged PHP point and Spindle's actual transport with disposable identities."""
from pathlib import Path
import argparse, hashlib, json, os, re, sqlite3, subprocess, sys, tempfile, time, urllib.request, urllib.parse, http.cookiejar, socket
from contextlib import contextmanager

@contextmanager
def server(root):
    with socket.socket() as sock:
        sock.bind(("127.0.0.1",0))
        port=sock.getsockname()[1]
    url=f"http://127.0.0.1:{port}/index.php"
    subprocess.run([sys.executable,Path(__file__).with_name("package-sync-host.py"),url,root,"--local-test"],check=True)
    p=subprocess.Popen(["php","-d","extension=sodium","-S",f"127.0.0.1:{port}","-t",root/"public"],stderr=subprocess.DEVNULL)
    try:
        for _ in range(40):
            try:
                with socket.create_connection(("127.0.0.1", port),timeout=1):
                    break
            except OSError:
                time.sleep(.1)
        yield root/"owner-access.txt"
    finally:
        p.terminate()
        p.wait(10)

def verify(access, exe):
    url,password,_ = access.read_text().splitlines()[:3]
    class StrictRedirect(urllib.request.HTTPRedirectHandler):
        def redirect_request(self,req,fp,code,msg,headers,newurl):
            if newurl != url:
                raise ValueError("Unexpected site redirect")
            return super().redirect_request(req,fp,code,msg,headers,newurl)
    opener=urllib.request.build_opener(urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()),StrictRedirect())
    opener.addheaders=[("User-Agent","Spindle-Sync-Validation/1.0")]
    def page(path="",**fields):
        data=urllib.parse.urlencode(fields).encode() if fields else None
        with opener.open(url+path,data,timeout=15) as response:
            return response.read().decode()
    def csrf(html):
        return re.search(r'name="csrf" value="([0-9a-f]+)"',html)[1]
    assert json.loads(page("?capabilities"))["viewer"]=="off"
    html=page()
    assert "Delivery overview" not in html
    html=page(password=password,csrf=csrf(html))
    assert "Delivery overview" in html
    html=page(add="1",csrf=csrf(html))
    code=re.search(r"<code>([a-f0-9]{40})</code>",html)[1]
    print("Dashboard authentication and one-time code OK",flush=True)
    test=subprocess.run([exe,"php_sync_point_roundtrip","--ignored","--nocapture"],stdout=subprocess.PIPE,check=True,env=dict(os.environ,SPINDLE_POINT_CODE=code,SPINDLE_POINT_URL=url))
    assert b"1 passed" in test.stdout
    print("Spindle transport and inventory test passed")
    html=page()
    assert "Revoked" in html and "Point test" not in html
    assert "Delivery overview" not in page(logout="1",csrf=csrf(html))
    print("Revocation, dashboard privacy and logout OK")

def test_replay(access):
    # Local only, independent of the Rust test. No live device or site secrets.
    import base64, secrets
    from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
    url,_,code=access.read_text().splitlines()[:3]
    key=Ed25519PrivateKey.generate()
    public=key.public_key().public_bytes_raw().hex()
    pool=secrets.token_hex(16)
    def signed(path,body,stamp=None,method="POST"):
        raw=json.dumps(body).encode()
        stamp=stamp or int(time.time()*1000)
        nonce=secrets.token_hex(16)
        msg=f"spindle-sync|{method}|{url}{path}|{stamp}|{nonce}|{hashlib.sha256(raw).hexdigest()}"
        signature=base64.b64encode(key.sign(msg.encode())).decode().rstrip("=")
        return urllib.request.Request(url,raw,headers={"x-spindle-"+k:v for k,v in
            dict(method=method,path=path,device=public,time=str(stamp),nonce=nonce,sig=signature).items()})
    def status(req):
        try:
            with urllib.request.urlopen(req,timeout=5) as r:
                return r.status
        except urllib.error.HTTPError as e:
            return e.code
    assert status(signed("/v1/spaces",dict(space=pool,device=public,setup=code)))==200
    path=f"/v1/spaces/{pool}/records?since=0"
    req=signed(path,{},method="GET")
    assert status(req)==200 and status(req)==409
    req=signed(path,{},method="GET")
    req.add_header("x-spindle-path",path+"1")
    assert status(req)==401
    assert status(signed(path,{},stamp=int(time.time()*1000)-360000,method="GET"))==401
    print("Replay, modified cursor and stale request rejected")
    def record(kind):
        obj=dict(v=1,space=pool,kind=kind,device=public,sig="")
        enc=lambda:json.dumps(obj,separators=(",",":")).encode()
        obj["sig"]=base64.b64encode(key.sign(enc())).decode().rstrip("=")
        return dict(id=hashlib.sha256(enc()).hexdigest(),data=base64.b64encode(enc()).decode())
    chat,project,device=map(record,("chat","project","devices"))
    def put(*rows):
        return status(signed(path.split("?")[0],dict(records=rows),method="PUT"))
    assert put(chat)==403 and put(project)==403 and put(device)==200
    password=access.read_text().splitlines()[1]
    opener=urllib.request.build_opener(urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()))
    def dashboard(**fields):
        with opener.open(url,urllib.parse.urlencode(fields).encode() if fields else None,timeout=5) as r:
            return r.read().decode()
    def csrf(html):
        return re.search(r'name="csrf" value="([0-9a-f]+)"',html)[1]
    token=csrf(dashboard(password=password,csrf=csrf(dashboard())))
    def visible(relay_only=False):
        req=signed(path,dict(relay_only=relay_only),method="GET")
        with urllib.request.urlopen(req,timeout=5) as r:
            ids=json.load(r)["ids"]
        req=signed(f"/v1/spaces/{pool}/get",dict(ids=[chat["id"],device["id"]],relay_only=relay_only))
        with urllib.request.urlopen(req,timeout=5) as r:
            rows=json.load(r)["records"]
        assert (chat["id"] in ids)==(chat["data"] in rows) and device["data"] in rows
        return chat["id"] in ids
    dashboard(csrf=token,group=pool,policy="history",allow="yes")
    assert put(chat)==200 and visible() and not visible(True)
    with sqlite3.connect(next(access.parent.glob(".spindle-sync-*/queue.sqlite"))) as db:
        expiry=db.execute("SELECT expires FROM queue WHERE id=?",(chat["id"],)).fetchone()
        db.executescript("ALTER TABLE pools DROP COLUMN relay_only; ALTER TABLE queue DROP COLUMN history_sender; PRAGMA user_version=3;")
        html=dashboard(csrf=token,group=pool,policy="relay")
        assert public[:12] in html and not visible() and put(project)==403
        assert db.execute("SELECT expires FROM queue WHERE id=?",(chat["id"],)).fetchone()==expiry
    db.close()
    print("Group restriction, v3 migration, sender attribution, preserved expiry and blocked reads and writes OK")

if __name__=="__main__":
    parser=argparse.ArgumentParser()
    parser.add_argument("exe",type=Path)
    parser.add_argument("--site-access",type=Path)
    args=parser.parse_args()
    if args.site_access:
        verify(args.site_access,args.exe)
    else:
        with tempfile.TemporaryDirectory() as temp:
            root=Path(temp)
            with server(root) as access:
                verify(access,args.exe)
                with sqlite3.connect(next(root.glob(".spindle-sync-*/queue.sqlite"))) as db:
                    results=db.execute("select count(*),sum(target<>''),sum(bytes) from queue").fetchone()
                    assert results[1]==2, results
                    assert db.execute("select max(expires) from frames").fetchone()[0]>time.time()+60
                    print("Queued records, addressed records and bytes:",results)
                db.close()
                test_replay(access)
