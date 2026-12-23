#!/usr/bin/env python3
"""Post the mutants no test noticed last night as a comment on one standing issue (mutants.yml).

Usage: mutants_report.py <directory>, holding <job>/{changed,share}/mutants.out of every job (mutants.sh). A mutant
that the comparison with OpenSearch noticed (mutants_confirm.py) counts as caught.

A night without survivors posts nothing. Needs `gh` with GH_TOKEN (issues: write), GITHUB_REPOSITORY and RUN_URL.
"""

from __future__ import annotations

import json
import os
import subprocess
import sys
from pathlib import Path

TITLE = "Mutants that no test notices"
BODY = (
    "Every night `cargo mutants` breaks the code in small ways and runs the tests "
    "([docs/workflow.md](../blob/main/docs/workflow.md), \"Mutants\"). A comment here lists the breaks of one night "
    "that no test noticed. Each needs a test, or no action when the break changes nothing a user could see. This issue "
    "stays open; a new one is opened if it is closed."
)
# GitHub refuses a comment over 65536 characters.
LIMIT = 60_000
OUTCOMES = ("caught", "missed", "timeout", "unviable")
SECTIONS = {"changed": "In the last day's changes", "share": "In tonight's share of the code"}


def lines(path: Path) -> list[str]:
    return path.read_text().splitlines() if path.is_file() else []


def collect(directory: Path, part: str) -> tuple[dict[str, list[str]], int]:
    """The mutants of `part` by outcome, over all jobs, and how many there was no time for."""
    found: dict[str, list[str]] = {outcome: [] for outcome in OUTCOMES}
    planned = 0
    for out in sorted(directory.glob(f"*/{part}/mutants.out")):
        mutants = out / "mutants.json"
        planned += len(json.loads(mutants.read_text())) if mutants.is_file() else 0
        for outcome in OUTCOMES:
            found[outcome] += lines(out / f"{outcome}.txt")
        for mutant in lines(out / "compat.txt"):
            found["missed"].remove(mutant)
            found["caught"].append(mutant)
    return found, planned - sum(map(len, found.values()))


def comment(directory: Path, run_url: str) -> str | None:
    """The night's comment, or None when every tested mutant was caught."""
    text, survivors = [], 0
    for part, heading in SECTIONS.items():
        found, untested = collect(directory, part)
        missed = sorted(set(found["missed"]))
        survivors += len(missed)
        tested = sum(len(found[outcome]) for outcome in ("caught", "missed", "timeout"))
        text += [f"### {heading}", "", f"{len(missed)} of {tested} mutants survived; no time for {untested} more.", ""]
        text += [f"- `{line}`" for line in missed] + [""]
    if not survivors:
        return None
    text.append(f"Test one file again with `make mutants FILES=<file>`. [The run]({run_url}) has the logs.")
    whole = "\n".join(text)
    if len(whole) <= LIMIT:
        return whole
    return whole[:LIMIT].rsplit("\n", 1)[0] + f"\n\nThe list goes on in [the run]({run_url})."


def api(path: str, body: dict | None = None):
    url = f"repos/{os.environ['GITHUB_REPOSITORY']}/{path}"
    call = ["gh", "api", url, *(["--input", "-"] if body else [])]
    shown = subprocess.run(call, input=json.dumps(body) if body else None, capture_output=True, text=True, check=False)
    if shown.returncode != 0:
        raise RuntimeError(f"{path}: {shown.stderr.strip()}")
    return json.loads(shown.stdout)


def post(text: str) -> None:
    # Only this workflow's own issue: anyone can open one with the same title.
    query = "issues?state=open&creator=github-actions%5Bbot%5D&per_page=100"
    known = [issue["number"] for issue in api(query) if issue["title"] == TITLE]
    number = known[0] if known else api("issues", {"title": TITLE, "body": BODY})["number"]
    api(f"issues/{number}/comments", {"body": text})


def main() -> int:
    text = comment(Path(sys.argv[1]), os.environ["RUN_URL"])
    print(text or "Every tested mutant was caught.")
    if text:
        post(text)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
