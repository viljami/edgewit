#!/usr/bin/env python3
"""Print the image tags a CI run publishes, one per line (ci.yml, `publish`).

A branch publishes its own name and `sha-…`. A release tag vX.Y.Z publishes `X.Y.Z` and `sha-…`, plus `X.Y` and
`latest` only while no newer release exists: a release's run can finish, or be run again, after the next release,
and must not move them back. A pre-release never takes `X.Y` or `latest`.

Usage: git ls-remote --tags origin | image_tags.py REF SHA        (REF: refs/heads/… or refs/tags/…)
"""

from __future__ import annotations

import re
import sys

RELEASE = re.compile(r"refs/tags/v(\d+)\.(\d+)\.(\d+)(?:\^\{\})?$", re.MULTILINE)


def image_tags(ref: str, sha: str, remote_tags: str) -> list[str]:
    tags = [f"sha-{sha[:7]}"]
    if ref.startswith("refs/heads/"):
        return [re.sub(r"[^\w.-]", "-", ref.removeprefix("refs/heads/")), *tags]
    if not re.match(r"refs/tags/v\d+\.\d+\.\d+", ref):
        raise ValueError(f"neither a branch nor a release tag: {ref}")
    tags.append(re.sub(r"[^\w.-]", "-", ref.removeprefix("refs/tags/v")))
    this = RELEASE.match(ref)
    if this:
        version = tuple(map(int, this.groups()))
        released = [tuple(map(int, found)) for found in RELEASE.findall(remote_tags)]
        if all(other <= version for other in released if other[:2] == version[:2]):
            tags.append(f"{version[0]}.{version[1]}")
        if all(other <= version for other in released):
            tags.append("latest")
    return tags


if __name__ == "__main__":
    print("\n".join(image_tags(sys.argv[1], sys.argv[2], sys.stdin.read())))
