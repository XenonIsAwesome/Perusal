"""A stand-in for a forge's REST API: everything goes to the real host, except the requests a rule answers. It lets a
workflow meet a failure the real host would not produce on demand (a weak token, a publish that fails)."""

import http.server
import json
import os
import re
import ssl
import threading
import urllib.error
import urllib.request


class MockHost:
    """`with MockHost(forge.api) as mock:` then `env={"PERUSAL_API_BASE": mock.url}`. A rule is
    `(method, path pattern, status, headers, body)`; `status` None keeps the host's answer and only adds `headers`.
    A callable `status` is run first (to do something on the host) and returns the status to answer with."""

    def __init__(self, upstream, rules=()):
        self.upstream, self.rules = upstream.rstrip("/"), list(rules)
        self.seen = []

    def __enter__(self):
        mock = self
        context = ssl.create_default_context(cafile=os.environ.get("PERUSAL_CA_FILE"))

        class Handler(http.server.BaseHTTPRequestHandler):
            def log_message(self, *args):
                pass

            def answer(self):
                length = int(self.headers.get("Content-Length") or 0)
                data = self.rfile.read(length) if length else None
                mock.seen.append(f"{self.command} {self.path}")
                rule = next((r for r in mock.rules
                             if r[0] == self.command and re.search(r[1], self.path.split("?")[0])), None)
                if rule and rule[2] is not None:
                    status = rule[2](self.path) if callable(rule[2]) else rule[2]
                    sent = b"" if status == 204 else json.dumps(rule[4]).encode()
                    return self.reply(status, dict(rule[3]), sent)
                sent = {k: v for k, v in self.headers.items()
                        if k.lower() not in ("host", "content-length", "accept-encoding", "connection")}
                request = urllib.request.Request(mock.upstream + self.path, data=data, headers=sent,
                                                 method=self.command)
                try:
                    with urllib.request.urlopen(request, timeout=60, context=context) as got:
                        status, headers, body = got.status, dict(got.headers), got.read()
                except urllib.error.HTTPError as error:
                    status, headers, body = error.code, dict(error.headers), error.read()
                if rule:
                    headers = {k: v for k, v in headers.items() if k.lower() not in {h.lower() for h in rule[3]}}
                    headers.update(rule[3])
                self.reply(status, headers, body)

            def reply(self, status, headers, body):
                self.send_response(status)
                for name, value in headers.items():
                    if name.lower() not in ("content-length", "transfer-encoding", "connection", "content-encoding",
                                            "date", "server"):
                        self.send_header(name, value)
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

            do_GET = do_POST = do_PUT = do_PATCH = do_DELETE = answer

        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.url = f"http://127.0.0.1:{self.server.server_address[1]}"
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        return self

    def __exit__(self, *exc):
        self.server.shutdown()
        self.server.server_close()
