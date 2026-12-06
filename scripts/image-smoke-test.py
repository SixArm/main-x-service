#!/usr/bin/env python3
"""Boot a service's image and call a database route (tasks.md AUD-G6).

`image-smoke-test.py <crate>` builds the crate's Dockerfile, starts a
throwaway Postgres on its own network, runs the image's own migrations, boots
it with its default command in production mode, and requires
`/_health/ready` and one route that reads or writes a table to succeed.

Needs podman or docker (`CONTAINER_ENGINE` picks one). It creates only
containers, a network and an image it names itself, and removes them.
"""

import json
import os
import re
import secrets
import shutil
import subprocess
import sys
import time
import urllib.error
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
POSTGRES = "docker.io/library/postgres:18-alpine"
EXTENSIONS = ("uuid-ossp", "citext", "unaccent", "pg_trgm", "pgcrypto")

# crate: (method, path, JSON body) of one route that needs the schema, or
# None for a service with no database of its own.
ROUTES = {
    "authentication/authentication-service-with-axum": (
        "POST", "/api/auth/signup", {"email": "smoke@example.test", "name": "Smoke"}),
    "care-pathway/care-pathway-service-with-axum": ("GET", "/api/care-pathways", None),
    "case-folder/case-folder-service-with-rust": None,
    "case/case-service-with-axum": ("GET", "/api/cases", None),
    "course/course-service-with-axum": ("GET", "/api/audit/recent", None),
    "event/event-service-with-axum": ("GET", "/api/events", None),
    "link/link-graph-service-with-axum": ("GET", "/api/edges", None),
    "organization/organization-service-with-axum": ("GET", "/api/organizations", None),
    "patient-flow/patient-flow-service-with-rust": ("GET", "/api/wards", None),
    "person/person-service-with-axum": ("GET", "/api/audit/recent", None),
    "place/place-service-with-axum": ("GET", "/api/places", None),
    "thing/thing-service-with-axum": ("GET", "/api/things", None),
    "worker/worker-service-with-axum": ("GET", "/api/audit/recent", None),
}


def dockerfile_boot(crate: str) -> "tuple[str, int]":
    """The binary the image runs and the port it exposes."""
    text = (ROOT / crate / "Dockerfile").read_text(encoding="utf-8")
    command = json.loads(re.findall(r"^CMD (\[.*\])\s*$", text, re.M)[-1])
    port = re.findall(r"^EXPOSE (\d+)", text, re.M)[-1]
    return command[0], int(port)


def engine() -> str:
    wanted = os.environ.get("CONTAINER_ENGINE")
    for name in (wanted,) if wanted else ("podman", "docker"):
        if shutil.which(name):
            return name
    raise RuntimeError("neither podman nor docker is installed")


def run(*command: str, check: bool = True) -> subprocess.CompletedProcess:
    done = subprocess.run(command, cwd=ROOT, capture_output=True, text=True)
    if check and done.returncode:
        raise RuntimeError(
            f"{' '.join(command[:3])} failed:\n{(done.stdout + done.stderr)[-4000:]}")
    return done


def call(url: str, method: str = "GET", body=None) -> "tuple[int, str]":
    data = None if body is None else json.dumps(body).encode()
    headers = {} if data is None else {"content-type": "application/json"}
    request = urllib.request.Request(url, data=data, method=method, headers=headers)
    try:
        with urllib.request.urlopen(request, timeout=30) as response:
            return response.status, response.read().decode()
    except urllib.error.HTTPError as error:
        return error.code, error.read().decode()


def wait(what: str, ready, attempts: int = 120) -> None:
    for _ in range(attempts):
        try:
            if ready():
                return
        except (OSError, RuntimeError):
            pass
        time.sleep(0.5)
    raise RuntimeError(f"{what} did not become ready")


def settings(database_url: str) -> "list[str]":
    """Only what a production deployment must supply."""
    values = {
        "DB_URL": database_url,
        # The throwaway database is on a private network with no TLS.
        "DB_ALLOW_INSECURE": "true",
        "CURSOR_KEY": secrets.token_hex(32),
        "TOKEN_PRIVATE_KEY_SEED": secrets.token_urlsafe(32),
        "FRONTEND_URL": "https://smoke.example.test",
        # case-folder. Its upstreams are not called by the checks made here.
        "AUTH_SECRET": secrets.token_urlsafe(48),
        "AUTH_ALLOWLIST": json.dumps(
            [{"email": "smoke@example.test", "name": "Smoke"}]),
        **{
            f"MAIN_{name}_SERVICE_BASE_URL": "https://upstream.example.test"
            for name in ("EVENT", "PATIENT", "PLACE", "THING", "WORKER")
        },
    }
    return [part for key, value in values.items() for part in ("-e", f"{key}={value}")]


def smoke(crate: str) -> None:
    route = ROUTES[crate]
    binary, port = dockerfile_boot(crate)
    tool = engine()
    name = f"smoke-{crate.split('/')[0]}-{os.getpid()}"
    image, database, service = f"{name}-image", f"{name}-db", f"{name}-app"
    url = f"postgres://postgres:postgres@{database}:5432/smoke"
    try:
        print(f"  building {crate}", flush=True)
        run(tool, "build", "-f", f"{crate}/Dockerfile", "-t", image, ".")
        run(tool, "network", "create", name)
        env = settings(url)
        if route is not None:
            run(tool, "run", "-d", "--name", database, "--network", name,
                "-e", "POSTGRES_PASSWORD=postgres", "-e", "POSTGRES_DB=smoke", POSTGRES)
            # Over TCP: the image's first-run server listens on a socket only.
            wait("postgres", lambda: run(
                tool, "exec", database, "pg_isready", "-h", "127.0.0.1", "-U",
                "postgres", check=False).returncode == 0)
            statements = "".join(
                f'CREATE EXTENSION IF NOT EXISTS "{e}";' for e in EXTENSIONS)
            run(tool, "exec", database, "psql", "-q", "-U", "postgres", "-d", "smoke",
                "-c", statements)
            run(tool, "run", "--rm", "--network", name, *env, image, binary,
                "db", "migrate")
        run(tool, "run", "-d", "--name", service, "--network", name,
            "-p", f"127.0.0.1::{port}", *env, image)
        mapped = run(tool, "port", service, str(port), check=False).stdout.split()
        if not mapped:
            raise RuntimeError("the container exited as soon as it started")
        published = mapped[0]
        base = f"http://127.0.0.1:{published.rsplit(':', 1)[1]}"
        wait("the service", lambda: call(base + "/_health/live")[0] == 200)
        checks = [("/_health/ready", *call(base + "/_health/ready"))]
        if route is not None:
            method, path, body = route
            checks.append((f"{method} {path}", *call(base + path, method, body)))
        for what, status, text in checks:
            print(f"  {what}: {status}")
            if status != 200:
                raise RuntimeError(f"{what} answered {status}: {text[:500]}")
    except RuntimeError:
        logs = run(tool, "logs", service, check=False)
        print((logs.stdout + logs.stderr)[-3000:])
        raise
    finally:
        run(tool, "rm", "-f", "-v", service, database, check=False)
        run(tool, "network", "rm", name, check=False)
        run(tool, "rmi", "-f", image, check=False)


def main(argv: "list[str]") -> int:
    if len(argv) != 1 or argv[0] not in ROUTES:
        print("usage: image-smoke-test.py <service crate>", file=sys.stderr)
        return 2
    try:
        smoke(argv[0])
    except RuntimeError as error:
        print(f"image smoke test: FAIL {argv[0]}: {error}", file=sys.stderr)
        return 1
    print(f"image smoke test: PASS {argv[0]}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
