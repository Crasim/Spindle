"""Time native startup, prolonged idle and shutdown with synthetic Spindle history.

python tests/windows_loaded_exit.py --mode window --dwell 125
python tests/windows_loaded_exit.py --mode tray --dwell 125
python tests/windows_loaded_exit.py --mode tray-late --chats 10001 --rows 12 --dwell 125
"""
import argparse
import ctypes as c
from ctypes import wintypes as w
import json
import os
from pathlib import Path
import shutil
import subprocess as sp
import tempfile
import time

from windows_exit import EXE, ROOT, USER, EXIT, WM_CLOSE, WM_COMMAND, eventually, owner, post, request, windows

USER.SendMessageTimeoutW.argtypes = (w.HWND, w.UINT, w.WPARAM, w.LPARAM, w.UINT, w.UINT, c.POINTER(c.c_size_t))


def conversation(number, rows):
    body = "Review the project timeline, open decisions, and recent changes. " * 10
    return {
        "goal": "",
        "thread": {"title": f"Synthetic {number}", "started": True, "model": "fixture",
                   "turns": {str(i): {"model": "fixture", "input": 200, "output": 150, "files": []}
                             for i in range(1, rows, 2)}},
        "history": [{"role": "assistant" if i % 2 else "user",
                     "content": f"## Thread {number} · row {i}\n\n{body}\n\n- Item {i}\n- Verify\n\n```rust\nlet row = {i};\n```"}
                    for i in range(rows)],
    }


def cli(folder, env):
    result = sp.run([EXE, "--cli"], cwd=folder, env=env, input=b"/status\n/exit\n",
                    capture_output=True, timeout=150)
    if result.returncode or b"outstanding" not in result.stdout:
        raise RuntimeError(f"CLI error {result.returncode}: {result.stderr[-500:]}")


def seed(folder, env, args):
    cli(folder, env)
    path, = (folder / "Spindle/state").glob("*/session.json")
    # Only the just-created disposable profile is seeded. The actual Spindle
    # migration writes the encrypted pages, manifest and lock used by the GUI.
    active = conversation(args.chats, args.active)
    active.update(preferences=dict(enter_sends=True, text_size=16, background=args.mode.startswith("tray"),
                                   ollama_on=False, block_web=True, start_on_sign_in=False),
                  model="fixture", development_only=True, chat_id=args.chats, queue=[], held=False,
                  serial=args.chats, drafts={}, skills={})
    with path.open("w", encoding="utf8") as sink:
        sink.write(json.dumps(active, ensure_ascii=False)[:-1] + ', "chats":{')
        for i in range(1, args.chats):
            if i > 1:
                sink.write(",")
            sink.write(f'"{i}":' + json.dumps(conversation(i, args.rows), ensure_ascii=False))
        sink.write("}}")
    start = time.monotonic()
    cli(folder, env)
    elapsed = time.monotonic() - start
    with path.open("rb") as f:
        assert f.read(18) == b"SPINDLE-SESSION-2\0"
    return dict(migration_cli_s=round(elapsed, 3),
                stored_mib=round(sum(p.stat().st_size for p in path.parent.iterdir() if p.is_file()) / 2**20, 2))


def exercise(folder, env, args, report):
    tray = args.mode.startswith("tray")
    flags = sp.STARTUPINFO()
    flags.dwFlags |= sp.STARTF_USESHOWWINDOW
    flags.wShowWindow = 4
    start = time.monotonic()
    def seconds():
        return round(time.monotonic() - start, 3)
    with (folder / "stderr.log").open("ab") as log:
        p = sp.Popen([EXE, "--development", folder], cwd=folder, env=env,
                     stdout=sp.DEVNULL, stderr=log, startupinfo=flags)
        try:
            def ready():
                if p.poll() is not None:
                    raise AssertionError(f"early exit {p.returncode}")
                return windows(p).get("main")
            main = eventually(ready, "native window", 130)
            report["window_s"] = seconds()
            if args.mode != "startup":
                eventually(lambda: USER.IsWindowVisible(main), "visible", 120)
                report["visible_s"] = seconds()
                if tray:
                    icon = eventually(lambda: windows(p).get("tray"), "tray", 120)
                def responsive():
                    return owner(main) == p.pid and USER.SendMessageTimeoutW(
                        main, 0, 0, 0, 2, 200, c.byref(c.c_size_t()))
                eventually(responsive, "responsive native window", 120)
                report["responsive_s"] = seconds()
                chats = request(folder, p, "chats", limit=args.chats)
                assert len(chats) == args.chats, f"expected {args.chats}, got {len(chats)}"
                assert chats[0]["messages"] == args.active
                assert sum(item["messages"] for item in chats) == report["messages"]
                report["history_checked_s"] = seconds()
                if args.mode == "tray":
                    post(p, main, WM_CLOSE)
                    eventually(lambda: not USER.IsWindowVisible(main), "hide", 12)
                    assert windows(p).get("tray") == icon
                print("Dwelling", json.dumps(report), flush=True)
                idle = time.monotonic()
                try:
                    p.wait(timeout=args.dwell)
                    raise AssertionError(f"exited while idle {p.returncode}")
                except sp.TimeoutExpired:
                    pass
                report["idle_s"] = round(time.monotonic() - idle, 3)
                assert bool(USER.IsWindowVisible(main)) == (args.mode != "tray")
                if args.mode == "tray-late":
                    USER.ShowWindowAsync(main, 7)
                    eventually(lambda: USER.IsIconic(main), "minimize")
                    hide = time.monotonic()
                    post(p, main, WM_CLOSE)
                    eventually(lambda: not USER.IsWindowVisible(main), "hide after idle", 12)
                    report["hide_s"] = round(time.monotonic() - hide, 3)
                    assert windows(p).get("tray") == icon
                    time.sleep(0.3)
            closing = time.monotonic()
            if tray:
                post(p, icon, WM_COMMAND, EXIT)
            else:
                post(p, main, WM_CLOSE)
            code = p.wait(timeout=20)
            report["close_s"] = round(time.monotonic() - closing, 3)
            assert code == 0, f"exit code {code}"
            assert not list((folder / "Spindle/control").glob("*.json")), "stale owner"
        finally:
            if p.poll() is None:
                p.kill()
                p.wait(timeout=5)
    cli(folder, env)
    report["reopened"] = True
    print("Completed", json.dumps(report), flush=True)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--mode", choices=["window", "tray", "tray-late", "startup"], default="window")
    parser.add_argument("--active", type=int, default=65536)
    parser.add_argument("--chats", type=int, default=1001)
    parser.add_argument("--rows", type=int, default=64)
    parser.add_argument("--dwell", type=float, default=125)
    parser.add_argument("--rounds", type=int, default=1)
    args = parser.parse_args()
    messages = args.active + (args.chats - 1) * args.rows
    if args.active < 65 or min(args.chats, args.rows, args.rounds) < 1 or args.dwell < 0:
        parser.error("Expected positive counts, at least 65 active messages, and nonnegative dwell")
    if shutil.disk_usage(ROOT / "target").free < 2**30 + messages * 3000:
        raise RuntimeError("Insufficient space for disposable fixture")
    output = Path(tempfile.mkdtemp(prefix="exit-loaded-", dir=ROOT / "target"))
    print(output, flush=True)
    # Keep only the report. A single seed can consume hundreds of MiB.
    with tempfile.TemporaryDirectory(dir=output) as workspace:
        run(args, messages, output, Path(workspace))


def run(args, messages, output, folder):
    env = dict(os.environ, LOCALAPPDATA=str(folder), APPDATA=str(folder), SPINDLE_GUI_LAUNCH="1",
               SPINDLE_DATA_DIR=str(folder / "Spindle"), SPINDLE_OLLAMA="http://127.0.0.1:1")
    info = dict(mode=args.mode, messages=messages, chats=args.chats, active=args.active)
    info.update(seed(folder, env, args))
    print("Seeded", json.dumps(info), flush=True)
    results = []
    for n in range(args.rounds):
        report = dict(info, round=n + 1)
        results.append(report)
        try:
            exercise(folder, env, args, report)
        except Exception as error:
            report["error"] = str(error)
            raise
        finally:
            (output / "results.json").write_text(json.dumps(results, indent=2), encoding="utf8")


if __name__ == "__main__":
    main()
