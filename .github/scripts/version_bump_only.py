#!/usr/bin/env python3
"""Say whether the root Cargo.toml and Cargo.lock differ between two commits only by the workspace version.

The `release` job bumps the workspace version on main after merges (docs/workflow.md, "Versions"), so a push
to main can include a release commit. CI's `changes` job uses this to tell a bare version bump from a real Rust
change, so the Rust jobs can be skipped.

Usage: version_bump_only.py BASE HEAD
Prints `true` when the two files differ at most in the workspace version (root `[workspace.package] version`,
and the `version` of every workspace package in Cargo.lock, the ones without a `source`). Prints `false` for any
other difference, and whenever it cannot tell (a commit or file missing): when unsure, CI runs everything.
"""

from __future__ import annotations

import subprocess
import sys
import tomllib


def read(commit: str, path: str) -> dict | None:
    shown = subprocess.run(["git", "show", f"{commit}:{path}"], capture_output=True, text=True, check=False)
    if shown.returncode != 0:
        return None
    try:
        return tomllib.loads(shown.stdout)
    except tomllib.TOMLDecodeError:
        return None


def without_manifest_version(manifest: dict) -> dict:
    manifest.get("workspace", {}).get("package", {}).pop("version", None)
    return manifest


def without_lock_versions(lock: dict) -> dict:
    for package in lock.get("package", []):
        if "source" not in package:
            package.pop("version", None)
    return lock


def version_bump_only(base: str, head: str) -> bool:
    for path, strip in (("Cargo.toml", without_manifest_version), ("Cargo.lock", without_lock_versions)):
        before, after = read(base, path), read(head, path)
        if before is None or after is None or strip(before) != strip(after):
            return False
    return True


def main(argv: list[str]) -> int:
    if len(argv) != 3:
        print(__doc__, file=sys.stderr)
        return 2
    print("true" if version_bump_only(argv[1], argv[2]) else "false")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
