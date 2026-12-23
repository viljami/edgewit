#!/usr/bin/env python3
"""Run the comparison with OpenSearch on the mutants no other test noticed (mutants.yml).

Usage: mutants_confirm.py <mutants.out> <minutes>

`cargo mutants` runs the tests of a crate, and those that compare answers with the ones recorded from OpenSearch need a
running server. So each mutant in missed.txt is put into the source, the server is built and started, and those tests
run against it. The mutants they notice go to compat.txt beside missed.txt; after <minutes> the rest is left untested.
Needs OPENSEARCH_VERSION. Changes the source files it is run in, and puts them back.
"""

from __future__ import annotations

import json
import os
import socket
import subprocess
import sys
import tempfile
import time
from contextlib import contextmanager
from pathlib import Path

COMPAT = ["cargo", "test", "--locked", "--quiet", "--package", "edgewit-e2e", "--test", "compat"]
BUILD = ["cargo", "build", "--locked", "--quiet", "--package", "edgewit"]
SERVER = Path(os.environ.get("CARGO_TARGET_DIR", "target"), "debug", "edgewit")
# The tests take little more than a minute; a mutant that hangs the server is noticed too.
PATIENCE = 600


def mutated(source: str, span: dict, replacement: str) -> str:
    """`source` with `replacement` in place of `span`, whose lines and columns count characters from 1."""
    lines = source.splitlines(keepends=True)

    def offset(place: dict) -> int:
        return sum(map(len, lines[: place["line"] - 1])) + place["column"] - 1

    return source[: offset(span["start"])] + replacement + source[offset(span["end"]) :]


@contextmanager
def broken(mutant: dict):
    """The mutant in its source file, for as long as this lasts."""
    path = Path(mutant["file"])
    source = path.read_text()
    path.write_text(mutated(source, mutant["span"], mutant["replacement"]))
    try:
        yield
    finally:
        path.write_text(source)


def free_port() -> int:
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        return listener.getsockname()[1]


def passes() -> bool:
    """Whether the server, built from the source as it is, answers as OpenSearch does."""
    subprocess.run(BUILD, check=True)
    address = f"127.0.0.1:{free_port()}"
    with tempfile.TemporaryDirectory() as data:
        env = {"EDGEWIT_DATA_DIR": data, "EDGEWIT_BIND": address, "DISABLE_SECURITY_PLUGIN": "true"}
        with subprocess.Popen([SERVER], env=env, stderr=subprocess.DEVNULL) as server:
            try:
                wait_for(address)
                tests = subprocess.run(
                    COMPAT,
                    env={**os.environ, "EDGEWIT_URL": f"http://{address}", "INSTA_UPDATE": "no"},
                    stdout=subprocess.DEVNULL,
                    stderr=subprocess.DEVNULL,
                    timeout=PATIENCE,
                    check=False,
                )
                return tests.returncode == 0
            except (TimeoutError, subprocess.TimeoutExpired):
                return False
            finally:
                server.kill()


def wait_for(address: str) -> None:
    host, port = address.split(":")
    for _ in range(300):
        try:
            socket.create_connection((host, int(port)), timeout=1).close()
            return
        except OSError:
            time.sleep(0.1)
    raise TimeoutError(address)


def main() -> int:
    out, end = Path(sys.argv[1]), time.monotonic() + 60 * float(sys.argv[2])
    missed = out / "missed.txt"
    names = missed.read_text().splitlines() if missed.is_file() else []
    if not names:
        return 0
    mutants = {mutant["name"]: mutant for mutant in json.loads((out / "mutants.json").read_text())}
    subprocess.run([*COMPAT, "--no-run"], check=True)
    if not passes():
        print("The comparison with OpenSearch fails without a mutant.", file=sys.stderr)
        return 1
    for name in names:
        if time.monotonic() > end:
            print("out of time")
            break
        with broken(mutants[name]):
            noticed = not passes()
        print("caught" if noticed else "missed", name, flush=True)
        if noticed:
            with (out / "compat.txt").open("a") as caught:
                caught.write(f"{name}\n")
    # The last build is a mutant's.
    subprocess.run(BUILD, check=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
