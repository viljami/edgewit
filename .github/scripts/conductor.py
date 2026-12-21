#!/usr/bin/env python3
"""The conductor: runs the agent pipeline over GitHub issues until the queue is empty, the budget is
spent, or everything left needs a human. See docs/workflow.md ("The conductor").

Usage:
  conductor.py run [--max-items N] [--max-usd X]   work the queue
  conductor.py status                              show the queue and the next action (read-only)
  conductor.py setup [--done T-002 ...]            one time: labels, digest issue, issues for existing tasks
  conductor.py merged PR                           mark the issues a merged PR closes as done (run by CI)

State lives in issue labels; specs live in tasks/T-*.toml (`issue = N` links the two).
Only the conductor changes labels and merges (and CI, through `merged`, after any merge). Agents may only open inbox issues.
Human-owned (lives under .github/).
"""

from __future__ import annotations

import argparse
import fnmatch
import os
import re
import shutil
import signal
import sys
import time
from dataclasses import dataclass, field
from pathlib import Path

import conductor_io
import red_gate
from conductor_io import Claude, Git, GitHub, GitHubError, OutOfTokens, StopNow, log

ROOT = Path(__file__).resolve().parents[2]
READY, SPLIT, PROGRESS, HUMAN, EPIC = "state:ready", "state:needs-split", "state:in-progress", "state:needs-human", "state:epic"
STATES = [READY, SPLIT, PROGRESS, HUMAN, EPIC]
PRIORITIES = ["p0", "p1", "p2"]
HIGH_RISK, CLARIFIED, DIGEST = "high-risk", "po-clarified", "conductor-digest"
LABELS = {
    READY: ("0e8a16", "Spec is on main and small enough: the conductor may build it"),
    SPLIT: ("fbca04", "Prioritized but too big: the lead dev splits it"),
    PROGRESS: ("1d76db", "The conductor is working on it"),
    HUMAN: ("d93f0b", "Waiting for a human. Answer, then remove this label to send it back to triage"),
    EPIC: ("5319e7", "Split into subtasks; closes when they are all done"),
    "p0": ("b60205", "Do first"), "p1": ("d93f0b", "Normal"), "p2": ("c5def5", "When idle"),
    HIGH_RISK: ("000000", "Never auto-merged: needs a human approval"),
    CLARIFIED: ("bfdadc", "The product owner already tried to clarify this once"),
    DIGEST: ("ededed", "The conductor posts a run summary here"),
}
MAX_CHANGE_ROUNDS = int(os.environ.get("CONDUCTOR_MAX_CHANGE_ROUNDS", "2"))
MAX_DIFF_LINES = int(os.environ.get("CONDUCTOR_MAX_DIFF_LINES", "300"))
# How often the test writer may retry after a failed red check before the item goes to the human.
RED_RETRIES = int(os.environ.get("CONDUCTOR_RED_RETRIES", "1"))
# Lines that do not count towards the size tripwire: tests, specs, docs and the lockfile.
NOT_COUNTED = ["*/tests/*", "*/tests.rs", "crates/edgewit-e2e/*", "crates/edgewit-testkit-*", "*.snap", "*/snapshots/*", "tasks/*", "docs/*", "Cargo.lock"]
FLOWS = {"feature": ["test-writer", "builder"], "refactor": ["builder"], "tests": ["test-writer"], "docs": ["lead-dev"]}
# GitHub's closing keywords: "Closes #12", "fixes #12", "Resolved: #12". Same-repository references only.
CLOSING_REF = re.compile(r"\b(?:close[sd]?|fix(?:e[sd])?|resolve[sd]?):?\s+#(\d+)\b", re.IGNORECASE)
PROTOCOL = ("End your final message with the ```conductor block described in docs/workflow.md (Conductor protocol). "
            'Its body is one JSON object, e.g. {"status": "done"}; never YAML or `key: value` lines.')


class Blocked(Exception):
    def __init__(self, role: str, reason: str, details: str) -> None:
        super().__init__(f"{role}: {reason}: {details}")
        self.role, self.reason, self.details = role, reason, details


@dataclass
class Budget:
    max_items: int
    max_usd: float
    items: int = 0
    spent: float = 0.0
    item_costs: list[float] = field(default_factory=list)

    def reserve(self) -> float:
        """What one more item will probably cost: the most expensive item so far, or 5 USD."""
        return max(self.item_costs, default=5.0)

    def why_stop(self) -> str | None:
        if self.items >= self.max_items:
            return f"item limit reached ({self.max_items})"
        if self.spent + self.reserve() > self.max_usd:
            return f"budget nearly spent ({self.spent:.2f} of {self.max_usd:.2f} USD)"
        return None


def labels_of(issue: dict) -> set[str]:
    return {label["name"] for label in issue.get("labels", [])}


def priority_rank(issue: dict) -> tuple[int, int]:
    names = labels_of(issue)
    rank = next((i for i, p in enumerate(PRIORITIES) if p in names), len(PRIORITIES))
    return rank, issue["number"]


def counted_lines(files: list[dict]) -> int:
    return sum(f["additions"] + f["deletions"] for f in files
               if not any(fnmatch.fnmatchcase(f["filename"], p) for p in NOT_COUNTED))


def linked_issues(text: str) -> list[int]:
    """The issues a PR body closes, in order, each once."""
    return list(dict.fromkeys(int(n) for n in CLOSING_REF.findall(text or "")))


def task_for_issue(tasks: dict[str, dict], number: int) -> dict | None:
    return next((t for t in tasks.values() if t.get("issue") == number), None)


def deps_done(task: dict, tasks: dict[str, dict], open_numbers: set[int]) -> bool:
    for dep in task.get("depends_on", []):
        spec = tasks.get(dep)
        if spec is None:
            return False
        if spec.get("issue"):
            if spec["issue"] in open_numbers:
                return False
        elif spec.get("status") != "done":
            return False
    return True


class Conductor:
    def __init__(self, gh: GitHub, git: Git, agent: Claude, budget: Budget, human: str,
                 red_check=red_gate.check) -> None:
        self.gh, self.git, self.agent, self.budget, self.human = gh, git, agent, budget, human
        self.red_check = red_check
        self.events: list[str] = []
        self.triaged: set[int] = set()
        self.stop_requested = False
        self.current: str | None = None  # what is running now, for the digest if it is cut short
        self.current_issue: int | None = None

    def request_stop(self, signum: int, _frame: object) -> None:
        """Ctrl-C or SIGTERM. First time: stop after the current item. Second time: stop now."""
        if not self.stop_requested:
            self.stop_requested = True
            log("stop requested: finishing the current item, then stopping. Ctrl-C again to stop now.")
            return
        signal.signal(signal.SIGINT, signal.default_int_handler)  # a third Ctrl-C exits at once
        signal.signal(signal.SIGTERM, signal.SIG_DFL)
        raise StopNow(signal.Signals(signum).name)

    # ---- the loop -------------------------------------------------------------------------
    def run(self) -> str:
        reason = "queue empty"
        try:
            self.recover_stale()
            while True:
                self.git.fetch()
                if self.stop_requested:
                    reason = "stopped by you, between items"
                    break
                if stop := self.budget.why_stop():
                    reason = stop
                    break
                issues = self.gh.open_issues()
                tasks = self.git.tasks()
                self.log_queue(issues, tasks)
                # Planning before building: what triage or a `too-big` stop sends to the lead dev is split
                # right away, so its subtasks compete for the next build by priority with the rest.
                if inbox := [i for i in self.inbox(issues) if i["number"] not in self.triaged]:
                    self.triage(inbox)
                elif split := self.next_split(issues):
                    self.split(split, tasks)
                elif item := self.next_ready(issues, tasks):
                    self.build(*item)
                else:
                    break
        except OutOfTokens as err:
            reason = f"usage limit reached: {err}"
            self.note("⏸️ the current item stopped mid-way; the next run resumes it")
        except GitHubError as err:
            reason = f"stopped on a GitHub error: {err}"
        except StopNow:
            reason = "stopped by you, mid-item"
            self.cut_short()
        log(f"stopping: {reason}")
        self.digest = self.post_digest(reason)
        return reason

    def cut_short(self) -> None:
        """Report what a stop-now interrupted, and send an interrupted build straight back to ready."""
        if self.current_issue is not None:
            self.set_state(self.current_issue, READY)
            self.note(f"⏸️ {self.current} stopped mid-way; back to ready, the next run resumes its PR"
                      " (unpushed commits are lost)")
        elif self.current is not None:
            self.note(f"⏸️ {self.current} stopped mid-way: close its open `plan/…` PR, if any, and check for"
                      " unlabeled issues it created just now (the next run triages them)")

    def log_queue(self, issues: list[dict], tasks: dict[str, dict]) -> None:
        open_numbers = {i["number"] for i in issues}
        ready = [i for i in issues if READY in labels_of(i)]
        waiting = sum(1 for i in ready if (t := task_for_issue(tasks, i["number"])) and not deps_done(t, tasks, open_numbers))
        split, human = (sum(1 for i in issues if label in labels_of(i)) for label in (SPLIT, HUMAN))
        log(f"queue: inbox {len(self.inbox(issues))}, ready {len(ready)} ({waiting} waiting on dependencies), "
            f"needs-split {split}, needs-human {human} | items {self.budget.items}/{self.budget.max_items}, "
            f"spent {self.budget.spent:.2f}/{self.budget.max_usd:.2f} USD")

    def recover_stale(self) -> None:
        """An in-progress issue at startup was interrupted. Send it back to ready; build() resumes its PR."""
        for issue in self.gh.open_issues():
            if PROGRESS in labels_of(issue):
                log(f"resuming #{issue['number']}, interrupted in an earlier run")
                self.gh.remove_label(issue["number"], PROGRESS)
                self.gh.add_labels(issue["number"], [READY])

    def inbox(self, issues: list[dict]) -> list[dict]:
        return [i for i in issues if not labels_of(i) & (set(STATES) | {DIGEST})]

    def next_ready(self, issues: list[dict], tasks: dict[str, dict]) -> tuple[dict, dict] | None:
        open_numbers = {i["number"] for i in issues}
        for issue in sorted((i for i in issues if READY in labels_of(i)), key=priority_rank):
            task = task_for_issue(tasks, issue["number"])
            if task is None:
                self.escalate(issue["number"], f"is labeled `{READY}` but no `tasks/*.toml` on main has `issue = {issue['number']}`.")
                continue
            if deps_done(task, tasks, open_numbers):
                return issue, task
        return None

    def next_split(self, issues: list[dict]) -> dict | None:
        candidates = sorted((i for i in issues if SPLIT in labels_of(i)), key=priority_rank)
        return candidates[0] if candidates else None

    # ---- build one task -------------------------------------------------------------------
    def build(self, issue: dict, task: dict) -> None:
        number, tid = issue["number"], task["id"]
        branch = f"task/{tid}"
        log(f"build #{number} {tid} ({task.get('kind', 'feature')}): {task.get('title', '')}")
        self.current, self.current_issue = f"#{number} {tid}", number
        self.set_state(number, PROGRESS)
        pr = self.gh.find_pr(branch)
        worktree = self.git.worktree(branch, existing=pr is not None)
        start_spent = self.budget.spent
        try:
            steps = [] if pr else FLOWS.get(task.get("kind", "feature"), FLOWS["feature"])
            requests: list[dict] = []
            round_no = 1
            while True:
                for role in steps:
                    base = self.git.head(worktree)
                    self.step(role, task, pr, round_no, requests, worktree)
                    report = ""
                    if role == "test-writer" and "builder" in steps:
                        report = self.red(task, pr, round_no, worktree, base)
                    if self.git.head(worktree) != self.git("rev-parse", "origin/main").strip():
                        self.git.push(worktree, branch)
                        if pr is None:
                            pr = self.gh.create_pr(branch, f"{tid}: {task.get('title', '')}",
                                                   f"Closes #{number}\n\nSpec: `{task['path']}`\n\nOpened by the conductor.")
                            log(f"  PR opened: {pr['html_url']}")
                    if report and pr:
                        self.gh.comment(pr["number"], report)
                if pr is None:
                    raise Blocked(steps[-1] if steps else "conductor", "env-or-infra", "no commits, so there is no PR")
                flow = FLOWS.get(task.get("kind", "feature"), FLOWS["feature"])
                self.wait_green(task, pr, round_no, worktree, branch, last_role=(steps or flow)[-1])
                verdict = self.review(task, pr, round_no, worktree)
                log(f"  review {round_no}: {verdict['verdict']}" + "".join(
                    f"\n      - ({r.get('owner')}) {r.get('item')}" for r in verdict.get("changes", [])))
                if verdict["verdict"] == "merge" and "builder" in flow and self.git.version_bumped(worktree):
                    verdict = {"verdict": "changes", "changes": [{"owner": "builder", "item":
                               "Revert the workspace version in Cargo.toml and Cargo.lock to main's: it is bumped "
                               "on main after the merge (\"Version\" in builder.md)."}]}
                if verdict["verdict"] == "merge":
                    self.merge(issue, task, pr, high_risk=bool(verdict.get("high_risk")))
                    return
                if verdict["verdict"] != "changes":
                    self.escalate(number, f"the reviewer asks for a human on {pr['html_url']}: {verdict.get('details', '')}")
                    return
                requests = verdict.get("changes", [])
                round_no += 1
                if round_no > MAX_CHANGE_ROUNDS + 1:
                    self.escalate(number, f"**can not finish**: {MAX_CHANGE_ROUNDS} change rounds were not enough on {pr['html_url']}.\n\n"
                                  + "\n".join(f"- ({r.get('owner')}) {r.get('item')}" for r in requests))
                    return
                steps = self.round_steps(task, requests)
        except Blocked as blocked:
            self.route_blocked(issue, pr, blocked)
        finally:
            if not isinstance(sys.exc_info()[1], StopNow):  # keep it for cut_short()
                self.current = self.current_issue = None
            self.git.remove_worktree(worktree)
            self.budget.items += 1
            self.budget.item_costs.append(self.budget.spent - start_spent)

    def round_steps(self, task: dict, requests: list[dict]) -> list[str]:
        owners = {r.get("owner") for r in requests}
        flow = FLOWS.get(task.get("kind", "feature"), FLOWS["feature"])
        if "test-writer" in owners and "test-writer" in flow:
            return flow  # new tests, then (for features) the builder makes them pass
        return [r for r in flow if r != "test-writer"] or flow

    def red(self, task: dict, pr: dict | None, round_no: int, cwd: Path, base: str) -> str:
        """Red check after a test-writer step; returns the report for the PR.

        Round 1 is enforced: the test writer retries, then the item goes to the human. In later rounds the
        reviewer may ask for gap tests, which pass by design, so the report only informs the reviewer.
        """
        for attempt in range(RED_RETRIES + 1):
            if self.git.head(cwd) == base:
                return ""
            problems, table = self.red_check(cwd, base, task)
            head = f"Red check at {self.git.head(cwd)[:8]}, round {round_no}"
            if not problems:
                log("  red check: ok")
                return f"✅ {head}: every new test behaves as required before the implementation.\n\n{table}"
            details = "\n".join(f"- {p}" for p in problems)
            log(f"  red check: {len(problems)} problem(s)")
            if round_no > 1:
                return f"ℹ️ {head} (not enforced after round 1; reviewer: check that bug tests fail):\n{details}\n\n{table}"
            if attempt < RED_RETRIES:
                self.step("test-writer", task, pr, round_no, [], cwd, red_failure=f"{details}\n\n{table}")
        raise Blocked("test-writer", "test-suspect", f"The red check still fails after {RED_RETRIES} retries:\n{details}\n\n{table}")

    def step(self, role: str, task: dict, pr: dict | None, round_no: int, requests: list[dict], cwd: Path,
             ci_failure: str = "", red_failure: str = "") -> None:
        spec = task["path"]
        where = f"PR #{pr['number']}" if pr else f"branch task/{task['id']} (no PR yet)"
        if ci_failure:
            prompt = f"CI failed on {where} for `{spec}`. Failing jobs:\n{ci_failure}\nFix it."
        elif red_failure:
            prompt = (f"The red check failed on {where} for `{spec}`. Against the code before this task, every new test "
                      f"must fail, except tests of criteria marked `already_holds = true`, which must pass:\n{red_failure}\n"
                      "Make each test check its criterion so it fails for the right reason. If a criterion's behavior "
                      "exists already and the task does not mark it `already_holds`, stop with `status: blocked`, "
                      "reason `spec-ambiguous`, naming the criterion and the evidence.")
        elif round_no == 1:
            verb = {"test-writer": "RED for", "builder": "Build", "lead-dev": "Write the docs for"}[role]
            prompt = f"{verb} `{spec}` on {where}."
        else:
            mine = [r["item"] for r in requests if r.get("owner") == role] or ["Make the new tests pass."]
            prompt = f"Round {round_no} on {where} for `{spec}`. Reviewer requests for you:\n" + "\n".join(f"- {m}" for m in mine)
        prompt += "\nThe branch is checked out here. Commit locally; the conductor pushes and opens the PR. " + PROTOCOL
        log(f"  round {round_no}: {role}" + (" fixes red CI" if ci_failure else " fixes the red check" if red_failure else ""))
        block = self.call(role, prompt, cwd)
        if block.get("status") != "done":
            raise Blocked(role, block.get("reason", "env-or-infra"), block.get("details", ""))

    def wait_green(self, task: dict, pr: dict, round_no: int, cwd: Path, branch: str, last_role: str) -> None:
        tries = int(task.get("budget", {}).get("max_builder_iterations", 3))
        for _ in range(tries + 1):
            state, url = self.gh.wait_ci(self.git.head(cwd))
            if state == "success":
                return
            if state != "failure" or tries == 0:
                break
            tries -= 1
            self.step(last_role, task, pr, round_no, [], cwd, ci_failure=f"{url}\n{self.gh.failed_checks(self.git.head(cwd))}")
            self.git.push(cwd, branch)
        reason = "budget-exhausted" if state == "failure" else "env-or-infra"
        raise Blocked(last_role, reason, f"CI is `{state}` on {pr['html_url']}")

    def review(self, task: dict, pr: dict, round_no: int, cwd: Path) -> dict:
        prompt = (f"Review PR #{pr['number']} for `{task['path']}`. This is review {round_no} of at most "
                  f"{MAX_CHANGE_ROUNDS + 1}. CI (`ci-ok`) is green. " + PROTOCOL)
        block = self.call("reviewer", prompt, cwd)
        if block.get("status") != "done" or block.get("verdict") not in ("merge", "changes", "human"):
            return {"verdict": "human", "details": block.get("details", "no verdict")}
        return block

    def merge(self, issue: dict, task: dict, pr: dict, high_risk: bool) -> None:
        number = issue["number"]
        lines = counted_lines(self.gh.pr_files(pr["number"]))
        if high_risk or HIGH_RISK in labels_of(issue):
            self.escalate(number, f"{pr['html_url']} is reviewed and green, but high-risk: please approve and merge it.")
            return
        if lines > MAX_DIFF_LINES:
            self.escalate(number, f"{pr['html_url']} is reviewed and green, but changes {lines} non-test lines "
                                  f"(tripwire {MAX_DIFF_LINES}). Merge it, or send it back for a split.")
            return
        try:
            self.gh.merge_pr(pr["number"], f"{task['id']}: {task.get('title', '')} (#{pr['number']})")
        except GitHubError as err:
            self.escalate(number, f"{pr['html_url']} is reviewed and green, but GitHub refused the merge: {err}")
            return
        self.gh.delete_branch(f"task/{task['id']}")
        self.note(f"✅ merged {pr['html_url']} ({task['id']}, {lines} lines)")
        self.finish(number)

    def finish(self, number: int) -> None:
        """Mark issue `number` done after its PR merged: no state label, closed, and its epic closed when it was
        the last open subtask. Safe to repeat: CI runs it after every merge, the conductor's own merges included."""
        self.set_state(number, None)
        if self.gh.issue(number).get("state") == "open":
            self.gh.close_issue(number)
        self.git.fetch()
        tasks = self.git.tasks()
        task = task_for_issue(tasks, number)
        parent = tasks.get(task.get("parent", "")) if task else None
        if not parent or not parent.get("issue"):
            return
        open_numbers = {i["number"] for i in self.gh.open_issues()}
        siblings = [t for t in tasks.values() if t.get("parent") == task["parent"]]
        if parent["issue"] in open_numbers and all(t.get("issue") not in open_numbers for t in siblings):
            self.set_state(parent["issue"], None)
            self.gh.comment(parent["issue"], "All subtasks are merged. Closing the epic.")
            self.gh.close_issue(parent["issue"])
            self.note(f"✅ closed epic #{parent['issue']}")

    def route_blocked(self, issue: dict, pr: dict | None, blocked: Blocked) -> None:
        number = issue["number"]
        if blocked.reason == "too-big":
            self.drop_pr(pr, "The task is too big; the lead dev splits it.")
            self.set_state(number, SPLIT)
            self.gh.comment(number, f"The {blocked.role} found this too big:\n\n{blocked.details}\n\nSent to the lead dev to split.")
            self.note(f"✂️ #{number} too big, sent to the lead dev")
        elif blocked.reason == "spec-ambiguous" and CLARIFIED not in labels_of(issue):
            self.drop_pr(pr, "The spec is unclear; the product owner clarifies it.")
            self.set_state(number, None)
            self.gh.add_labels(number, [CLARIFIED])
            self.gh.comment(number, f"The {blocked.role} found the spec unclear:\n\n{blocked.details}\n\nBack to triage.")
            self.note(f"❓ #{number} unclear, back to triage")
        else:
            where = f" on {pr['html_url']}" if pr else ""
            self.escalate(number, f"**can not finish**{where}. The {blocked.role} stopped with `{blocked.reason}`:\n\n{blocked.details}")

    def drop_pr(self, pr: dict | None, why: str) -> None:
        if pr:
            self.gh.comment(pr["number"], why)
            self.gh.close_pr(pr["number"])
            self.gh.delete_branch(pr["head"]["ref"])

    # ---- planning: product owner and lead dev ----------------------------------------------
    def triage(self, inbox: list[dict]) -> None:
        numbers = [i["number"] for i in inbox]
        self.triaged.update(numbers)
        refs = ", ".join(f"#{n}" for n in numbers)
        log(f"triage {refs}")
        block, merged = self.plan("product-owner", f"triage-{numbers[0]}", f"Plan: triage {refs}",
                                  f"Triage inbox issues {refs} (mode: triage). " + PROTOCOL)
        if block is None:
            return
        tasks = self.git.tasks()
        for decision in block.get("decisions", []):
            number, action = decision.get("issue"), decision.get("action")
            if number not in numbers:
                continue
            note = decision.get("note", "")
            prio = decision.get("priority") if decision.get("priority") in PRIORITIES else "p1"
            if action in ("ready", "needs-split"):
                if not merged or task_for_issue(tasks, number) is None:
                    self.escalate(number, f"the product owner decided `{action}`, but no spec for it reached main. {note}")
                    continue
                self.set_state(number, READY if action == "ready" else SPLIT)
                self.gh.add_labels(number, [prio])
                self.note(f"📋 #{number} → {action} ({prio})")
            elif action == "close":
                self.gh.comment(number, f"Closed by the product owner: {note}")
                self.gh.close_issue(number, "not_planned")
                self.note(f"🗑️ #{number} closed: {note}")
            else:
                self.escalate(number, f"the product owner needs you: {note}")

    def split(self, issue: dict, tasks: dict[str, dict]) -> None:
        number = issue["number"]
        task = task_for_issue(tasks, number)
        if task is None:
            self.escalate(number, f"is labeled `{SPLIT}` but has no spec on main.")
            return
        prio = next((p for p in PRIORITIES if p in labels_of(issue)), "p1")
        log(f"split #{number} {task['id']}: {task.get('title', '')}")
        block, merged = self.plan("lead-dev", f"split-{task['id']}", f"Plan: split {task['id']}",
                                  f"Split `{task['path']}` (issue #{number}). " + PROTOCOL, number)
        if block is None:
            return
        subtasks = [n for n in block.get("subtasks", []) if isinstance(n, int)]
        if not subtasks:
            self.set_state(number, READY)
            self.note(f"📋 #{number} is small enough as it is → ready")
            return
        if not merged:
            self.escalate(number, "the lead dev split it, but the plan PR did not merge.")
            return
        for sub in subtasks:
            self.set_state(sub, READY)
            self.gh.add_labels(sub, [prio])
        self.set_state(number, EPIC)
        self.note(f"✂️ #{number} split into " + ", ".join(f"#{n}" for n in subtasks))

    def plan(self, role: str, slug: str, title: str, prompt: str, issue: int | None = None) -> tuple[dict | None, bool]:
        """Run a planning role on its own branch; merge its tasks/docs PR when CI is green.

        Returns (block, merged). block is None when the role stopped; that is already escalated.
        """
        branch = f"plan/{slug}-{time.strftime('%Y%m%d%H%M%S')}"
        worktree = self.git.worktree(branch, existing=False)
        self.current = f"planning step `{title}`"
        try:
            block = self.call(role, prompt, worktree)
            if block.get("status") != "done":
                message = f"the {role} stopped with `{block.get('reason')}`: {block.get('details', '')}"
                if issue:
                    self.escalate(issue, message)
                else:
                    self.note(f"🙋 {title}: {message}")
                return None, False
            if self.git.head(worktree) == self.git("rev-parse", "origin/main").strip():
                return block, True  # nothing to commit, for example only closes
            self.git.push(worktree, branch)
            pr = self.gh.create_pr(branch, title, "Planning change by the conductor: task specs and docs only.")
            log(f"  planning PR opened: {pr['html_url']}")
            state, _ = self.gh.wait_ci(self.git.head(worktree))
            if state != "success":
                self.gh.comment(pr["number"], f"@{self.human} CI is `{state}` on this planning PR; left open for you.")
                self.note(f"⚠️ planning PR {pr['html_url']} not green")
                return block, False
            try:
                self.gh.merge_pr(pr["number"], f"{title} (#{pr['number']})")
            except GitHubError as err:
                self.gh.comment(pr["number"], f"@{self.human} GitHub refused the merge: {err}")
                return block, False
            self.gh.delete_branch(branch)
            self.git.fetch()
            return block, True
        finally:
            if not isinstance(sys.exc_info()[1], StopNow):
                self.current = None
            self.git.remove_worktree(worktree)

    # ---- helpers ------------------------------------------------------------------------
    def call(self, role: str, prompt: str, cwd: Path) -> dict:
        if dropped := self.git.clean(cwd):
            shown = ", ".join(dropped[:5]) + (f" and {len(dropped) - 5} more" if len(dropped) > 5 else "")
            log(f"  dropped uncommitted files left in the worktree: {shown}")
        start = time.monotonic()
        result = self.agent(role, prompt, cwd)
        self.budget.spent += result.cost_usd
        block = result.block
        outcome = block.get("status", "?") + (f" ({block.get('reason')})" if block.get("status") == "blocked" else "")
        log(f"  {role}: {outcome} in {int(time.monotonic() - start) // 60} min, {result.cost_usd:.2f} USD")
        return block

    def note(self, event: str) -> None:
        """Something the digest reports; also shown as it happens."""
        self.events.append(event)
        log(f"  {event}")

    def set_state(self, number: int, state: str | None) -> None:
        for other in STATES:
            if other != state:
                self.gh.remove_label(number, other)
        if state:
            self.gh.add_labels(number, [state])

    def escalate(self, number: int, message: str) -> None:
        self.set_state(number, HUMAN)
        self.gh.comment(number, f"@{self.human} {message}\n\nWhen it is resolved, remove `{HUMAN}` to send it back to triage.")
        self.note(f"🙋 #{number} needs you")

    def digest_issue(self) -> int:
        found = [i for i in self.gh.open_issues() if DIGEST in labels_of(i)]
        if found:
            return found[0]["number"]
        return self.gh.create_issue("Conductor digest", "The conductor posts a summary of every run here.", [DIGEST])

    def post_digest(self, reason: str) -> str:
        lines = self.events or ["Nothing to do."]
        body = (f"@{self.human} conductor run finished: **{reason}**. "
                f"Spent {self.budget.spent:.2f} USD on {self.budget.items} item(s).\n\n" + "\n".join(f"- {e}" for e in lines)
                + "\n\nWhat next? Open issues for new work, or answer the `state:needs-human` ones.")
        self.gh.comment(self.digest_issue(), body)
        return body


# ---- commands -------------------------------------------------------------------------
def human_from_codeowners() -> str:
    for line in (ROOT / ".github" / "CODEOWNERS").read_text().splitlines():
        if line.startswith("*") and "@" in line:
            return line.split("@", 1)[1].split()[0]
    return "viljami"


def repo_slug(git: Git) -> str:
    url = git("remote", "get-url", "origin").strip()
    match = re.search(r"github\.com[:/](.+?)(?:\.git)?$", url)
    if not match:
        sys.exit(f"cannot read owner/repo from origin URL {url}")
    return match.group(1)


def status(conductor: Conductor) -> None:
    conductor.git.fetch()
    issues, tasks = conductor.gh.open_issues(), conductor.git.tasks()
    for title, state in [("Inbox", None), ("Ready", READY), ("Needs split", SPLIT), ("In progress", PROGRESS),
                         ("Needs human", HUMAN), ("Epics", EPIC)]:
        group = conductor.inbox(issues) if state is None else [i for i in issues if state in labels_of(i)]
        print(f"{title} ({len(group)})")
        for i in sorted(group, key=priority_rank):
            task = task_for_issue(tasks, i["number"])
            print(f"  #{i['number']} {i['title']}" + (f"  [{task['path']}]" if task else ""))
    if conductor.inbox(issues):
        upcoming = "triage the inbox"
    elif split := conductor.next_split(issues):
        upcoming = f"split #{split['number']}"
    elif item := conductor.next_ready(issues, tasks):
        upcoming = f"build #{item[0]['number']}"
    else:
        upcoming = "nothing; ask the human"
    print("Next:", upcoming)


def setup(conductor: Conductor, done: list[str]) -> None:
    gh, git = conductor.gh, conductor.git
    for name, (color, description) in LABELS.items():
        gh.ensure_label(name, color, description)
    conductor.digest_issue()
    git.fetch()
    tasks = git.tasks()
    parents = {t.get("parent") for t in tasks.values()}
    todo = [t for t in tasks.values() if not t.get("issue")]
    if not todo:
        print("Labels and digest issue are in place; every task already has an issue.")
        return
    branch = f"plan/migrate-{time.strftime('%Y%m%d%H%M%S')}"
    worktree = git.worktree(branch, existing=False)
    try:
        for task in sorted(todo, key=lambda t: t["id"]):
            is_done = task["id"] in done or task.get("status") == "done"
            state = EPIC if task["id"] in parents else SPLIT if task.get("status") == "needs-split" else READY
            number = gh.create_issue(f"{task['id']}: {task.get('title', '')}", f"Spec: `{task['path']}`",
                                     [] if is_done else [state, "p1"])
            if is_done:
                gh.close_issue(number)
            path = worktree / task["path"]
            text = re.sub(r'^status = .*\n', "", path.read_text(), flags=re.MULTILINE)
            path.write_text(re.sub(r'^(id = .*\n)', rf'\1issue = {number}\n', text, count=1, flags=re.MULTILINE))
            print(f"{task['id']} → #{number}" + (" (closed)" if is_done else f" ({state})"))
        git("commit", "-am", "Link task specs to their GitHub issues\n\nState now lives in issue labels.", cwd=worktree)
        git.push(worktree, branch)
        pr = gh.create_pr(branch, "Link task specs to their GitHub issues", "Made by `conductor.py setup`.")
        print(f"Merge {pr['html_url']} before the first `conductor.py run`.")
    finally:
        git.remove_worktree(worktree)


def merged(conductor: Conductor, number: int) -> None:
    """After PR `number` merged, by the conductor or by hand: mark each issue it closes as done."""
    pr = conductor.gh.pr(number)
    if not pr.get("merged_at"):
        print(f"PR #{number} is not merged; nothing to do.")
        return
    issues = linked_issues(pr.get("body") or "")
    for issue in issues:
        conductor.finish(issue)
        print(f"#{issue} done")
    if not issues:
        print(f"PR #{number} closes no issue.")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="command", required=True)
    run_cmd = sub.add_parser("run")
    run_cmd.add_argument("--max-items", type=int, default=int(os.environ.get("CONDUCTOR_MAX_ITEMS", "5")))
    run_cmd.add_argument("--max-usd", type=float, default=float(os.environ.get("CONDUCTOR_MAX_USD", "50")))
    sub.add_parser("status")
    setup_cmd = sub.add_parser("setup")
    setup_cmd.add_argument("--done", nargs="*", default=[], help="task ids that are already merged")
    merged_cmd = sub.add_parser("merged")
    merged_cmd.add_argument("pr", type=int, help="number of the merged pull request")
    args = parser.parse_args()

    home = Path(os.environ.get("CONDUCTOR_HOME", ROOT.parent / f"{ROOT.name}-conductor"))
    conductor_io.LOG_FILE = home / "logs" / "conductor.log"
    git = Git(ROOT, home / "worktrees")
    budget = Budget(getattr(args, "max_items", 0), getattr(args, "max_usd", 0.0))
    lean_ctx = conductor_io.lean_ctx_enabled(os.environ.get("CONDUCTOR_LEAN_CTX", "auto"), shutil.which("lean-ctx"))
    agent = Claude(home / "logs", lean_ctx=lean_ctx)
    conductor = Conductor(GitHub(repo_slug(git)), git, agent, budget, human_from_codeowners())
    if args.command == "run":
        log("lean-ctx: on, agents' shell output is compressed" if lean_ctx
            else "lean-ctx: off (install it to compress agents' shell output, see docs/workflow.md)")
        signal.signal(signal.SIGINT, conductor.request_stop)
        signal.signal(signal.SIGTERM, conductor.request_stop)
        conductor.run()
        print(conductor.digest)
    elif args.command == "status":
        status(conductor)
    elif args.command == "merged":
        merged(conductor, args.pr)
    else:
        setup(conductor, args.done)


if __name__ == "__main__":
    main()
