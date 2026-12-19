"""Windows-only end-to-end close tests. Never sends keys to the foreground window.

Run with python tests/windows_exit.py after building spindle --release. Each
child gets a unique app-data location. Reuses that child's profile on restart.
"""
import argparse
import ctypes as c
from ctypes import wintypes as w
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import socket
import subprocess as sp
import sys
import tempfile
import threading
import time

if sys.platform != "win32":
    raise SystemExit("Windows required")
if not __debug__:
    raise SystemExit("Run with Python assertions enabled")
USER = c.WinDLL("user32", use_last_error=True)
CALLBACK = c.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)
USER.EnumWindows.argtypes = (CALLBACK, w.LPARAM)
USER.GetWindowThreadProcessId.argtypes = (w.HWND, c.POINTER(w.DWORD))
USER.GetClassNameW.argtypes = USER.GetWindowTextW.argtypes = (w.HWND, w.LPWSTR, c.c_int)
USER.PostMessageW.argtypes = (w.HWND, w.UINT, w.WPARAM, w.LPARAM)
USER.IsWindowVisible.argtypes = USER.IsIconic.argtypes = (w.HWND,)
USER.ShowWindowAsync.argtypes = (w.HWND, c.c_int)
WM_CLOSE, WM_COMMAND, WM_SYSCOMMAND = 16, 273, 274
# muda 0.17 starts at 1000: menu, Open, Pause, Exit, then status items.
OPEN, EXIT = 1001, 1003
ROOT = Path(__file__).resolve().parents[1]
EXE = ROOT / "target/release/spindle.exe"
CASES = ["normal", "system", "startup", "minimize", "tray-visible", "tray-hidden",
         "tray-minimize", "tray-repeat", "tray-reopen", "tray-burst", "tray-control",
         "tray-service", "normal-busy", "tray-busy", "tray-catalog", "tray-service-catalog",
         "tray-busy-locked", "normal-busy-locked", "tray-minimize-hidden",
         "tray-busy-minimize", "tray-idle", "tray-service-stop", "standard", "tray-standard"]


class Model(BaseHTTPRequestHandler):
    """An Ollama fixture that holds a request until after shutdown."""

    def log_message(self, *args):
        pass

    def do_GET(self):
        self.rfile.read(int(self.headers.get("Content-Length", "0")))
        if self.path == self.server.block:
            self.server.waiting.set()
            self.server.release.wait(45)
        body = json.dumps({
            "/api/tags": {"models": [{"name": "qa:latest"}]},
            "/api/show": {"model_info": {"test.context_length": 16384}},
            "/api/chat": {"message": {"role": "assistant", "content": "Done"}, "done": True},
        }.get(self.path, {})).encode()
        try:
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
        except ConnectionError:
            pass

    do_POST = do_GET


def request(folder, p, op, **kwargs):
    files = list((folder / "Spindle/control").glob("*.json"))
    assert len(files) == 1, "expected one control endpoint"
    data = json.loads(files[0].read_text(encoding="utf8"))
    assert p.poll() is None and data["pid"] == p.pid
    with socket.create_connection(("127.0.0.1", data["port"]), timeout=4) as sock:
        sock.sendall((json.dumps(dict(op=op, token=data["token"], **kwargs)) + "\n").encode())
        with sock.makefile("rb") as stream:
            reply = json.loads(stream.readline())
        if isinstance(reply, dict) and "error" in reply:
            raise AssertionError(reply["error"])
        return reply


def owner(hwnd):
    pid = w.DWORD()
    USER.GetWindowThreadProcessId(hwnd, c.byref(pid))
    return pid.value


def windows(process):
    found = {}

    @CALLBACK
    def visit(hwnd, _):
        if owner(hwnd) == process.pid:
            title, name = c.create_unicode_buffer(160), c.create_unicode_buffer(160)
            USER.GetWindowTextW(hwnd, title, len(title))
            USER.GetClassNameW(hwnd, name, len(name))
            if name.value == "tray_icon_app":
                found["tray"] = hwnd
            elif title.value == "Spindle":
                found["main"] = hwnd
        return True

    USER.EnumWindows(visit, 0)
    return found


def eventually(fn, what, timeout=10):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        result = fn()
        if result:
            return result
        time.sleep(0.025)
    raise AssertionError("Timed out: " + what)


def post(process, hwnd, msg, code=0):
    assert process.poll() is None and owner(hwnd) == process.pid
    if not USER.PostMessageW(hwnd, msg, code, 0):
        raise c.WinError(c.get_last_error())


def run_case(folder, case, limit, server):
    service = "service" in case
    busy = "busy" in case
    catalog = "catalog" in case
    url = f"http://127.0.0.1:{server.server_port}"
    env = os.environ.copy()
    env.update(LOCALAPPDATA=str(folder), APPDATA=str(folder), SPINDLE_GUI_LAUNCH="1",
               SPINDLE_DATA_DIR=str(folder / "Spindle"), SPINDLE_OLLAMA="http://127.0.0.1:1")
    tray = case.startswith("tray")
    prefs = json.dumps(dict(enter_sends=True, text_size=16, background=tray,
                            start_on_sign_in=False, ollama_on=busy or catalog, ollama=url, block_web=True))
    setup = sp.run([EXE, "--cli"], input=f"/preferences {prefs}\n/exit\n", env=env, cwd=folder,
                   capture_output=True, timeout=20, text=True, encoding="utf8", errors="replace")
    if setup.returncode or "Preferences saved" not in setup.stdout:
        raise RuntimeError(f"setup: {setup.returncode} {setup.stdout[-400:]} {setup.stderr[-400:]}")
    flags = sp.STARTUPINFO()
    flags.dwFlags |= sp.STARTF_USESHOWWINDOW
    flags.wShowWindow = 4  # SW_SHOWNOACTIVATE
    server.block = "/api/chat" if busy else "/api/tags" if catalog else None
    server.release.clear()
    server.waiting.clear()
    launch = [EXE, "service", "--dir", folder] if service else [EXE, "--development", folder]
    if case.endswith("standard"):
        launch = [EXE]
    with (folder / "stderr.log").open("ab") as log:
        locked = None
        p = sp.Popen(launch, cwd=folder, env=env,
                     stdout=sp.DEVNULL, stderr=log, startupinfo=flags)
        try:
            def ready():
                if p.poll() is not None:
                    raise AssertionError(f"early exit {p.returncode}")
                handles = windows(p)
                if (service or "main" in handles) and ("tray" in handles or not tray):
                    return handles

            handles = eventually(ready, "window and tray initialization", 15)
            main = handles.get("main")
            if case != "startup" and not service:
                eventually(lambda: USER.IsWindowVisible(main), "window visible")
                time.sleep(0.28)
            assert request(folder, p, "ping")["ok"]
            if busy:
                eventually(lambda: request(folder, p, "models"), "test model")
                request(folder, p, "ask", text="Shutdown test", model="qa:latest")
            if busy or catalog:
                eventually(server.waiting.is_set, "in-flight model request", 5)
            if "minimize" in case:
                USER.ShowWindowAsync(main, 7)  # SW_SHOWMINNOACTIVE
                eventually(lambda: USER.IsIconic(main), "minimize")
            hide = case in ("tray-hidden", "tray-reopen", "tray-repeat", "tray-control",
                            "tray-catalog", "tray-minimize-hidden", "tray-idle", "tray-standard")
            if tray and (busy or hide):
                for _ in range(4 if case == "tray-reopen" else 1):
                    post(p, main, WM_CLOSE)
                    eventually(lambda: not USER.IsWindowVisible(main), "close to tray", 3)
                    assert p.poll() is None and windows(p).get("tray"), "X exited in tray mode"
                    if case == "tray-reopen":
                        post(p, handles["tray"], WM_COMMAND, OPEN)
                        eventually(lambda: USER.IsWindowVisible(main), "tray open", 3)
                time.sleep(4.3 if case == "tray-idle" else 0.15)
            if case == "tray-service-stop":
                eventually(lambda: request(folder, p, "status"), "service startup")
            if "locked" in case:
                # A Windows reader with no FILE_SHARE_DELETE prevents atomic replacement.
                locked = next((folder / "Spindle/state").glob("*/session.json")).open("rb")
            start = time.monotonic()
            if case == "tray-service-stop":
                stop = sp.run([EXE, "service", "stop", "--dir", folder], cwd=folder, env=env,
                              capture_output=True, timeout=limit)
                assert stop.returncode == 0, f"stop failed: {stop.stderr[-300:]}"
            elif case == "tray-control":
                assert request(folder, p, "exit")["ok"]
            elif tray:
                if case == "tray-burst":
                    post(p, main, WM_CLOSE)
                post(p, handles["tray"], WM_COMMAND, EXIT)
                if case == "tray-repeat":
                    for _ in range(5):
                        if p.poll() is None and owner(handles["tray"]) == p.pid:
                            USER.PostMessageW(handles["tray"], WM_COMMAND, EXIT, 0)
            elif case == "system":
                post(p, main, WM_SYSCOMMAND, 0xF060)
            else:
                post(p, main, WM_CLOSE)
            if locked:
                time.sleep(0.4)
                assert p.poll() is None, "exited without waiting for locked session"
                locked.close()
            try:
                code = p.wait(timeout=max(0, limit - (time.monotonic() - start)))
            except sp.TimeoutExpired:
                left = windows(p)
                raise AssertionError(f"still running after {limit}s; windows={list(left)} "
                                     f"visible={USER.IsWindowVisible(main)} minimized={USER.IsIconic(main)}")
            elapsed = time.monotonic() - start
            assert code == 0, f"exit code {code}"
            assert not list((folder / "Spindle/control").glob("*.json")), "stale owner"
        finally:
            if locked:
                locked.close()
            server.release.set()
            server.block = None
            if p.poll() is None:
                # Only a disposable child launched by this iteration, never an existing workspace.
                p.kill()
                p.wait(timeout=5)
    reopened = sp.run([EXE, "--cli"], input=b"/status\n/queue\n/exit\n", env=env, cwd=folder,
                      capture_output=True, timeout=10)
    assert reopened.returncode == 0, f"reopen failed: {reopened.stderr[-300:]}"
    assert b"outstanding" in reopened.stdout, "no session status after reopening"
    if busy:
        assert b"1 outstanding" in reopened.stdout and b"held" in reopened.stdout, reopened.stdout[-300:]
        assert b"Shutdown test" in reopened.stdout, "missing queued request after reopening"
    return elapsed


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--rounds", type=int, default=1)
    parser.add_argument("--limit", type=float, default=6)
    parser.add_argument("cases", nargs="*", default=CASES)
    args = parser.parse_args()
    if args.rounds < 1 or not 0 < args.limit <= 30 or set(args.cases) - set(CASES):
        parser.error(f"Expected positive rounds, 0 < limit <= 30 and cases from {CASES}")
    with ThreadingHTTPServer(("127.0.0.1", 0), Model) as server:
        server.release = threading.Event()
        server.waiting = threading.Event()
        server.block = None
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            return exercise(args, server)
        finally:
            server.shutdown()


def exercise(args, server):
    out = Path(tempfile.mkdtemp(prefix="exit-qa-", dir=ROOT / "target"))
    print(out, flush=True)
    rows = []
    for i in range(args.rounds):
        for case in args.cases:
            folder = out / f"{i + 1}-{case}"
            folder.mkdir()
            row = {"case": case, "round": i + 1}
            try:
                row["seconds"] = round(run_case(folder, case, args.limit, server), 3)
            except Exception as e:
                row["error"] = str(e)
            rows.append(row)
            print(json.dumps(row), flush=True)
            (out / "results.json").write_text(json.dumps(rows, indent=2), encoding="utf8")
    return int(any("error" in r for r in rows))


if __name__ == "__main__":
    sys.exit(main())
