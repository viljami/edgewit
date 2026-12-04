"""Tests for the GitHub-related command rules of the role hook (.github/scripts/roles.py hook)."""

from __future__ import annotations

import json
import subprocess
import sys
import unittest
from pathlib import Path

ROLES = Path(__file__).resolve().parents[1] / "roles.py"


def hook(role: str, command: str) -> int:
    call = json.dumps({"tool_name": "Bash", "tool_input": {"command": command}})
    return subprocess.run([sys.executable, str(ROLES), "hook", role], input=call, capture_output=True, text=True).returncode


class GitHubCommandTests(unittest.TestCase):
    def test_any_role_may_open_a_plain_inbox_issue_and_read(self):
        for role in ("builder", "test-writer", "reviewer", "product-owner", "lead-dev"):
            self.assertEqual(hook(role, 'gh issue create --title "x" --body "Filed-By: builder"'), 0, role)
        self.assertEqual(hook("reviewer", "gh issue list --search 'wal torn tail' --state all"), 0)
        self.assertEqual(hook("reviewer", "gh api repos/o/r/pulls/3/files"), 0)

    def test_agents_cannot_change_issue_state_or_labels(self):
        for command in ("gh issue close 3", "gh issue edit 3 --add-label p0", "gh issue reopen 3",
                        'gh issue create --title x --body y --label p0', 'gh issue create -t x -b y -l bug',
                        "gh label create p0"):
            self.assertEqual(hook("product-owner", command), 2, command)

    def test_agents_cannot_merge_close_or_write_through_the_api(self):
        for command in ("gh pr merge 3 --squash", "gh pr close 3", "gh pr ready 3",
                        "gh api -X PATCH repos/o/r/issues/3 -f state=closed",
                        "gh api repos/o/r/issues/3/comments -f body=hi", "gh api --method DELETE repos/o/r/git/refs/heads/x"):
            self.assertEqual(hook("reviewer", command), 2, command)


if __name__ == "__main__":
    unittest.main()
