#!/usr/bin/env python3
"""Keep the cryptographic inventory honest (spec/post-quantum-cryptography).

Three checks, none of which needs a build:

1. Every direct dependency that looks cryptographic, in any `Cargo.toml` or
   `package.json`, is named in `ci/crypto-inventory.json` (rule 11: an
   inventory that cannot go stale).
2. No manifest or source of ours selects `ring`, for TLS or as a direct
   dependency: `aws-lc-rs` is the family's one provider, and `ring` has no
   post-quantum key exchange while its handshakes still succeed. Dependencies
   that pull `ring` in themselves are not seen here (tasks.md PQC-1, PQC-6).
3. Every `axa` service binary installs `aws-lc-rs` itself. `axa` 0.21 and
   later install `ring` when nothing else has, so a missing line would
   downgrade every connection without any error.

A name the pattern cannot recognise as cryptographic is not caught.

Exit codes: 0 passed, 1 violations, 2 the inventory cannot be read.
"""

from __future__ import annotations

import json
import re
import subprocess
import sys
import tomllib
from pathlib import Path
from typing import Any, Iterator

INVENTORY = "ci/crypto-inventory.json"
INSTALL = "aws_lc_rs::default_provider().install_default()"

CRYPTO_NAME = re.compile(
    r"(rustls|[-_]tls\b|^tls|openssl|boring|^ring$|aws-lc|crypt|cipher"
    r"|^aes|chacha|salsa|^sha[-_0-9]|^sha$|^md-?5|blake|hmac|hkdf|pbkdf|argon2|scrypt"
    r"|25519|^rsa$|ecdsa|ecdh|^p(256|384|521)$|secp|paseto|jsonwebtoken|^jose$|jwt"
    r"|openid|oauth|webauthn|lettre|signature|dalek|ml[-_]?kem|ml[-_]?dsa|slh[-_]?dsa"
    r"|kyber|dilithium|sphincs|^oqs|pqc|post[-_]?quantum|hpke|^noble|node-forge"
    r"|integrity-mac|authentication-verifier|webpki"
    # Crates that open TLS connections for us.
    r"|^reqwest$|^sqlx$|^fluvio$|^axa$|^tonic$|^aws-sdk-|^aws-config$|^aws-smithy-http-client$"
    r"|^opentelemetry-otlp$|^object_store$|^redis$|^rdkafka$|^async-nats$)",
    re.IGNORECASE,
)

# Lines that select `ring`. Comments are skipped.
RING_PATTERNS = {
    ".toml": re.compile(
        r'"rustls-ring"|"rustls-tls-ring|"tls-ring"|"tls-rustls-ring|"rustls-tls"|^ring\s*='
        r'|features\s*=\s*\[[^\]]*"ring"'
    ),
    ".rs": re.compile(r"crypto::ring::default_provider|CryptoMode::Ring\b|^\s*use ring::"),
}


def tracked_files(root: Path) -> list[Path]:
    """Tracked and untracked-but-not-ignored files."""
    out = subprocess.run(
        ["git", "ls-files", "-z", "--cached", "--others", "--exclude-standard"],
        cwd=root,
        check=True,
        capture_output=True,
        text=True,
    ).stdout
    return [root / name for name in out.split("\0") if name and (root / name).is_file()]


def cargo_dependencies(manifest: dict[str, Any]) -> Iterator[str]:
    """Direct dependency names, by package name where renamed."""
    tables = [manifest, *manifest.get("target", {}).values()]
    for table in tables:
        for section in ("dependencies", "dev-dependencies", "build-dependencies"):
            for key, value in table.get(section, {}).items():
                yield value.get("package", key) if isinstance(value, dict) else key


def npm_dependencies(manifest: dict[str, Any]) -> Iterator[str]:
    """Direct dependency names of a `package.json`."""
    for section in ("dependencies", "devDependencies", "optionalDependencies"):
        yield from manifest.get(section, {})


def silent_ring(root: Path, manifest: Path, files: set[Path]) -> Iterator[str]:
    """Binaries of an `axa` crate that leave the TLS provider to `axa`."""
    for main_rs in ("src/bin/main.rs", "src/main.rs"):
        path = manifest.parent / main_rs
        if path not in files:
            continue
        code = (
            line
            for line in path.read_text().splitlines()
            if not line.lstrip().startswith("//")
        )
        if not any(INSTALL in line for line in code):
            rel = path.relative_to(root).as_posix()
            yield f"{rel}: does not install aws-lc-rs, so axa would install ring"


def check(root: Path, files: list[Path], inventory: dict[str, Any]) -> list[str]:
    """Every violation, as a printable line."""
    problems: list[str] = []
    known = {kind: set(inventory.get(kind, {})) for kind in ("cargo", "npm")}
    for path in files:
        rel = path.relative_to(root).as_posix()
        if path.name == "Cargo.toml":
            kind = "cargo"
            names = list(cargo_dependencies(tomllib.loads(path.read_text())))
            if "axa" in names:
                problems.extend(silent_ring(root, path, set(files)))
        elif path.name == "package.json":
            kind, names = "npm", npm_dependencies(json.loads(path.read_text()))
        else:
            kind, names = "", iter(())
        for name in sorted(set(names)):
            if CRYPTO_NAME.search(name) and name not in known[kind]:
                problems.append(f"{rel}: {kind} dependency '{name}' is not in {INVENTORY}")
        pattern = RING_PATTERNS.get(path.suffix)
        if pattern is None:
            continue
        for number, line in enumerate(path.read_text().splitlines(), start=1):
            if line.lstrip().startswith(("#", "//")):
                continue
            if pattern.search(line):
                problems.append(f"{rel}:{number}: selects ring (use aws-lc-rs)")
    return problems


def main() -> int:
    root = Path(__file__).resolve().parent.parent
    try:
        inventory = json.loads((root / INVENTORY).read_text())
        files = tracked_files(root)
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        print(f"cannot check the crypto inventory: {error}", file=sys.stderr)
        return 2
    problems = check(root, files, inventory)
    for problem in problems:
        print(f"  {problem}", file=sys.stderr)
    if problems:
        print("  see spec/post-quantum-cryptography/main-x-service.md", file=sys.stderr)
        return 1
    print("  ok: every cryptographic dependency is inventoried; nothing of ours selects ring")
    return 0


if __name__ == "__main__":
    sys.exit(main())
