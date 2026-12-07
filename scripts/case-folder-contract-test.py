#!/usr/bin/env python3
"""case-folder against live thing and event services (tasks.md AUD-G5).

Boots both upstreams against a real Postgres and runs case-folder's ignored
`upstream_contract` test, which nothing else runs. Needs `psql` and `cargo`;
the database comes from `POSTGRES_HOST` / `_PORT` / `_USER` / `_PASSWORD`. It
drops and creates only the two databases named in UPSTREAMS.
"""

import importlib.util
import os
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CONSUMER = ROOT / "case-folder/case-folder-service-with-rust"
# name: (crate, binary, database, the test's URL variable)
UPSTREAMS = {
    "thing": ("thing/thing-service-with-axum", "thing-service",
              "ci_contract_thing", "THING_SERVICE_URL"),
    "event": ("event/event-service-with-axum", "event-service",
              "ci_contract_event", "EVENT_SERVICE_URL"),
}


def smoke_helpers():
    """The service-booting helpers of the authentication smoke test."""
    path = ROOT / "scripts" / "auth-smoke-test.py"
    spec = importlib.util.spec_from_file_location("auth_smoke_test", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def main() -> int:
    smoke = smoke_helpers()
    with tempfile.TemporaryDirectory(prefix="contract-") as scratch:
        services, urls = [], {}
        try:
            for name, (crate, binary, database, variable) in UPSTREAMS.items():
                smoke.recreate(database)
                index = Path(scratch) / f"{name}-index"
                index.mkdir()
                service = smoke.Service(
                    smoke.build(ROOT / crate, binary),
                    ROOT / crate,
                    Path(scratch) / f"{name}.log",
                    {
                        "DB_URL": smoke.postgres_url(database),
                        f"{name.upper()}_SEARCH_INDEX_PATH": str(index),
                        # event reads the unprefixed name.
                        "SEARCH_INDEX_PATH": str(index),
                    },
                )
                service.migrate()
                service.start()
                services.append(service)
                urls[variable] = service.url
            code = subprocess.run(
                ["cargo", "test", "--locked", "--test", "upstream_contract",
                 "--", "--ignored"],
                cwd=CONSUMER,
                env=dict(os.environ, SQLX_OFFLINE="true", **urls),
            ).returncode
            if code:
                for service in services:
                    print(service.log.read_text()[-3000:])
        finally:
            for service in services:
                service.stop()
    print("case-folder contract test: " + ("PASS" if not code else "FAIL"))
    return code


if __name__ == "__main__":
    sys.exit(main())
