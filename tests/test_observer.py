"""Check preflight on the built CLI with a local model catalog and no inference."""
import http.server
import json
import os
from pathlib import Path
import subprocess
import tempfile
import threading
import time
import unittest


class Catalog(http.server.BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def answer(self, obj):
        body = json.dumps(obj).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        self.answer({"models": [{"name": "fixture:latest", "size": 1000000}]})

    def do_POST(self):
        self.rfile.read(int(self.headers.get("Content-Length", 0)))
        if self.path != "/api/show":
            self.server.unexpected.append(self.path)
        self.answer({"capabilities": ["completion", "tools"],
                     "model_info": {"llama.context_length": 32000}, "done": True})


class Observer(unittest.TestCase):
    def test_untrusted_discovery_stops_locally_and_cli_gets_the_reason(self):
        binary = "spindle.exe" if os.name == "nt" else "spindle"
        default = Path(__file__).resolve().parents[1] / "target/debug" / binary
        exe = Path(os.environ.get("SPINDLE_TEST_BIN", default)).resolve()
        if not exe.is_file():
            self.skipTest("Build spindle or set SPINDLE_TEST_BIN")
        with tempfile.TemporaryDirectory() as tmp, http.server.ThreadingHTTPServer(("127.0.0.1", 0), Catalog) as server:
            server.unexpected = []
            threading.Thread(target=server.serve_forever, daemon=True).start()
            env = dict(os.environ, SPINDLE_OLLAMA=f"http://127.0.0.1:{server.server_port}",
                       SPINDLE_SERVE_IDLE="5", SPINDLE_DATA_DIR=tmp, LOCALAPPDATA=tmp,
                       APPDATA=tmp, USERPROFILE=tmp, HOME=tmp, XDG_STATE_HOME=tmp, XDG_DATA_HOME=tmp)

            def cli(*args):
                output = subprocess.check_output([exe, *args, "--json"], cwd=tmp,
                                                 env=env, timeout=25)
                return json.loads(output)

            # Keep the owner separate so an idle CLI client cannot lose its
            # acknowledgement when permission checks finish synchronously.
            owner = subprocess.Popen([exe, "serve"], cwd=tmp, env=env,
                                     stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                                     creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
            try:
                for _ in range(100):
                    if list((Path(tmp) / "control").glob("*.json")):
                        break
                    time.sleep(0.1)
                self.assertIsNone(owner.poll())
                for _ in range(30):
                    catalog = cli("models")
                    if catalog:
                        break
                    time.sleep(0.1)
                self.assertEqual([row["model"] for row in catalog], ["fixture:latest"])
                self.assertEqual(catalog[0]["trust"], "untrusted")
                status = cli("ask", "Find all saved 3D models in this project and present them using present_3d.",
                             "--model", "fixture:latest", "--wait", "10")
                self.assertEqual(status["state"], "failed")
                self.assertIn("Observer", status["answer"])
                self.assertIn("No prompt was sent", status["answer"])
                self.assertFalse(status["waiting_for_approval"])
                self.assertEqual(server.unexpected, [])
            finally:
                server.shutdown()
                try:
                    owner.wait(timeout=12)
                except subprocess.TimeoutExpired:
                    owner.terminate()
                    owner.wait(timeout=5)


if __name__ == "__main__":
    unittest.main()
