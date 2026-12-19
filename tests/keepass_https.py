"""Loopback-only TLS fixture for the opt-in Rust credential broker test.

Start in a new temporary directory. Read a synthetic key over a pipe and
return the port on stdout. No credentials are logged or sent off-device.
"""
import datetime
import hmac
import http.server
import ipaddress
import json
import pathlib
import ssl
import sys

from cryptography import x509
from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import ec
from cryptography.x509.oid import NameOID


def tls_context():
    key = ec.generate_private_key(ec.SECP256R1())
    name = x509.Name([x509.NameAttribute(NameOID.COMMON_NAME, "Spindle loopback test")])
    now = datetime.datetime.now(datetime.timezone.utc)
    certificate = (x509.CertificateBuilder()
                   .subject_name(name).issuer_name(name).public_key(key.public_key())
                   .serial_number(x509.random_serial_number())
                   .not_valid_before(now - datetime.timedelta(minutes=1))
                   .not_valid_after(now + datetime.timedelta(minutes=10))
                   .add_extension(x509.SubjectAlternativeName(
                       [x509.IPAddress(ipaddress.ip_address("127.0.0.1"))]), critical=False)
                   .add_extension(x509.BasicConstraints(ca=False, path_length=None), critical=True)
                   .sign(key, hashes.SHA256()))
    with open("fixture.pem", "xb") as out:
        out.write(certificate.public_bytes(serialization.Encoding.PEM))
    with open("fixture.key", "xb") as out:
        out.write(key.private_bytes(serialization.Encoding.PEM, serialization.PrivateFormat.PKCS8,
                                    serialization.NoEncryption()))
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain("fixture.pem", "fixture.key")
    pathlib.Path("fixture.key").unlink()
    return context


class Handler(http.server.BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def authorize(self):
        api = self.headers.get("x-api-key", "")
        bearer = self.headers.get("Authorization", "")
        if self.path == "/v1/messages" or (self.command == "GET" and api):
            return not bearer and hmac.compare_digest(api, self.server.expected)
        return not api and hmac.compare_digest(bearer, "Bearer " + self.server.expected)

    def send(self, code, data, mime="application/json"):
        self.send_response(code)
        self.send_header("Content-Length", str(len(data)))
        self.send_header("Content-Type", mime)
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        if self.path != "/v1/models" or not self.authorize():
            return self.send(401, b"{}")
        self.send(200, b'{"data":[{"id":"fixture-model"}]}')

    def do_POST(self):
        if not self.authorize():
            return self.send(401, b"{}")
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        if body.get("model") != "fixture-model" or not body.get("stream"):
            return self.send(400, b"{}")
        events = {
            "/v1/chat/completions": [
                {"choices": [{"delta": {"content": "verified"}, "finish_reason": "stop"}]},
                "[DONE]"],
            "/v1/responses": [
                {"type": "response.output_text.delta", "delta": "verified"},
                {"type": "response.completed", "response": {"status": "completed"}}],
            "/v1/messages": [
                {"type": "content_block_delta", "delta": {"type": "text_delta", "text": "verified"}},
                {"type": "message_stop"}],
        }.get(self.path)
        if not events:
            return self.send(404, b"{}")
        stream = "".join("data: " + (e if isinstance(e, str) else json.dumps(e)) + "\n\n" for e in events)
        self.send(200, stream.encode(), "text/event-stream")


if __name__ == "__main__":
    expected = sys.stdin.readline().strip()
    if not expected:
        raise SystemExit("Missing synthetic key")
    with http.server.HTTPServer(("127.0.0.1", 0), Handler) as server:
        server.expected = expected
        server.socket = tls_context().wrap_socket(server.socket, server_side=True)
        server.timeout = 60
        print(server.server_port, flush=True)
        # Exit when the parent closes its input pipe, including on test failure.
        import threading
        threading.Thread(target=server.serve_forever, daemon=True).start()
        sys.stdin.read()
        server.shutdown()
