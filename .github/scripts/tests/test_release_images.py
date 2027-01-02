"""Tests for .github/scripts/release_images.py, with the GitHub API replaced by a recorder."""

import sys
import unittest
from datetime import datetime, timezone
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import release_images  # noqa: E402

NOW = datetime(2026, 12, 22, 20, tzinfo=timezone.utc)


def run(status="completed", conclusion="failure", attempt=1):
    return {"id": 7, "status": status, "conclusion": conclusion, "run_attempt": attempt, "html_url": "https://ci/7"}


def release(tag, published="2026-12-22T18:00:00Z", draft=False):
    return {"tag_name": tag, "published_at": published, "draft": draft}


class ReleaseImagesTest(unittest.TestCase):
    def ensure(self, *runs, issues=(), late=2):
        """What `ensure` answers, and the paths it wrote to. A started run is listed only after `late` more looks."""
        writes, looks = [], []

        def api(path, *args):
            if args:
                writes.append(path)
                return None
            if "runs?branch=" not in path:
                return [issue for issue in issues if issue["state"] == "open" or "state=all" in path]
            looks.append(path)
            return {"workflow_runs": [run("queued", None, attempt=9)] if len(looks) > 1 + late else list(runs)}

        with mock.patch.object(release_images, "api", api), mock.patch.object(release_images.time, "sleep"):
            return release_images.ensure("v4.0.1"), writes

    def test_a_release_without_a_run_gets_one(self):
        self.assertEqual(self.ensure(), ("start", ["actions/workflows/ci.yml/dispatches"]))

    def test_a_running_or_green_run_is_left_alone(self):
        self.assertEqual(self.ensure(run("in_progress", None)), ("wait", []))
        self.assertEqual(self.ensure(run(conclusion="success")), ("done", []))

    def test_a_failed_or_cancelled_run_is_run_again(self):
        for conclusion in ("failure", "cancelled", "timed_out"):
            with self.subTest(conclusion):
                self.assertEqual(self.ensure(run(conclusion=conclusion)),
                                 ("retry", ["actions/runs/7/rerun-failed-jobs"]))

    def test_a_run_that_keeps_failing_opens_one_issue(self):
        last = run(attempt=release_images.MAX_ATTEMPTS)
        self.assertEqual(self.ensure(last), ("give-up", ["issues"]))
        for state in ("open", "closed"):
            with self.subTest(state):
                known = {"title": "Release v4.0.1 has no image: its CI run keeps failing", "state": state}
                self.assertEqual(self.ensure(last, issues=[known]), ("give-up", []))

    def test_a_started_run_that_is_never_listed_is_an_error(self):
        with self.assertRaises(RuntimeError):
            self.ensure(late=release_images.CHECKS)

    def test_only_recent_releases_from_4_0_0_are_looked_at(self):
        self.assertTrue(release_images.due(release("v4.0.0"), NOW))
        self.assertTrue(release_images.due(release("v10.0.0"), NOW))
        self.assertFalse(release_images.due(release("v3.58.0"), NOW))
        self.assertFalse(release_images.due(release("v4.0.0", "2026-12-01T00:00:00Z"), NOW))
        self.assertFalse(release_images.due({**release("v4.0.0", None), "draft": True}, NOW))


if __name__ == "__main__":
    unittest.main()
