#!/usr/bin/env python3
"""A stand-in for Google's authorization and token endpoints, for tests.

Loopback only. It shows a page with made-up accounts instead of a login,
checks what a real server would check in the code exchange (client, secret,
redirect address, PKCE, single use), and returns an unsigned ID token. The
home reads the ID token straight from the token endpoint, so it does not
depend on the signature.

    fake-google.py PORT [--client-id ID] [--client-secret SECRET]

Add `login_hint=<email>` to an authorization request to skip the page, or
start it with `--auto EMAIL`.
"""

import argparse
import base64
import hashlib
import html
import json
import secrets
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlencode, urlsplit

ACCOUNTS = {
    "owner@example.com": {"sub": "100000000000000000001", "email_verified": True},
    "stranger@example.com": {"sub": "100000000000000000002", "email_verified": True},
    "unverified@example.com": {"sub": "100000000000000000003", "email_verified": False},
}
REQUIRED = ["client_id", "redirect_uri", "response_type", "scope", "state", "nonce", "code_challenge", "code_challenge_method"]


def b64url(data):
    return base64.urlsafe_b64encode(data).rstrip(b"=").decode()


class Handler(BaseHTTPRequestHandler):
    codes = {}

    def reply(self, status, body, mime="application/json", headers=()):
        data = body if isinstance(body, bytes) else body.encode()
        self.send_response(status)
        self.send_header("Content-Type", mime)
        self.send_header("Content-Length", str(len(data)))
        self.send_header("Cache-Control", "no-store")
        for k, v in headers:
            self.send_header(k, v)
        self.end_headers()
        self.wfile.write(data)

    def redirect(self, base, params):
        self.reply(302, "", headers=[("Location", f"{base}{'&' if '?' in base else '?'}{urlencode(params)}")])

    def do_GET(self):
        url = urlsplit(self.path)
        q = {k: v[0] for k, v in parse_qs(url.query).items()}
        if url.path == "/healthz":
            return self.reply(200, "{}")
        if url.path != "/o/oauth2/v2/auth":
            return self.reply(404, "{}")
        missing = [k for k in REQUIRED if not q.get(k)]
        if missing:
            return self.reply(400, f"missing: {', '.join(missing)}", "text/plain")
        if q["client_id"] != self.server.opts.client_id:
            return self.reply(400, "unknown client_id", "text/plain")
        if q["response_type"] != "code" or q["code_challenge_method"] != "S256" or "openid" not in q["scope"].split():
            return self.reply(400, "wants response_type=code, S256 and the openid scope", "text/plain")
        choice = q.get("choose") or q.get("login_hint") or self.server.opts.auto
        if choice == "cancel":
            return self.redirect(q["redirect_uri"], {"error": "access_denied", "state": q["state"]})
        if choice in ACCOUNTS:
            code = secrets.token_urlsafe(24)
            self.codes[code] = {**q, "email": choice, "issued": time.time()}
            return self.redirect(q["redirect_uri"], {"code": code, "state": q["state"], "scope": q["scope"]})
        links = "".join(
            f'<p><a href="?{html.escape(urlencode({**q, "choose": who}))}">{html.escape(who)}</a></p>' for who in [*ACCOUNTS, "cancel"]
        )
        self.reply(
            200,
            '<!doctype html><meta name="viewport" content="width=device-width">'
            "<title>Fake Google</title><style>body{font:20px system-ui;margin:2em}a{display:block;padding:.6em 0}</style>"
            f"<h1>Fake Google</h1><p>For tests. Choose an account:</p>{links}",
            "text/html; charset=utf-8",
        )

    def do_POST(self):
        if urlsplit(self.path).path != "/token":
            return self.reply(404, "{}")
        length = min(int(self.headers.get("Content-Length") or 0), 65536)
        q = {k: v[0] for k, v in parse_qs(self.rfile.read(length).decode()).items()}
        grant = self.codes.pop(q.get("code", ""), None)
        bad = lambda why: self.reply(400, json.dumps({"error": "invalid_grant", "error_description": why}))
        if q.get("client_id") != self.server.opts.client_id or q.get("client_secret") != self.server.opts.client_secret:
            return self.reply(401, json.dumps({"error": "invalid_client"}))
        if not grant or q.get("grant_type") != "authorization_code" or time.time() - grant["issued"] > 600:
            return bad("unknown or used code")
        if q.get("redirect_uri") != grant["redirect_uri"]:
            return bad("redirect_uri differs")
        if b64url(hashlib.sha256(q.get("code_verifier", "").encode()).digest()) != grant["code_challenge"]:
            return bad("PKCE verification failed")
        now = int(time.time())
        claims = {
            "iss": "https://accounts.google.com",
            "aud": grant["client_id"],
            "azp": grant["client_id"],
            "iat": now,
            "exp": now + 3600,
            "nonce": grant["nonce"],
            "email": grant["email"],
            **ACCOUNTS[grant["email"]],
        }
        part = lambda v: b64url(json.dumps(v).encode())
        token = f"{part({'alg': 'RS256', 'typ': 'JWT', 'kid': 'fake'})}.{part(claims)}.{b64url(b'not a signature')}"
        self.reply(200, json.dumps({"access_token": "fake", "expires_in": 3599, "scope": grant["scope"], "token_type": "Bearer", "id_token": token}))

    def log_message(self, fmt, *args):
        # The path holds codes and states; the method and status are enough.
        print(f"fake-google: {self.command} {urlsplit(self.path).path} {args[1] if len(args) > 1 else ''}", flush=True)


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("port", type=int)
    p.add_argument("--client-id", default="fake-client.apps.googleusercontent.com")
    p.add_argument("--client-secret", default="fake-secret")
    p.add_argument("--auto", default=None, metavar="EMAIL", help="answer as this account without showing the page")
    opts = p.parse_args()
    server = ThreadingHTTPServer(("127.0.0.1", opts.port), Handler)
    server.opts = opts
    print(f"fake Google on http://127.0.0.1:{server.server_port}", flush=True)
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass


if __name__ == "__main__":
    main()
