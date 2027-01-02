#!/usr/bin/env python3
"""Make sure every release gets its image (release-images.yml).

A release's image is published by a CI run of its own, on its tag. This starts that run when there is none, runs its
failed jobs again when it failed or was cancelled, and opens an issue when it still fails after MAX_ATTEMPTS. It
keeps no state of its own, so a missed or failed run of this script is made up for by the next one.

Needs `gh` with GH_TOKEN (actions: write, issues: write) and GITHUB_REPOSITORY.
"""

from __future__ import annotations

import json
import os
import re
import subprocess
import time
from datetime import datetime, timedelta, timezone

# Releases before this one carry a ci.yml that would move `latest` back to them.
FIRST = (4, 0, 0)
# Older releases are left alone: GitHub deletes old runs, so a missing run says nothing about them.
MAX_AGE = timedelta(days=7)
MAX_ATTEMPTS = 4
# GitHub lists a started run up to about a minute late. Ending before that let the next run of this script start a second
# one, so this waits for it: at most CHECKS times PAUSE seconds.
CHECKS = 30
PAUSE = 10


def action(run: dict | None) -> str:
    """What to do for a release whose newest CI run is `run`: start, wait, done, retry or give-up."""
    if run is None:
        return "start"
    if run["status"] != "completed":
        return "wait"
    if run["conclusion"] == "success":
        return "done"
    return "retry" if run["run_attempt"] < MAX_ATTEMPTS else "give-up"


def due(release: dict, now: datetime) -> bool:
    version = re.match(r"v(\d+)\.(\d+)\.(\d+)", release["tag_name"])
    if release["draft"] or not version or tuple(map(int, version.groups())) < FIRST:
        return False
    return now - datetime.fromisoformat(release["published_at"]) < MAX_AGE


def api(path: str, *args: str):
    url = f"repos/{os.environ['GITHUB_REPOSITORY']}/{path}"
    shown = subprocess.run(["gh", "api", url, *args], capture_output=True, text=True, check=False)
    if shown.returncode != 0:
        raise RuntimeError(f"{path}: {shown.stderr.strip()}")
    return json.loads(shown.stdout) if shown.stdout.strip() else None


def report(tag: str, run: dict) -> None:
    title = f"Release {tag} has no image: its CI run keeps failing"
    # A closed one counts too: whoever closed it knows, and opening it again every half hour tells them nothing new.
    opened = api("issues?state=all&creator=github-actions%5Bbot%5D&per_page=100")
    if any(issue["title"] == title for issue in opened):
        return
    body = (f"[The CI run of {tag}]({run['html_url']}) failed {run['run_attempt']} times, so its image is not "
            "published. Once the cause is fixed or gone, run its failed jobs again from that page.")
    api("issues", "-f", f"title={title}", "-f", f"body={body}")


def newest_run(tag: str) -> dict | None:
    runs = api(f"actions/workflows/ci.yml/runs?branch={tag}&per_page=1")["workflow_runs"]
    return runs[0] if runs else None


def wait_until_listed(tag: str, before: dict | None) -> None:
    def seen(run: dict | None):
        return run and (run["id"], run["run_attempt"])

    for _ in range(CHECKS):
        if seen(newest_run(tag)) != seen(before):
            return
        time.sleep(PAUSE)
    raise RuntimeError("the CI run just started is not listed yet")


def ensure(tag: str) -> str:
    run = newest_run(tag)
    todo = action(run)
    if todo == "start":
        api("actions/workflows/ci.yml/dispatches", "-f", f"ref={tag}")
    elif todo == "retry":
        api(f"actions/runs/{run['id']}/rerun-failed-jobs", "-X", "POST")
    elif todo == "give-up":
        report(tag, run)
    if todo in ("start", "retry"):
        wait_until_listed(tag, run)
    return todo


def main() -> int:
    failed = False
    now = datetime.now(timezone.utc)
    for release in api("releases?per_page=100"):
        if not due(release, now):
            continue
        tag = release["tag_name"]
        # One release's trouble must not keep the others from their images.
        try:
            print(f"{tag}: {ensure(tag)}")
        except RuntimeError as err:
            print(f"::error::{tag}: {err}")
            failed = True
    return int(failed)


if __name__ == "__main__":
    raise SystemExit(main())
