#!/usr/bin/env python3
"""Replace the placeholder `vNEXT` with the version a release ships, in the docs, the site and the READMEs.

PRs never know the version their change ships in: release-plz picks it when it opens the release PR. So docs and
the site write `vNEXT`, and the `release-pr` workflow runs this on the release PR's branch (docs/workflow.md,
"Versions"). A placeholder in backticks, as here, is a mention of it and stays. Code is never touched.

Usage: replace_vnext.py VERSION
Prints every file it changed. Changes the working tree only: the workflow commits and pushes.
"""

from __future__ import annotations

import re
import sys
from pathlib import Path

PLACEHOLDER = re.compile(r"(?<!`)vNEXT(?!`)")
VERSION = re.compile(r"^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$")
# Where the placeholder is replaced, and in which kinds of file: docs, the site and every README, never code.
PLACEHOLDER_PATHS = {
    "README.md": {".md"},
    "docs": {".md"},
    "crates": {".md"},
    "site/src": {".md", ".mdx", ".astro", ".html", ".json", ".yaml", ".yml"},
}


def replace_placeholder(root: Path, version: str) -> list[Path]:
    changed = []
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
                changed.append(file.relative_to(root))
    return changed


def main(argv: list[str]) -> int:
    if len(argv) != 2 or not VERSION.match(argv[1]):
        print(__doc__, file=sys.stderr)
        return 2
    for file in replace_placeholder(Path.cwd(), argv[1]):
        print(file)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
