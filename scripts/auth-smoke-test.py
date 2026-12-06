#!/usr/bin/env python3
"""Cross-service authentication smoke test (tasks.md AUD-M3).

Boots the authentication service and one peer (organization service, with
`ORGANIZATION_REQUIRE_AUTH` on) against a real Postgres, signs a user in by
magic link, and checks that the peer accepts the token authentication issues
and refuses every bad one: none, garbage, tampered, signed by a key the peer
does not hold, and issued for another audience.

Nothing is stubbed. Needs `psql` and `cargo`; the database comes from
`POSTGRES_HOST` / `_PORT` / `_USER` / `_PASSWORD`. It drops and creates only
the two databases named in DATABASES.

See agents/share/authentication-sessions.md §5.2.
"""

import base64
import json
import os
import re
import socket
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
import uuid
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
AUTH_CRATE = ROOT / "authentication/authentication-service-with-axum"
PEER_CRATE = ROOT / "organization/organization-service-with-axum"
DATABASES = ("ci_auth_smoke_authentication", "ci_auth_smoke_peer")
PEER_PATH = "/api/organizations"
ANSI = re.compile(r"\x1b\[[0-9;]*m")


def magic_link_token(log: str, email: str) -> "str | None":
    """The newest magic-link token a development log carries for `email`."""
    found = None
    for line in ANSI.sub("", log).splitlines():
        if "magic link issued" in line and f"email={email} " in line:
            match = re.search(r"verify\?token=([A-Za-z0-9_-]+)", line)
            if match:
                found = match.group(1)
    return found


def tamper(token: str) -> str:
    """`token` with one character in the middle of its payload changed."""
    parts = token.split(".")
    payload = parts[2]
    at = len(payload) // 2
    parts[2] = payload[:at] + ("A" if payload[at] != "A" else "B") + payload[at + 1 :]
    return ".".join(parts)


def postgres_url(database: str) -> str:
    user = os.environ.get("POSTGRES_USER", "postgres")
    password = os.environ.get("POSTGRES_PASSWORD", "postgres")
    host = os.environ.get("POSTGRES_HOST", "localhost")
    port = os.environ.get("POSTGRES_PORT", "5432")
    return f"postgres://{user}:{password}@{host}:{port}/{database}"


def recreate(database: str) -> None:
    for statement in (f"DROP DATABASE IF EXISTS {database}", f"CREATE DATABASE {database}"):
        subprocess.run(["psql", "-q", postgres_url("postgres"), "-c", statement], check=True)
    subprocess.run(
        ["psql", "-q", postgres_url(database), "-c",
         'CREATE EXTENSION IF NOT EXISTS "uuid-ossp"; CREATE EXTENSION IF NOT EXISTS citext;'
         " CREATE EXTENSION IF NOT EXISTS unaccent;"],
        check=True,
    )


def build(crate: Path, name: str) -> str:
    """Build `crate` and return the path of its `name` binary."""
    output = subprocess.run(
        ["cargo", "build", "--quiet", "--locked", "--bin", name, "--message-format=json"],
        cwd=crate, check=True, stdout=subprocess.PIPE, text=True,
        env=dict(os.environ, SQLX_OFFLINE="true"),
    ).stdout
    for line in output.splitlines():
        message = json.loads(line)
        if message.get("reason") == "compiler-artifact" and message.get("executable"):
            if message["target"]["name"] == name:
                return message["executable"]
    raise RuntimeError(f"cargo built no {name} binary")


def free_port() -> int:
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        return probe.getsockname()[1]


def call(url, method="GET", headers=None, body=None):
    """`(status, headers, text)`; an error status is an answer, not a failure."""
    data = None if body is None else json.dumps(body).encode()
    headers = dict(headers or {})
    if data is not None:
        headers["content-type"] = "application/json"
    request = urllib.request.Request(url, data=data, method=method, headers=headers)
    try:
        with urllib.request.urlopen(request, timeout=30) as response:
            return response.status, response.headers, response.read().decode()
    except urllib.error.HTTPError as error:
        return error.code, error.headers, error.read().decode()


class Service:
    """One running service, logging to a file."""

    def __init__(self, binary: str, crate: Path, log: Path, env: dict):
        self.port = free_port()
        self.url = f"http://127.0.0.1:{self.port}"
        self.log = log
        # Only what is given here, so a developer's own settings cannot
        # change what is being tested.
        base = {key: os.environ[key] for key in ("PATH", "HOME") if key in os.environ}
        self.env = dict(base, APP_ENV="development", RUST_LOG="info", **env)
        self.binary, self.crate, self.process = binary, crate, None

    def migrate(self) -> None:
        subprocess.run([self.binary, "db", "migrate"], cwd=self.crate, env=self.env, check=True,
                       stdout=subprocess.DEVNULL)

    def start(self) -> None:
        with self.log.open("w") as sink:
            self.process = subprocess.Popen(
                [self.binary, "start", "--binding", "127.0.0.1", "--port", str(self.port)],
                cwd=self.crate, env=self.env, stdout=sink, stderr=subprocess.STDOUT)
        for _ in range(240):
            if self.process.poll() is not None:
                break
            try:
                if call(self.url + "/_health/live")[0] == 200:
                    return
            except OSError:
                pass
            time.sleep(0.25)
        raise RuntimeError(f"{self.binary} did not start:\n{self.log.read_text()[-3000:]}")

    def stop(self) -> None:
        if self.process and self.process.poll() is None:
            self.process.terminate()
            self.process.wait(timeout=30)


def sign_in(auth: Service) -> "tuple[str, str]":
    """Sign a new user in; return their session cookie and CSRF token."""
    email = f"smoke-{uuid.uuid4().hex[:12]}@example.test"
    status, _, text = call(auth.url + "/api/auth/signup", "POST",
                           body={"email": email, "name": "Smoke"})
    if status >= 300:
        raise RuntimeError(f"signup answered {status}: {text}")
    token = None
    for _ in range(80):
        token = magic_link_token(auth.log.read_text(), email)
        if token:
            break
        time.sleep(0.25)
    if not token:
        raise RuntimeError("the authentication service logged no magic link")
    status, headers, text = call(f"{auth.url}/api/auth/magic-link/{token}")
    if status != 200:
        raise RuntimeError(f"magic link answered {status}: {text}")
    cookies = dict(line.split(";")[0].split("=", 1) for line in headers.get_all("set-cookie"))
    return cookies["__Host-mxi_session"], cookies["__Host-mxi_csrf"]


def issue(auth: Service, session: str, csrf: str) -> str:
    """Exchange the session for a token at `auth`."""
    status, _, text = call(auth.url + "/api/auth/token", "POST",
                           {"cookie": f"__Host-mxi_session={session}", "x-csrf-token": csrf})
    if status != 200:
        raise RuntimeError(f"token exchange answered {status}: {text}")
    return json.loads(text)["token"]


def main() -> int:
    for database in DATABASES:
        recreate(database)
    auth_binary = build(AUTH_CRATE, "authentication-service-cli")
    peer_binary = build(PEER_CRATE, "organization-service")
    with tempfile.TemporaryDirectory(prefix="auth-smoke-") as scratch:
        scratch = Path(scratch)
        auth_env = {"DB_URL": postgres_url(DATABASES[0])}
        auth = Service(auth_binary, AUTH_CRATE, scratch / "auth.log", auth_env)
        # Same users and sessions, so each can exchange the same session: one
        # signs with a key the peer never saw, one for another audience.
        other_key = base64.urlsafe_b64encode(os.urandom(32)).decode().rstrip("=")
        stranger = Service(auth_binary, AUTH_CRATE, scratch / "stranger.log",
                           dict(auth_env, TOKEN_PRIVATE_KEY_SEED=other_key))
        elsewhere = Service(auth_binary, AUTH_CRATE, scratch / "elsewhere.log",
                            dict(auth_env, TOKEN_AUDIENCE="somewhere-else"))
        peer = Service(peer_binary, PEER_CRATE, scratch / "peer.log", {
            "DB_URL": postgres_url(DATABASES[1]),
            "ORGANIZATION_REQUIRE_AUTH": "true",
            "ORGANIZATION_PASETO_KEYS_URL": auth.url + "/.well-known/paseto-keys",
            "ORGANIZATION_SEARCH_INDEX_PATH": str(scratch / "index"),
        })
        (scratch / "index").mkdir()
        services = (auth, stranger, elsewhere, peer)
        try:
            auth.migrate()
            peer.migrate()
            for service in services:
                service.start()
            session, csrf = sign_in(auth)
            good = issue(auth, session, csrf)

            def ask(token, method="GET", body=None):
                headers = {} if token is None else {"authorization": f"Bearer {token}"}
                return call(peer.url + PEER_PATH, method, headers, body)[0]

            checks = [
                ("no token", ask(None), 401),
                ("not a token", ask("v4.public.nonsense"), 401),
                ("tampered token", ask(tamper(good)), 401),
                ("signed with another key", ask(issue(stranger, session, csrf)), 401),
                ("issued for another audience", ask(issue(elsewhere, session, csrf)), 401),
                ("the issued token", ask(good), 200),
                # Verified, then refused by policy: a new user may only read.
                ("a write with no write attribute", ask(good, "POST", {"name": "Smoke"}), 403),
            ]
        finally:
            for service in services:
                service.stop()
        failed = 0
        for name, got, want in checks:
            failed += got != want
            print(f"  {'ok  ' if got == want else 'FAIL'} {name}: {got} (want {want})")
        if failed:
            print((scratch / "peer.log").read_text()[-3000:])
    print("auth smoke test: " + ("PASS" if not failed else f"FAIL ({failed})"))
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
