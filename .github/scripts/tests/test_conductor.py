"""Tests for the conductor's pipeline logic, with fake GitHub, git and agents.

Run: python3 -m unittest discover -s .github/scripts/tests
"""

from __future__ import annotations

import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import conductor as c  # noqa: E402
import signal  # noqa: E402

from conductor_io import (AgentResult, GitHubError, OutOfTokens, StopNow, parse_block, parse_stream,  # noqa: E402
                          tool_summary)

LOG: list[str] = []
c.log = LOG.append  # keep test output quiet, and let tests read the progress lines


class FakeGitHub:
    def __init__(self, issues: dict[int, set[str]], ci: list[str] | None = None, merge_error: str = "") -> None:
        self.issues = {n: {"number": n, "title": f"issue {n}", "labels": set(ls), "open": True} for n, ls in issues.items()}
        self.comments: list[tuple[int, str]] = []
        self.prs: dict[str, dict] = {}
        self.pulls: dict[int, dict] = {}  # by number, for `merged`
        self.merged: list[int] = []
        self.closed_prs: list[int] = []
        self.ci = ci or []
        self.merge_error = merge_error
        self.files = [{"filename": "crates/edgewit/src/x.rs", "additions": 40, "deletions": 2}]

    def _view(self, i: dict) -> dict:
        return {"number": i["number"], "title": i["title"], "labels": [{"name": n} for n in sorted(i["labels"])]}

    def open_issues(self):
        return [self._view(i) for i in self.issues.values() if i["open"]]

    def issue(self, n):
        return dict(self._view(self.issues[n]), state="open" if self.issues[n]["open"] else "closed")

    def pr(self, n):
        return self.pulls[n]

    def create_issue(self, title, body, labels):
        n = max(self.issues, default=0) + 1
        self.issues[n] = {"number": n, "title": title, "labels": set(labels), "open": True}
        return n

    def add_labels(self, n, labels):
        self.issues[n]["labels"] |= set(labels)

    def remove_label(self, n, label):
        self.issues[n]["labels"].discard(label)

    def comment(self, n, body):
        self.comments.append((n, body))

    def close_issue(self, n, reason="completed"):
        self.issues[n]["open"] = False

    def find_pr(self, branch):
        return self.prs.get(branch)

    def create_pr(self, branch, title, body):
        pr = {"number": 100 + len(self.prs), "html_url": f"https://pr/{branch}", "head": {"ref": branch}}
        self.prs[branch] = pr
        return pr

    def pr_files(self, n):
        return self.files

    def merge_pr(self, n, title):
        if self.merge_error:
            raise GitHubError(self.merge_error)
        self.merged.append(n)

    def close_pr(self, n):
        self.closed_prs.append(n)

    def delete_branch(self, branch):
        pass

    def wait_ci(self, sha):
        return (self.ci.pop(0) if self.ci else "success"), "https://ci"

    def failed_checks(self, sha):
        return "- test: https://ci/test"


class FakeGit:
    def __init__(self, tasks: dict[str, dict]) -> None:
        self.specs = tasks
        self.heads: dict[Path, int] = {}
        self.bumped = True
        self.cleaned: list[Path] = []

    def __call__(self, *args, cwd=None):
        return "main-sha\n" if args == ("rev-parse", "origin/main") else ""

    def fetch(self):
        pass

    def tasks(self):
        return {k: dict(v, path=f"tasks/{k}.toml") for k, v in self.specs.items()}

    def worktree(self, branch, existing):
        path = Path("/wt") / branch
        self.heads[path] = 1 if existing else 0
        return path

    def remove_worktree(self, path):
        pass

    def head(self, path):
        return "main-sha" if self.heads[path] == 0 else f"sha-{self.heads[path]}"

    def push(self, path, branch):
        pass

    def version_bumped(self, path):
        return self.bumped

    def clean(self, path):
        self.cleaned.append(path)
        return []

    def commit(self, path):
        self.heads[path] += 1


class FakeAgent:
    """Answers each role from a script: a list of (block, commits) per role, in call order."""

    def __init__(self, git: FakeGit, script: dict[str, list]) -> None:
        self.git, self.script, self.calls = git, script, []

    def __call__(self, role, prompt, cwd):
        self.calls.append((role, prompt))
        answers = self.script.get(role, [])
        block, commits = answers.pop(0) if answers else ({"status": "done"}, role != "reviewer")
        if block == "out-of-tokens":
            raise OutOfTokens("usage limit")
        if block == "stop-now":
            raise StopNow("SIGINT")
        if block == "ctrl-c":
            self.on_ctrl_c()
            block = {"status": "done"}
        if commits:
            self.git.commit(cwd)
        return AgentResult(block, 1.0, "")


DONE = {"status": "done"}
MERGE = {"status": "done", "verdict": "merge"}


class FakeRedCheck:
    """Answers each red check from a list of problem lists (empty: the round is red as required)."""

    def __init__(self, answers: list[list[str]] | None = None) -> None:
        self.answers, self.calls = answers or [], []

    def __call__(self, cwd, base, task):
        self.calls.append((base, task["id"]))
        return (self.answers.pop(0) if self.answers else []), "| table |"


def make(issues, tasks, script, red=None, **gh_kwargs):
    gh, git = FakeGitHub(issues, **gh_kwargs), FakeGit(tasks)
    agent = FakeAgent(git, script)
    return c.Conductor(gh, git, agent, c.Budget(max_items=10, max_usd=100), "human", red_check=red or FakeRedCheck()), gh, agent


def roles(agent):
    return [role for role, _ in agent.calls]


class BuildTests(unittest.TestCase):
    def test_feature_runs_test_writer_builder_reviewer_then_merges(self):
        cond, gh, agent = make({1: {c.READY}}, {"T-1": {"id": "T-1", "issue": 1}}, {"reviewer": [(MERGE, False)]})
        cond.run()
        self.assertEqual(roles(agent), ["test-writer", "builder", "reviewer"])
        self.assertEqual(gh.merged, [100])
        self.assertFalse(gh.issues[1]["open"])

    def test_refactor_skips_the_test_writer(self):
        cond, gh, agent = make({1: {c.READY}}, {"T-1": {"id": "T-1", "issue": 1, "kind": "refactor"}},
                               {"reviewer": [(MERGE, False)]})
        cond.run()
        self.assertEqual(roles(agent), ["builder", "reviewer"])

    def test_two_change_rounds_then_can_not_finish(self):
        changes = ({"status": "done", "verdict": "changes", "changes": [{"owner": "builder", "item": "x"}]}, False)
        cond, gh, agent = make({1: {c.READY}}, {"T-1": {"id": "T-1", "issue": 1}}, {"reviewer": [changes] * 3})
        cond.run()
        self.assertEqual(roles(agent), ["test-writer", "builder", "reviewer", "builder", "reviewer", "builder", "reviewer"])
        self.assertIn(c.HUMAN, gh.issues[1]["labels"])
        self.assertTrue(any("can not finish" in body for _, body in gh.comments))
        self.assertEqual(gh.merged, [])

    def test_test_writer_requests_start_the_round_at_the_test_writer(self):
        changes = ({"status": "done", "verdict": "changes", "changes": [{"owner": "test-writer", "item": "edge"}]}, False)
        cond, gh, agent = make({1: {c.READY}}, {"T-1": {"id": "T-1", "issue": 1}}, {"reviewer": [changes, (MERGE, False)]})
        cond.run()
        self.assertEqual(roles(agent), ["test-writer", "builder", "reviewer", "test-writer", "builder", "reviewer"])
        self.assertIn("- edge", agent.calls[3][1])

    def test_red_ci_goes_back_to_the_builder_with_the_failing_jobs(self):
        cond, gh, agent = make({1: {c.READY}}, {"T-1": {"id": "T-1", "issue": 1}}, {"reviewer": [(MERGE, False)]},
                               ci=["failure", "success"])
        cond.run()
        self.assertEqual(roles(agent), ["test-writer", "builder", "builder", "reviewer"])
        self.assertIn("CI failed", agent.calls[2][1])

    def test_ci_that_stays_red_escalates(self):
        cond, gh, agent = make({1: {c.READY}}, {"T-1": {"id": "T-1", "issue": 1, "budget": {"max_builder_iterations": 1}}},
                               {}, ci=["failure", "failure"])
        cond.run()
        self.assertIn(c.HUMAN, gh.issues[1]["labels"])
        self.assertNotIn("reviewer", roles(agent))

    def test_too_big_goes_to_the_lead_dev(self):
        blocked = ({"status": "blocked", "reason": "too-big", "details": "3 modules"}, False)
        cond, gh, agent = make({1: {c.READY}}, {"T-1": {"id": "T-1", "issue": 1}},
                               {"builder": [blocked], "lead-dev": [({"status": "blocked", "reason": "x"}, False)]})
        cond.run()
        self.assertEqual(roles(agent)[:2], ["test-writer", "builder"])
        self.assertIn("lead-dev", roles(agent))
        self.assertEqual(gh.closed_prs, [100])

    def test_unclear_spec_goes_back_to_triage_once(self):
        blocked = ({"status": "blocked", "reason": "spec-ambiguous", "details": "which status?"}, False)
        cond, gh, agent = make({1: {c.READY}}, {"T-1": {"id": "T-1", "issue": 1}},
                               {"test-writer": [blocked], "product-owner": [({"status": "done", "decisions": []}, False)]})
        cond.run()
        self.assertIn(c.CLARIFIED, gh.issues[1]["labels"])
        self.assertIn("product-owner", roles(agent))

    def test_oversized_diff_is_not_auto_merged(self):
        cond, gh, agent = make({1: {c.READY}}, {"T-1": {"id": "T-1", "issue": 1}}, {"reviewer": [(MERGE, False)]})
        gh.files = [{"filename": "crates/edgewit/src/a.rs", "additions": 400, "deletions": 0},
                    {"filename": "crates/edgewit/tests/a.rs", "additions": 900, "deletions": 0}]
        cond.run()
        self.assertEqual(gh.merged, [])
        self.assertIn(c.HUMAN, gh.issues[1]["labels"])

    def test_high_risk_is_not_auto_merged(self):
        cond, gh, agent = make({1: {c.READY, c.HIGH_RISK}}, {"T-1": {"id": "T-1", "issue": 1}}, {"reviewer": [(MERGE, False)]})
        cond.run()
        self.assertEqual(gh.merged, [])

    def test_refused_merge_escalates_instead_of_crashing(self):
        cond, gh, agent = make({1: {c.READY}}, {"T-1": {"id": "T-1", "issue": 1}}, {"reviewer": [(MERGE, False)]},
                               merge_error="405 code owner review required")
        cond.run()
        self.assertIn(c.HUMAN, gh.issues[1]["labels"])

    def test_missing_version_bump_goes_back_to_the_builder(self):
        cond, gh, agent = make({1: {c.READY}}, {"T-1": {"id": "T-1", "issue": 1}}, {"reviewer": [(MERGE, False)] * 2})
        cond.git.bumped = False
        original = agent.__call__

        def bump_on_builder_round_2(role, prompt, cwd):
            if role == "builder" and "Bump the workspace version" in prompt:
                cond.git.bumped = True
            return original(role, prompt, cwd)

        cond.agent = bump_on_builder_round_2
        cond.run()
        self.assertEqual(roles(agent), ["test-writer", "builder", "reviewer", "builder", "reviewer"])
        self.assertEqual(gh.merged, [100])

    def test_tests_only_task_needs_no_version_bump(self):
        cond, gh, agent = make({1: {c.READY}}, {"T-1": {"id": "T-1", "issue": 1, "kind": "tests"}}, {"reviewer": [(MERGE, False)]})
        cond.git.bumped = False
        cond.run()
        self.assertEqual(gh.merged, [100])

    def test_dependencies_and_priority_pick_the_order(self):
        tasks = {"T-1": {"id": "T-1", "issue": 1, "depends_on": ["T-2"]}, "T-2": {"id": "T-2", "issue": 2},
                 "T-3": {"id": "T-3", "issue": 3}}
        cond, gh, _ = make({1: {c.READY, "p0"}, 2: {c.READY, "p2"}, 3: {c.READY, "p1"}}, tasks, {})
        issue, _ = cond.next_ready(gh.open_issues(), cond.git.tasks())
        self.assertEqual(issue["number"], 3)  # #1 waits for T-2; #3 outranks #2

    def test_interrupted_item_resumes_at_review(self):
        cond, gh, agent = make({1: {c.PROGRESS}}, {"T-1": {"id": "T-1", "issue": 1}}, {"reviewer": [(MERGE, False)]})
        gh.prs["task/T-1"] = {"number": 7, "html_url": "https://pr/7", "head": {"ref": "task/T-1"}}
        cond.run()
        self.assertEqual(roles(agent), ["reviewer"])
        self.assertEqual(gh.merged, [7])

    def test_epic_closes_with_its_last_subtask(self):
        tasks = {"T-1": {"id": "T-1", "issue": 1}, "T-2": {"id": "T-2", "issue": 2, "parent": "T-1"}}
        cond, gh, _ = make({1: {c.EPIC}, 2: {c.READY}}, tasks, {"reviewer": [(MERGE, False)]})
        cond.run()
        self.assertFalse(gh.issues[1]["open"])
        self.assertEqual(gh.issues[1]["labels"], set())
        self.assertEqual(gh.issues[2]["labels"], set())


class MergedTests(unittest.TestCase):
    """`conductor.py merged PR`: CI marks a PR's issues done after any merge, also one a human made."""

    TASKS = {"T-1": {"id": "T-1", "issue": 1}, "T-2": {"id": "T-2", "issue": 2, "parent": "T-1"},
             "T-3": {"id": "T-3", "issue": 3, "parent": "T-1"}}

    def merged_pr(self, issues, body, closed=(), merged_at="2026-12-06T10:00:00Z"):
        cond, gh, _ = make(issues, self.TASKS, {})
        for n in closed:
            gh.issues[n]["open"] = False
        gh.pulls[9] = {"number": 9, "body": body, "merged_at": merged_at}
        c.merged(cond, 9)
        return gh

    def test_closes_the_linked_issue_and_drops_its_state_label(self):
        gh = self.merged_pr({1: {c.EPIC}, 2: {c.HUMAN, "p1"}, 3: {c.READY}}, "Closes #2\n\nSpec: `tasks/T-2.toml`")
        self.assertFalse(gh.issues[2]["open"])
        self.assertEqual(gh.issues[2]["labels"], {"p1"})
        self.assertTrue(gh.issues[1]["open"])  # T-3 is still open

    def test_an_issue_github_already_closed_loses_its_state_label(self):
        gh = self.merged_pr({1: {c.EPIC}, 2: {c.PROGRESS}, 3: {c.READY}}, "Closes #2", closed=[2])
        self.assertFalse(gh.issues[2]["open"])
        self.assertEqual(gh.issues[2]["labels"], set())

    def test_the_last_subtask_closes_its_epic(self):
        gh = self.merged_pr({1: {c.EPIC, "p1"}, 2: {c.PROGRESS}, 3: {c.READY}}, "Fixes #2, resolves #3")
        self.assertFalse(any(gh.issues[n]["open"] for n in (1, 2, 3)))
        self.assertEqual(gh.issues[1]["labels"], {"p1"})
        self.assertEqual([n for n, body in gh.comments if "Closing the epic" in body], [1])

    def test_a_closed_epic_is_not_closed_again(self):
        gh = self.merged_pr({1: set(), 2: set(), 3: set()}, "Closes #2", closed=[1, 3])
        self.assertFalse(gh.issues[2]["open"])
        self.assertEqual(gh.comments, [])

    def test_an_unmerged_pr_changes_nothing(self):
        gh = self.merged_pr({2: {c.PROGRESS}}, "Closes #2", merged_at=None)
        self.assertTrue(gh.issues[2]["open"])
        self.assertEqual(gh.issues[2]["labels"], {c.PROGRESS})

    def test_linked_issues_reads_github_closing_keywords_only(self):
        body = "Closes #4. fixed #5; Resolves: #6, closes #4 again. See #7, part of #8, viljami/other#9, closes#10"
        self.assertEqual(c.linked_issues(body), [4, 5, 6])


class RedCheckTests(unittest.TestCase):
    TASKS = {"T-1": {"id": "T-1", "issue": 1}}

    def test_red_check_runs_after_the_test_writer_and_reports_on_the_pr(self):
        red = FakeRedCheck()
        cond, gh, agent = make({1: {c.READY}}, self.TASKS, {"reviewer": [(MERGE, False)]}, red=red)
        cond.run()
        self.assertEqual(red.calls, [("main-sha", "T-1")])  # the tests added since the commit before the step
        self.assertTrue(any(n == 100 and body.startswith("✅ Red check") for n, body in gh.comments))
        self.assertEqual(gh.merged, [100])

    def test_failed_red_check_goes_back_to_the_test_writer_before_the_builder(self):
        red = FakeRedCheck([["`ac1_x` passes before the implementation, so it catches nothing"], []])
        cond, gh, agent = make({1: {c.READY}}, self.TASKS, {"reviewer": [(MERGE, False)]}, red=red)
        cond.run()
        self.assertEqual(roles(agent), ["test-writer", "test-writer", "builder", "reviewer"])
        self.assertIn("red check failed", agent.calls[1][1])
        self.assertIn("ac1_x", agent.calls[1][1])
        self.assertEqual(gh.merged, [100])

    def test_red_check_that_stays_failed_goes_to_the_human_without_building(self):
        red = FakeRedCheck([["`ac1_x` passes"]] * (c.RED_RETRIES + 1))
        cond, gh, agent = make({1: {c.READY}}, self.TASKS, {}, red=red)
        cond.run()
        self.assertNotIn("builder", roles(agent))
        self.assertIn(c.HUMAN, gh.issues[1]["labels"])
        self.assertTrue(any("test-suspect" in body and "ac1_x" in body for _, body in gh.comments))

    def test_test_writer_that_finds_existing_behavior_sends_the_spec_back_to_triage(self):
        red = FakeRedCheck([["`ac1_x` passes"]])
        blocked = ({"status": "blocked", "reason": "spec-ambiguous", "details": "AC1 already holds"}, False)
        cond, gh, agent = make({1: {c.READY}}, self.TASKS, {"test-writer": [(DONE, True), blocked]}, red=red)
        cond.run()
        self.assertNotIn("builder", roles(agent))
        self.assertIn(c.CLARIFIED, gh.issues[1]["labels"])

    def test_later_rounds_report_without_blocking(self):
        changes = ({"status": "done", "verdict": "changes", "changes": [{"owner": "test-writer", "item": "gap"}]}, False)
        red = FakeRedCheck([[], ["`r2_gap` passes before the implementation, so it catches nothing"]])
        cond, gh, agent = make({1: {c.READY}}, self.TASKS, {"reviewer": [changes, (MERGE, False)]}, red=red)
        cond.run()
        self.assertEqual(roles(agent), ["test-writer", "builder", "reviewer", "test-writer", "builder", "reviewer"])
        self.assertTrue(any(body.startswith("ℹ️ Red check") and "r2_gap" in body for _, body in gh.comments))
        self.assertEqual(gh.merged, [100])

    def test_tasks_without_a_builder_have_no_red_check(self):
        red = FakeRedCheck()
        cond, _, _ = make({1: {c.READY}}, {"T-1": {"id": "T-1", "issue": 1, "kind": "tests"}},
                          {"reviewer": [(MERGE, False)]}, red=red)
        cond.run()
        self.assertEqual(red.calls, [])


class LoopTests(unittest.TestCase):
    def test_inbox_is_triaged_before_ready_work(self):
        decisions = {"status": "done", "decisions": [{"issue": 2, "action": "close", "note": "duplicate of #1"}]}
        cond, gh, agent = make({1: {c.READY}, 2: set()}, {"T-1": {"id": "T-1", "issue": 1}},
                               {"product-owner": [(decisions, False)], "reviewer": [(MERGE, False)]})
        cond.run()
        self.assertEqual(roles(agent)[0], "product-owner")
        self.assertFalse(gh.issues[2]["open"])
        self.assertEqual(gh.merged, [100])

    def test_triage_marks_ready_and_prioritizes(self):
        decisions = {"status": "done", "decisions": [{"issue": 1, "action": "ready", "priority": "p0"}]}
        cond, gh, agent = make({1: set()}, {"T-1": {"id": "T-1", "issue": 1}},
                               {"product-owner": [(decisions, True)], "reviewer": [(MERGE, False)]})
        cond.run()
        self.assertEqual(gh.merged, [100, 101])  # the plan PR, then the task PR

    def test_triage_question_goes_to_the_human(self):
        decisions = {"status": "done", "decisions": [{"issue": 1, "action": "needs-human", "note": "which version?"}]}
        cond, gh, _ = make({1: set()}, {}, {"product-owner": [(decisions, False)]})
        cond.run()
        self.assertIn(c.HUMAN, gh.issues[1]["labels"])
        self.assertTrue(any("which version?" in body for _, body in gh.comments))

    def test_needs_split_is_split_before_ready_work(self):
        tasks = {"T-1": {"id": "T-1", "issue": 1}, "T-2": {"id": "T-2", "issue": 2}}
        cond, gh, agent = make({1: {c.READY, "p0"}, 2: {c.SPLIT, "p2"}}, tasks,
                               {"lead-dev": [({"status": "done", "subtasks": []}, False)],
                                "reviewer": [(MERGE, False)] * 2})
        cond.run()
        self.assertEqual(roles(agent)[0], "lead-dev")
        self.assertEqual(gh.merged, [100, 101])

    def test_triage_then_split_then_build(self):
        decisions = {"status": "done", "decisions": [{"issue": 1, "action": "needs-split", "priority": "p1"},
                                                     {"issue": 2, "action": "ready", "priority": "p0"}]}
        tasks = {"T-1": {"id": "T-1", "issue": 1}, "T-2": {"id": "T-2", "issue": 2}}
        cond, _, agent = make({1: set(), 2: set()}, tasks,
                               {"product-owner": [(decisions, False)],
                                "lead-dev": [({"status": "done", "subtasks": []}, False)],
                                "reviewer": [(MERGE, False)] * 2})
        cond.run()
        self.assertEqual(roles(agent)[:3], ["product-owner", "lead-dev", "test-writer"])

    def test_status_names_split_as_next_before_ready_work(self):
        import contextlib
        import io
        tasks = {"T-1": {"id": "T-1", "issue": 1}, "T-2": {"id": "T-2", "issue": 2}}
        cond, *_ = make({1: {c.READY}, 2: {c.SPLIT}}, tasks, {})
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            c.status(cond)
        self.assertIn("Next: split #2", out.getvalue())

    def test_split_labels_the_subtasks_and_makes_an_epic(self):
        tasks = {"T-1": {"id": "T-1", "issue": 1}}
        cond, gh, agent = make({1: {c.SPLIT, "p0"}, 2: {c.EPIC}, 3: {c.EPIC}}, tasks,
                               {"lead-dev": [({"status": "done", "subtasks": [2, 3]}, True)]})
        cond.budget.max_items = 0  # stop after planning
        cond.split(gh.open_issues()[0], cond.git.tasks())
        self.assertEqual(gh.issues[1]["labels"], {c.EPIC, "p0"})
        self.assertTrue({c.READY, "p0"} <= gh.issues[2]["labels"])

    def test_budget_stops_between_items(self):
        tasks = {"T-1": {"id": "T-1", "issue": 1}, "T-2": {"id": "T-2", "issue": 2}}
        cond, gh, agent = make({1: {c.READY}, 2: {c.READY}}, tasks, {"reviewer": [(MERGE, False)] * 2})
        cond.budget.max_items = 1
        reason = cond.run()
        self.assertEqual(gh.merged, [100])
        self.assertIn("item limit", reason)

    def test_usage_limit_stops_cleanly_and_posts_a_digest(self):
        cond, gh, agent = make({1: {c.READY}}, {"T-1": {"id": "T-1", "issue": 1}}, {"test-writer": [("out-of-tokens", False)]})
        reason = cond.run()
        self.assertIn("usage limit", reason)
        self.assertTrue(any("conductor run finished" in body for _, body in gh.comments))

    def test_empty_queue_asks_the_human(self):
        cond, gh, _ = make({}, {}, {})
        self.assertEqual(cond.run(), "queue empty")
        self.assertTrue(any("@human" in body and "What next?" in body for _, body in gh.comments))


class StopTests(unittest.TestCase):
    def tearDown(self):
        signal.signal(signal.SIGINT, signal.default_int_handler)
        signal.signal(signal.SIGTERM, signal.SIG_DFL)

    def test_first_ctrl_c_finishes_the_item_then_stops(self):
        tasks = {"T-1": {"id": "T-1", "issue": 1}, "T-2": {"id": "T-2", "issue": 2}}
        cond, gh, agent = make({1: {c.READY}, 2: {c.READY}}, tasks,
                               {"builder": [("ctrl-c", True)], "reviewer": [(MERGE, False)] * 2})
        agent.on_ctrl_c = lambda: cond.request_stop(signal.SIGINT, None)
        reason = cond.run()
        self.assertEqual(reason, "stopped by you, between items")
        self.assertEqual(gh.merged, [100])  # #1 finished, #2 never started
        self.assertIn(c.READY, gh.issues[2]["labels"])
        self.assertTrue(any("stopped by you" in body for _, body in gh.comments))

    def test_second_ctrl_c_stops_at_once(self):
        cond, *_ = make({}, {}, {})
        cond.request_stop(signal.SIGINT, None)
        with self.assertRaises(StopNow):
            cond.request_stop(signal.SIGINT, None)

    def test_stop_now_mid_build_sends_the_item_back_to_ready(self):
        cond, gh, agent = make({1: {c.READY}}, {"T-1": {"id": "T-1", "issue": 1}}, {"builder": [("stop-now", False)]})
        reason = cond.run()
        self.assertEqual(reason, "stopped by you, mid-item")
        self.assertEqual(gh.issues[1]["labels"], {c.READY})
        self.assertTrue(any("#1 T-1 stopped mid-way" in body for _, body in gh.comments))

    def test_stop_now_mid_planning_says_what_to_check(self):
        cond, gh, agent = make({1: set()}, {}, {"product-owner": [("stop-now", False)]})
        cond.run()
        self.assertTrue(any("planning step `Plan: triage #1` stopped mid-way" in body for _, body in gh.comments))


class IsolationTests(unittest.TestCase):
    def test_every_agent_starts_from_a_clean_worktree(self):
        cond, gh, agent = make({1: {c.READY}}, {"T-1": {"id": "T-1", "issue": 1}}, {"reviewer": [(MERGE, False)]})
        cond.run()
        self.assertEqual(len(cond.git.cleaned), len(agent.calls))  # one clean before each of the 3 roles

    def test_agents_run_with_auto_memory_off(self):
        import conductor_io
        self.assertEqual(conductor_io.AGENT_ENV["CLAUDE_CODE_DISABLE_AUTO_MEMORY"], "1")


class LeanCtxTests(unittest.TestCase):
    HOOK = Path(__file__).resolve().parents[1] / "lean-ctx-hook.sh"
    AGENTS = Path(__file__).resolve().parents[3] / ".claude" / "agents"

    def test_auto_uses_lean_ctx_only_when_installed(self):
        import conductor_io
        self.assertTrue(conductor_io.lean_ctx_enabled("auto", "/usr/bin/lean-ctx"))
        self.assertFalse(conductor_io.lean_ctx_enabled("auto", None))
        self.assertFalse(conductor_io.lean_ctx_enabled("off", "/usr/bin/lean-ctx"))

    def test_on_without_lean_ctx_is_an_error(self):
        import conductor_io
        with self.assertRaises(SystemExit):
            conductor_io.lean_ctx_enabled("on", None)

    def test_agents_get_the_switch_only_when_enabled(self):
        import conductor_io
        on, off = conductor_io.agent_env(True), conductor_io.agent_env(False)
        self.assertEqual(on["CONDUCTOR_LEAN_CTX"], "1")
        self.assertNotIn("CONDUCTOR_LEAN_CTX", off)
        self.assertEqual(off, conductor_io.AGENT_ENV)
        self.assertEqual(on["CLAUDE_CODE_DISABLE_AUTO_MEMORY"], "1")

    def run_hook(self, env: dict) -> subprocess.CompletedProcess:
        return subprocess.run(["/bin/sh", str(self.HOOK)], input='{"tool_name": "Bash"}', capture_output=True,
                              text=True, env=env, check=False)

    def test_hook_does_nothing_outside_the_conductor(self):
        result = self.run_hook({"PATH": os.environ["PATH"]})
        self.assertEqual((result.returncode, result.stdout), (0, ""))

    def test_hook_hands_the_tool_call_to_lean_ctx_under_the_conductor(self):
        with tempfile.TemporaryDirectory() as bin_dir:
            fake = Path(bin_dir) / "lean-ctx"
            fake.write_text('#!/bin/sh\necho "args: $*"\ncat\n')
            fake.chmod(0o755)
            result = self.run_hook({"PATH": f"{bin_dir}:{os.environ['PATH']}", "CONDUCTOR_LEAN_CTX": "1"})
        self.assertEqual(result.stdout, 'args: hook rewrite\n{"tool_name": "Bash"}')

    def test_hook_does_nothing_when_lean_ctx_is_missing(self):
        result = self.run_hook({"PATH": "/nonexistent", "CONDUCTOR_LEAN_CTX": "1"})
        self.assertEqual((result.returncode, result.stdout), (0, ""))

    def test_every_agent_runs_the_hook_on_bash(self):
        for agent in sorted(self.AGENTS.glob("*.md")):
            with self.subTest(agent=agent.name):
                self.assertIn('.github/scripts/lean-ctx-hook.sh"', agent.read_text())


class ProgressTests(unittest.TestCase):
    def test_a_build_reports_each_step_as_it_happens(self):
        LOG.clear()
        changes = ({"status": "done", "verdict": "changes", "changes": [{"owner": "builder", "item": "rename x"}]}, False)
        cond, gh, agent = make({1: {c.READY}}, {"T-1": {"id": "T-1", "issue": 1, "title": "Add x"}},
                               {"reviewer": [changes, (MERGE, False)]})
        cond.run()
        text = "\n".join(LOG)
        for expected in ("queue: inbox 0, ready 1", "build #1 T-1 (feature): Add x", "round 1: test-writer",
                         "test-writer: done in 0 min, 1.00 USD", "PR opened: https://pr/task/T-1", "review 1: changes",
                         "(builder) rename x", "round 2: builder", "review 2: merge", "merged https://pr/task/T-1",
                         "stopping: queue empty"):
            self.assertIn(expected, text)

    def test_tool_calls_are_one_short_line(self):
        self.assertEqual(tool_summary("Bash", {"command": "cargo test\n  -p edgewit"}), "Bash: cargo test -p edgewit")
        self.assertEqual(tool_summary("Edit", {"file_path": "crates/a.rs", "old_string": "x"}), "Edit: crates/a.rs")
        self.assertTrue(tool_summary("Bash", {"command": "x" * 300}).endswith("…"))
        self.assertEqual(tool_summary("TodoWrite", {}), "TodoWrite")

    def test_stream_reports_tools_and_returns_the_result(self):
        lines = ['{"type":"system","subtype":"init"}',
                 '{"type":"assistant","message":{"content":[{"type":"text","text":"hi"},'
                 '{"type":"tool_use","name":"Bash","input":{"command":"make test"}}]}}',
                 'not json',
                 '{"type":"result","result":"done","total_cost_usd":0.5}']
        seen: list[str] = []
        result = parse_stream(lines, seen.append)
        self.assertEqual(seen, ["Bash: make test"])
        self.assertEqual(result["total_cost_usd"], 0.5)


class HelperTests(unittest.TestCase):
    def test_counted_lines_skip_tests_specs_docs_and_lockfile(self):
        files = [{"filename": f, "additions": 10, "deletions": 0} for f in
                 ["crates/edgewit/src/a.rs", "crates/edgewit/src/a/tests.rs", "crates/edgewit-e2e/tests/x.rs",
                  "tasks/T-9.toml", "docs/adr/0005.md", "Cargo.lock"]]
        self.assertEqual(c.counted_lines(files), 10)

    def test_parse_block_takes_the_last_block(self):
        text = 'x\n```conductor\n{"status": "blocked"}\n```\nthen\n```conductor\n{"status": "done"}\n```\n'
        self.assertEqual(parse_block(text), {"status": "done"})

    def test_yaml_block_is_blocked_and_quoted(self):
        result = parse_block("```conductor\nstatus: done\nreason: none\n```\n")
        self.assertEqual(result["status"], "blocked")
        self.assertIn("status: done", result["details"])

    def test_missing_block_is_blocked(self):
        self.assertEqual(parse_block("all done!")["status"], "blocked")


if __name__ == "__main__":
    unittest.main()
