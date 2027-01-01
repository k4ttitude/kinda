#!/usr/bin/env python3
"""A KOReader sync server for tests: in memory, on this computer only.

    python3 tools/kosync_mock.py [port]

Then sign in from the emulator with http://127.0.0.1:17200. It behaves as the
reference server does (https://github.com/pid1/kosync-conformance, SPEC.md).
`POST /test/progress` with a user's position plays another device.
"""

import json
import sys
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

USERS, PLACES = {}, {}


class Server(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def answer(self, status, body):
        # The reference server escapes every slash.
        data = json.dumps(body).replace("/", "\\/").encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def body(self):
        return json.loads(self.rfile.read(int(self.headers.get("Content-Length", 0))) or "{}")

    def user(self):
        """The user name, if the key is right. Else it has answered."""
        if self.headers.get("accept") != "application/vnd.koreader.v1+json":
            return self.answer(412, {"code": 101, "message": "Invalid Accept header format."})
        user = self.headers.get("x-auth-user", "")
        if not user or USERS.get(user) != self.headers.get("x-auth-key"):
            return self.answer(401, {"code": 2001, "message": "Unauthorized"})
        return user

    def do_GET(self):
        if not (user := self.user()):
            return
        if self.path == "/users/auth":
            self.answer(200, {"authorized": "OK"})
        else:
            self.answer(200, PLACES.get((user, self.path.rsplit("/", 1)[-1]), {}))

    def do_POST(self):
        new = self.body()
        if self.path == "/test/progress":
            PLACES[new.pop("user"), new["document"]] = {**new, "timestamp": int(time.time())}
            self.answer(200, {})
        elif new["username"] in USERS:
            self.answer(402, {"code": 2002, "message": "Username is already registered."})
        else:
            USERS[new["username"]] = new["password"]
            self.answer(201, {"username": new["username"]})

    def do_PUT(self):
        new = self.body()
        if user := self.user():
            PLACES[user, new["document"]] = {**new, "timestamp": int(time.time())}
            self.answer(200, {"document": new["document"], "timestamp": int(time.time())})

    def log_message(self, form, *args):
        # The request line only: no header, so no key.
        print(form % args, flush=True)


if __name__ == "__main__":
    port = int(sys.argv[1]) if len(sys.argv) > 1 else 17200
    print(f"http://127.0.0.1:{port}", flush=True)
    ThreadingHTTPServer(("127.0.0.1", port), Server).serve_forever()
