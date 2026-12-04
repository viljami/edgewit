#!/usr/bin/env python3
"""Red gate for one round: every test added in the round must FAIL before the round's fix.

Usage: red_gate.py <round-base> <red-commit> <cargo-test-log> <cargo-exit-code>

Run from the PR checkout at <red-commit>, after `cargo test --workspace --no-fail-fast`.
New tests are the test functions added between <round-base> and <red-commit> in test paths
(.github/roles.json). Added functions that never show up in the test results are helpers or
fixtures and are ignored. Human-owned.
"""

from __future__ import annotations

import os
import re
import subprocess
import sys

from roles import matches, CONFIG  # same policy directory

FN = re.compile(r"^\+\s*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+(\w+)")
RESULT = re.compile(r"^test (\S+) \.\.\. (ok|FAILED|ignored)", re.MULTILINE)


def new_test_functions(base: str, red: str) -> set[str]:
    names: set[str] = set()
    files = subprocess.run(["git", "diff", "--name-only", base, red], check=True, capture_output=True, text=True).stdout
    for path in files.split():
        if not matches(path, CONFIG["test_paths"]) or not path.endswith(".rs"):
            continue
        diff = subprocess.run(["git", "diff", "-U0", base, red, "--", path], check=True, capture_output=True, text=True).stdout
        names.update(m.group(1) for line in diff.splitlines() if (m := FN.match(line)))
    return names


def main(base: str, red: str, log_path: str, exit_code: int) -> int:
    log = open(log_path, encoding="utf-8", errors="replace").read()
    results = RESULT.findall(log)
    new = new_test_functions(base, red)
    rows, errors = [], []
    for name in sorted(new):
        pattern = re.compile(rf"(^|::){re.escape(name)}($|::)")
        outcomes = {outcome for test, outcome in results if pattern.search(test)}
        if not outcomes:
            continue  # helper or fixture, not a test
        verdict = "FAILED (good)" if outcomes == {"FAILED"} else "PASSED or ignored: catches nothing"
        if outcomes != {"FAILED"}:
            errors.append(name)
        rows.append(f"| `{name}` | {', '.join(sorted(outcomes))} | {verdict} |")

    lines = [f"### Red gate for round ending at {red[:8]}", "", "| new test | result | verdict |", "|---|---|---|", *rows]
    if exit_code == 0:
        errors.append("<all tests pass>")
        lines.append("\nEvery test passes: this round's tests catch nothing.")
    elif not results:
        lines.append("\nNo test results: the tests do not compile against the code before this round "
                     "(normal for round 1, where the API is new). Red, but not verified per test.")
    elif not rows:
        lines.append("\nNo new test functions found in this round; the suite fails, so the round is red.")
    with open(os.environ.get("GITHUB_STEP_SUMMARY", "/dev/stdout"), "a", encoding="utf-8") as summary:
        summary.write("\n".join(lines) + "\n")
    for name in errors:
        print(f"::error::Red gate: new test {name} does not fail before the fix at {red[:8]}.")
    return 1 if errors else 0


if __name__ == "__main__":
    if len(sys.argv) != 5:
        sys.exit(__doc__)
    sys.exit(main(sys.argv[1], sys.argv[2], sys.argv[3], int(sys.argv[4])))
