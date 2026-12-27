#!/usr/bin/env python3
"""Writes openapi/opensearch-operations.json: every request of OpenSearch's REST API, from its official specification.

scripts/parity.mjs sends each of them to Edgewit to find how much of the API it answers. Run this again when the
OpenSearch version that Edgewit follows changes. It needs PyYAML and a clone of the specification:

    git clone https://github.com/opensearch-project/opensearch-api-specification
    python3 scripts/opensearch-operations.py <path of the clone>

Left out are requests that OpenSearch removed in or before the version Edgewit follows, or added after it, and those
that only a hosted service has. Deprecated ones count: clients still send them.
"""

import json
import re
import subprocess
import sys
from pathlib import Path

import yaml

SITE = Path(__file__).resolve().parent.parent
METHODS = ("get", "head", "post", "put", "patch", "delete")


def version(text):
    """`3.6` as (3, 6, 0), so that versions compare."""
    parts = [int(part) for part in str(text).split(".")]
    return tuple(parts + [0] * (3 - len(parts)))


def served(operation, followed):
    """Whether the OpenSearch version Edgewit follows has the operation."""
    added = operation.get("x-version-added")
    removed = operation.get("x-version-removed")
    if added and version(added) > followed:
        return False
    if removed and version(removed) <= followed:
        return False
    only_in = operation.get("x-distributions-included")
    return not only_in or "opensearch.org" in only_in


def main(clone):
    ci = (SITE / "../.github/workflows/ci.yml").read_text()
    followed = re.search(r'OPENSEARCH_VERSION:\s*"([^"]+)"', ci).group(1)
    areas = {}
    for file in sorted(clone.glob("spec/namespaces/*.yaml")):
        paths = yaml.safe_load(file.read_text()).get("paths") or {}
        requests = {
            f"{method.upper()} {path}"
            for path, operations in paths.items()
            for method, operation in operations.items()
            if method in METHODS and served(operation, version(followed))
        }
        if requests:
            areas[file.stem.strip("_")] = sorted(requests, key=lambda r: r.split(" ")[::-1])
    commit = subprocess.check_output(["git", "-C", clone, "log", "-1", "--format=%H %cs"], text=True).split()
    target = SITE / "openapi/opensearch-operations.json"
    spec = {"commit": commit[0], "date": commit[1]}
    target.write_text(json.dumps({"opensearch": followed, "spec": spec, "areas": areas}, indent="\t") + "\n")
    print(f"{sum(map(len, areas.values()))} requests of OpenSearch {followed} in {target}")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    main(Path(sys.argv[1]))
