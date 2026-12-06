#!/usr/bin/env python3
"""Does a deployed TLS endpoint negotiate the post-quantum hybrid?

    scripts/check-ingress-pqc.py HOST:PORT [--starttls postgres]

Offers `X25519MLKEM768` alone, with `openssl` 3.5 or later
(spec/post-quantum-cryptography). The certificate is not checked: this asks
which key exchange the endpoint accepts, nothing else.

Exit codes: 0 the hybrid was negotiated, 1 it was refused, 2 it could not be
checked (no suitable `openssl`, or no TLS endpoint answered).
"""

from __future__ import annotations

import argparse
import re
import subprocess
import sys

GROUP = "X25519MLKEM768"


def classify(output: str) -> int:
    """The exit code for what `openssl s_client` printed."""
    if re.search(rf"^Negotiated TLS1\.3 group: {GROUP}\s*$", output, re.M):
        return 0
    # A TLS server answered and would not use the group.
    if re.search(r"alert handshake failure|alert illegal parameter", output):
        return 1
    return 2


def probe(target: str, starttls: str | None, openssl: str = "openssl") -> tuple[int, str]:
    """Connect to `target` offering only the hybrid."""
    command = [openssl, "s_client", "-connect", target, "-tls1_3", "-groups", GROUP]
    if starttls:
        command += ["-starttls", starttls]
    try:
        done = subprocess.run(
            command,
            stdin=subprocess.DEVNULL,
            capture_output=True,
            text=True,
            errors="replace",
            timeout=30,
            check=False,
        )
    except (OSError, subprocess.TimeoutExpired) as error:
        return 2, str(error)
    output = done.stdout + done.stderr
    return classify(output), output


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("target", metavar="HOST:PORT")
    parser.add_argument("--starttls", choices=["postgres", "smtp"])
    parser.add_argument("--openssl", default="openssl", help="openssl 3.5 or later")
    arguments = parser.parse_args(argv)
    code, output = probe(arguments.target, arguments.starttls, arguments.openssl)
    verdict = {
        0: f"ok: {arguments.target} negotiated {GROUP}",
        1: f"FAIL: {arguments.target} refused {GROUP}",
        2: f"not checked: {arguments.target} gave no TLS 1.3 answer about {GROUP}",
    }[code]
    print(verdict)
    if code == 2:
        print("\n".join(output.strip().splitlines()[-4:]), file=sys.stderr)
    return code


if __name__ == "__main__":
    sys.exit(main())
