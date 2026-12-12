"""Authenticated loopback Streamable HTTP bridge for the native stdio server.

One native MCP process per session preserves project and permission isolation.
This is an external adapter, never an editor subprocess or a second command kernel.
"""
import argparse
import atexit
import hmac
import ipaddress
import json
import os
import queue
import socket
import subprocess
import threading
import time
import uuid
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

MAX_BODY = 8 * 1024 * 1024
MAX_MESSAGE = 16 * 1024 * 1024
MAX_SESSIONS = 8
IDLE_SECONDS = 1800
CALL_SECONDS = 180


class Session:
    def __init__(self, command):
        self.process = subprocess.Popen(command, stdin=subprocess.PIPE,
                                        stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                                        creationflags=0x08000000 if os.name == "nt" else 0)
        self.messages = queue.Queue(maxsize=64)
        self.request_lock, self.write_lock = threading.Lock(), threading.Lock()
        self.last_used = time.monotonic()
        self.closed = threading.Event()
        threading.Thread(target=self._read, daemon=True).start()

    def _read(self):
        try:
            while not self.closed.is_set():
                line = self.process.stdout.readline(MAX_MESSAGE + 1)
                if not line or len(line) > MAX_MESSAGE or not line.endswith(b"\n"):
                    break
                message = json.loads(line)
                if not isinstance(message, dict):
                    break
                self.messages.put(message, timeout=5)
        except (ValueError, OSError, queue.Full):
            pass
        finally:
            self.closed.set()
            try:
                self.messages.put_nowait(None)
            except queue.Full:
                pass

    def send(self, message):
        with self.write_lock:
            if self.closed.is_set():
                raise ConnectionError("mcp.http.session_closed")
            self.process.stdin.write(json.dumps(message, separators=(",", ":")).encode() + b"\n")
            self.process.stdin.flush()
            self.last_used = time.monotonic()

    def call(self, message):
        with self.request_lock:
            self.send(message)
            deadline, preceding = time.monotonic() + CALL_SECONDS, []
            while time.monotonic() < deadline:
                reply = self.messages.get(timeout=max(0.01, deadline - time.monotonic()))
                if reply is None:
                    raise ConnectionError("mcp.http.session_closed")
                if reply.get("id") == message["id"] and ("result" in reply or "error" in reply):
                    return preceding, reply
                preceding.append(reply)
                if len(preceding) >= 64:
                    raise ConnectionError("mcp.http.message_budget")
            raise TimeoutError("mcp.http.call_timeout")

    def close(self):
        self.closed.set()
        if self.process.poll() is None:
            self.process.terminate()
            try:
                self.process.wait(timeout=3)
            except subprocess.TimeoutExpired:
                self.process.kill()
                self.process.wait()
        for stream in (self.process.stdin, self.process.stdout):
            try:
                stream.close()
            except OSError:
                pass


class Bridge(ThreadingHTTPServer):
    daemon_threads = True
    request_queue_size = 16

    def __init__(self, address, command, token, origins):
        super().__init__(address, Handler)
        self.command, self.token, self.origins = command, token, set(origins)
        self.sessions, self.sessions_lock = {}, threading.Lock()
        self.connection_budget = threading.BoundedSemaphore(24)

    def process_request(self, request, address):
        if not self.connection_budget.acquire(blocking=False):
            self.shutdown_request(request)
            return
        try:
            super().process_request(request, address)
        except Exception:
            self.connection_budget.release()
            raise

    def process_request_thread(self, request, address):
        try:
            super().process_request_thread(request, address)
        finally:
            self.connection_budget.release()

    def session(self, identifier=None, create=False):
        with self.sessions_lock:
            stale = [key for key, value in self.sessions.items()
                     if time.monotonic() - value.last_used > IDLE_SECONDS
                     and not value.request_lock.locked()]
            for key in stale:
                self.sessions.pop(key).close()
            if create:
                if len(self.sessions) >= MAX_SESSIONS:
                    raise OverflowError("mcp.http.session_budget")
                identifier = uuid.uuid4().hex
                self.sessions[identifier] = Session(self.command)
            return identifier, self.sessions.get(identifier)

    def remove(self, identifier):
        with self.sessions_lock:
            session = self.sessions.pop(identifier, None)
        if session:
            session.close()

    def close_sessions(self):
        for identifier in list(self.sessions):
            self.remove(identifier)


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def setup(self):
        super().setup()
        self.connection.settimeout(10)

    def log_message(self, *_):
        pass  # URLs, headers and tokens never enter access logs.

    def _reply(self, status, body=None, identifier=None, content_type="application/json"):
        data = b"" if body is None else body if isinstance(body, bytes) else json.dumps(body).encode()
        self.send_response(status)
        if status == 401:
            self.send_header("WWW-Authenticate", 'Bearer realm="aurarafi"')
        self.send_header("Content-Type", content_type)
        self.send_header("Content-Length", str(len(data)))
        self.send_header("Cache-Control", "no-store")
        self.send_header("Connection", "close")
        if identifier:
            self.send_header("Mcp-Session-Id", identifier)
        origin = self.headers.get("Origin")
        if origin in self.server.origins:
            self.send_header("Access-Control-Allow-Origin", origin)
            self.send_header("Access-Control-Expose-Headers", "Mcp-Session-Id")
            self.send_header("Vary", "Origin")
        self.end_headers()
        self.wfile.write(data)
        self.close_connection = True

    def _error(self, status, code):
        self._reply(status, {"jsonrpc": "2.0", "id": None,
                             "error": {"code": -32000, "message": code}})

    def _authorized(self):
        if self.path != "/mcp":
            self._error(404, "mcp.http.endpoint_unknown")
            return False
        origin = self.headers.get("Origin")
        if origin is not None and origin not in self.server.origins:
            self._error(403, "mcp.http.origin_denied")
            return False
        provided = self.headers.get("Authorization", "").encode()
        expected = ("Bearer " + self.server.token).encode()
        if not hmac.compare_digest(provided, expected):
            self._error(401, "mcp.http.authentication_required")
            return False
        return True

    def do_OPTIONS(self):
        if self.path != "/mcp" or self.headers.get("Origin") not in self.server.origins:
            self._error(403, "mcp.http.origin_denied")
            return
        self.send_response(204)
        self.send_header("Access-Control-Allow-Origin", self.headers["Origin"])
        self.send_header("Access-Control-Allow-Methods", "POST, GET, DELETE, OPTIONS")
        self.send_header("Access-Control-Allow-Headers", "Authorization, Content-Type, Accept, Mcp-Session-Id, MCP-Protocol-Version")
        self.send_header("Access-Control-Max-Age", "600")
        self.send_header("Content-Length", "0")
        self.end_headers()

    def do_GET(self):
        if self._authorized():
            # Standalone SSE subscriptions are optional; POST streams carry notifications.
            self._error(405, "mcp.http.use_post")

    def do_DELETE(self):
        if self._authorized():
            identifier, session = self.server.session(self.headers.get("Mcp-Session-Id"))
            if session is None:
                self._error(404, "mcp.http.session_missing")
            else:
                self.server.remove(identifier)
                self._reply(204)

    def _body(self):
        deadline = time.monotonic() + 30
        self.connection.settimeout(10)
        def read_exact(size):
            data = bytearray()
            while len(data) < size:
                if time.monotonic() >= deadline:
                    raise ValueError("mcp.http.request_timeout")
                chunk = self.rfile.read1(min(65536, size - len(data)))
                if not chunk:
                    raise ValueError("mcp.http.body_invalid")
                data.extend(chunk)
            return bytes(data)
        if self.headers.get("Transfer-Encoding", "").lower() == "chunked":
            data = bytearray()
            for _ in range(65536):
                if time.monotonic() > deadline:
                    raise ValueError("mcp.http.request_timeout")
                size = int(self.rfile.readline(128).split(b";", 1)[0].strip(), 16)
                if size < 0 or size > MAX_BODY - len(data):
                    raise ValueError("mcp.http.body_budget")
                if not size:
                    if self.rfile.readline(8192) != b"\r\n":
                        raise ValueError("mcp.http.trailers_unsupported")
                    return bytes(data)
                chunk = read_exact(size)
                if len(chunk) != size or self.rfile.read(2) != b"\r\n":
                    raise ValueError("mcp.http.body_invalid")
                data.extend(chunk)
            raise ValueError("mcp.http.body_budget")
        size = int(self.headers.get("Content-Length", "0"))
        if not 0 < size <= MAX_BODY:
            raise ValueError("mcp.http.body_budget")
        body = read_exact(size)
        if len(body) != size:
            raise ValueError("mcp.http.body_invalid")
        return body

    def do_POST(self):
        if not self._authorized():
            return
        identifier = self.headers.get("Mcp-Session-Id")
        created = False
        try:
            if "application/json" not in self.headers.get("Content-Type", ""):
                raise ValueError("mcp.http.json_required")
            accept = self.headers.get("Accept", "")
            if "application/json" not in accept or "text/event-stream" not in accept:
                self._error(406, "mcp.http.accept_required")
                return
            version = self.headers.get("MCP-Protocol-Version")
            if version and version not in ("2025-06-18", "2025-03-26"):
                raise ValueError("mcp.http.version_unsupported")
            message = json.loads(self._body())
            if not isinstance(message, dict) or message.get("jsonrpc") != "2.0":
                raise ValueError("mcp.http.body_invalid")
            created = message.get("method") == "initialize" and "id" in message
            identifier, session = self.server.session(identifier, create=created)
            if session is None:
                self._error(404, "mcp.http.session_missing")
                return
            if "id" not in message or "method" not in message:
                session.send(message)
                self._reply(202)
                return
            preceding, reply = session.call(message)
            if preceding:
                stream = b"".join(b"event: message\ndata: " + json.dumps(item).encode() + b"\n\n"
                                  for item in preceding + [reply])
                self._reply(200, stream, identifier, "text/event-stream")
            else:
                self._reply(200, reply, identifier)
        except (ValueError, json.JSONDecodeError, socket.timeout):
            self._error(400, "mcp.http.body_invalid")
        except OverflowError:
            self._error(503, "mcp.http.session_budget")
        except (TimeoutError, queue.Empty, OSError, ConnectionError):
            if identifier:
                self.server.remove(identifier)
            self._error(504, "mcp.http.native_unavailable")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--raf", required=True)
    parser.add_argument("--host", default="127.0.0.1")
    parser.add_argument("--port", type=int, default=8765)
    parser.add_argument("--token-env", default="RAF_MCP_TOKEN")
    parser.add_argument("--origin", action="append", default=[])
    parser.add_argument("--attach")
    parser.add_argument("--launch", action="store_true")
    args = parser.parse_args()
    if not ipaddress.ip_address(args.host).is_loopback or not 0 < args.port <= 65535:
        parser.error("mcp.http.loopback_required")
    token = os.environ.pop(args.token_env, "")
    if not token.isascii() or len(token) < 24 or len(token) > 4096 or any(c.isspace() or ord(c) < 33 for c in token):
        parser.error("mcp.http.token_missing")
    command = [args.raf, "mcp"]
    if args.attach:
        command += ["--attach", args.attach]
        if args.launch:
            command += ["--launch"]
    if ":" in args.host:
        Bridge.address_family = socket.AF_INET6
    server = Bridge((args.host, args.port), command, token, args.origin)
    atexit.register(server.close_sessions)
    try:
        server.serve_forever(poll_interval=0.5)
    except KeyboardInterrupt:
        pass
    finally:
        server.close_sessions()
        server.server_close()


if __name__ == "__main__":
    main()
