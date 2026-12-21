#!/usr/bin/env python3
"""Bump the workspace version once on `main`, after PRs merged, so that PRs never touch it.

PRs used to bump the version themselves, and every open PR then conflicted with every other one on the
same line of Cargo.toml and Cargo.lock. Now CI's `release` job runs this on `main` after every push:

1. It finds the commits since the last release commit (the one with a `Release-Version:` trailer), or
   since FALLBACK_BASE when there is none yet.
2. It picks the semver class: the highest of every `Semver: major|minor|patch` commit trailer in those
   commits and every `semver:major|minor|patch` label on the PRs they came from. Nothing found: patch.
3. It writes the new version into the root Cargo.toml and every workspace package of Cargo.lock, and
   replaces the placeholder `vNEXT` in the docs, the site and the READMEs with it. A placeholder in
   backticks, as here, is a mention of it and stays.

Usage: release_version.py FALLBACK_BASE
Prints the new version, or nothing when there is no commit to release. Changes the working tree only:
the workflow commits and pushes. GITHUB_REPOSITORY and GH_TOKEN, when set, let it read PR labels.
"""

from __future__ import annotations

import json
import os
import re
import subprocess
import sys
import urllib.request
from pathlib import Path

CLASSES = ("patch", "minor", "major")
RELEASE_TRAILER = "Release-Version"
PLACEHOLDER = re.compile(r"(?<!`)vNEXT(?!`)")
# Where the placeholder is replaced, and in which kinds of file: docs, the site and every README, never code.
PLACEHOLDER_PATHS = {
    "README.md": {".md"},
    "docs": {".md"},
    "crates": {".md"},
    "site/src": {".md", ".mdx", ".astro", ".html", ".json", ".yaml", ".yml"},
}
TRAILER = re.compile(r"^Semver:\s*(major|minor|patch)\s*$", re.IGNORECASE | re.MULTILINE)
VERSION_LINE = re.compile(r'^(version = ")([^"]+)(")', re.MULTILINE)


def bump(version: str, cls: str) -> str:
    """Raise `version` by semver class `cls`. A pre-release (`X.Y.Z-alpha.N`) raises only `N`, whatever the class:
    leaving the pre-release is the human's decision (docs/workflow.md, "Versions")."""
    release, _, pre = version.partition("-")
    if pre:
        label, _, number = pre.rpartition(".")
        return f"{release}-{label}.{int(number) + 1}"
    major, minor, patch = (int(part) for part in release.split("."))
    if cls == "major":
        return f"{major + 1}.0.0"
    if cls == "minor":
        return f"{major}.{minor + 1}.0"
    return f"{major}.{minor}.{patch + 1}"


def highest(classes: list[str]) -> str:
    """The highest semver class of `classes`; patch when there is none."""
    return max(classes, key=CLASSES.index, default="patch")


def classes_in_message(message: str) -> list[str]:
    return [match.lower() for match in TRAILER.findall(message)]


def classes_in_labels(labels: list[str]) -> list[str]:
    return [label.split(":", 1)[1] for label in labels if label in {f"semver:{cls}" for cls in CLASSES}]


def set_manifest_version(text: str, version: str) -> str:
    """Set `[workspace.package] version` in the root Cargo.toml."""
    head, sep, rest = text.partition("[workspace.package]")
    if not sep:
        raise ValueError("Cargo.toml has no [workspace.package]")
    return head + sep + VERSION_LINE.sub(rf"\g<1>{version}\g<3>", rest, count=1)


def set_lock_version(text: str, old: str, new: str) -> str:
    """Set the version of every workspace package (one without a `source`) in Cargo.lock from `old` to `new`."""
    blocks = text.split("[[package]]")
    for i, block in enumerate(blocks[1:], start=1):
        if "\nsource = " not in block:
            blocks[i] = block.replace(f'\nversion = "{old}"\n', f'\nversion = "{new}"\n', 1)
    return "[[package]]".join(blocks)


def git(*args: str) -> str:
    return subprocess.run(["git", *args], capture_output=True, text=True, check=True).stdout


def release_base(fallback: str) -> str:
    last = git("log", "-1", "--format=%H", f"--grep=^{RELEASE_TRAILER}: ", "HEAD").strip()
    return last or fallback


def pr_labels(sha: str) -> list[str]:
    repo, token = os.environ.get("GITHUB_REPOSITORY"), os.environ.get("GH_TOKEN")
    if not repo or not token:
        return []
    request = urllib.request.Request(f"https://api.github.com/repos/{repo}/commits/{sha}/pulls", headers={
        "Authorization": f"Bearer {token}", "Accept": "application/vnd.github+json"})
    try:
        with urllib.request.urlopen(request, timeout=30) as response:
            pulls = json.load(response)
    except OSError as err:
        print(f"::warning::no PR labels for {sha}: {err}", file=sys.stderr)
        return []
    return [label["name"] for pull in pulls for label in pull.get("labels", [])]


def replace_placeholder(root: Path, version: str) -> None:
    for top, suffixes in PLACEHOLDER_PATHS.items():
        path = root / top
        files = [path] if path.is_file() else sorted(path.rglob("*"))
        for file in files:
            if not file.is_file() or file.suffix not in suffixes:
                continue
            text = file.read_text(encoding="utf-8")
            replaced = PLACEHOLDER.sub(version, text)
            if replaced != text:
                file.write_text(replaced, encoding="utf-8")


def main(argv: list[str]) -> int:
    if len(argv) != 2:
        print(__doc__, file=sys.stderr)
        return 2
    base = release_base(argv[1])
    shas = git("rev-list", f"{base}..HEAD").split()
    if not shas:
        return 0
    classes = [cls for sha in shas for cls in classes_in_message(git("log", "-1", "--format=%B", sha))]
    # One API call per commit: the newest 50 are plenty, a push to main is one PR or a few.
    classes += [cls for sha in shas[:50] for cls in classes_in_labels(pr_labels(sha))]
    root = Path(git("rev-parse", "--show-toplevel").strip())
    manifest = (root / "Cargo.toml").read_text(encoding="utf-8")
    old = VERSION_LINE.search(manifest.partition("[workspace.package]")[2]).group(2)
    new = bump(old, highest(classes))
    (root / "Cargo.toml").write_text(set_manifest_version(manifest, new), encoding="utf-8")
    lock = root / "Cargo.lock"
    lock.write_text(set_lock_version(lock.read_text(encoding="utf-8"), old, new), encoding="utf-8")
    replace_placeholder(root, new)
    print(new)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
