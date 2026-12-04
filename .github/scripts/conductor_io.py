"""Side effects for the conductor: GitHub (REST through `gh api`), git worktrees and the Claude CLI.

Everything here is thin on purpose. The pipeline logic is in conductor.py and is tested with fakes.
Human-owned (lives under .github/).
"""

from __future__ import annotations

import json
import os
import re
import shlex
import subprocess
import time
import tomllib
from dataclasses import dataclass, field
from pathlib import Path

# Only REST: it works with any token that can use the repo, and `gh` GraphQL is not always available.
CI_CHECK = "ci-ok"
CI_POLL_SECONDS = int(os.environ.get("CONDUCTOR_CI_POLL_SECONDS", "30"))
CI_TIMEOUT_SECONDS = int(os.environ.get("CONDUCTOR_CI_TIMEOUT_SECONDS", str(90 * 60)))
AGENT_TIMEOUT_SECONDS = int(os.environ.get("CONDUCTOR_AGENT_TIMEOUT_SECONDS", str(60 * 60)))
# Headless agents cannot answer permission prompts. These flags let them edit files and run shell
# commands; the role hook (.github/scripts/roles.py) still blocks everything outside the role.
# Run the conductor in a container or VM, not on a machine with secrets you care about.
DEFAULT_CLAUDE_FLAGS = "--permission-mode acceptEdits --allowedTools=Bash,WebFetch,WebSearch,Skill,Agent"
USAGE_LIMIT = re.compile(r"usage limit|rate limit|credit balance|quota|overloaded", re.IGNORECASE)
BLOCK = re.compile(r"```conductor\s*\n(.*?)```", re.DOTALL)


class OutOfTokens(Exception):
    """The Claude CLI refused to run because a usage limit was reached. Stop cleanly."""


class GitHubError(Exception):
    pass


def run(cmd: list[str], cwd: Path | None = None, stdin: str | None = None, check: bool = True) -> str:
    proc = subprocess.run(cmd, cwd=cwd, input=stdin, capture_output=True, text=True)
    if check and proc.returncode != 0:
        raise GitHubError(f"{shlex.join(cmd)} failed ({proc.returncode}): {proc.stderr.strip() or proc.stdout.strip()}")
    return proc.stdout


class GitHub:
    def __init__(self, repo: str) -> None:
        self.repo = repo

    def api(self, method: str, path: str, body: dict | None = None, paginate: bool = False):
        cmd = ["gh", "api", "-X", method, f"repos/{self.repo}/{path}", "-H", "Accept: application/vnd.github+json"]
        if paginate:
            cmd += ["--paginate", "--jq", ".[]"]
        if body is not None:
            cmd += ["--input", "-"]
        out = run(cmd, stdin=json.dumps(body) if body is not None else None)
        if paginate:
            return [json.loads(line) for line in out.splitlines() if line.strip()]
        return json.loads(out) if out.strip() else None

    # Issues
    def open_issues(self) -> list[dict]:
        items = self.api("GET", "issues?state=open&per_page=100", paginate=True)
        return [i for i in items if "pull_request" not in i]

    def issue(self, number: int) -> dict:
        return self.api("GET", f"issues/{number}")

    def create_issue(self, title: str, body: str, labels: list[str]) -> int:
        return self.api("POST", "issues", {"title": title, "body": body, "labels": labels})["number"]

    def add_labels(self, number: int, labels: list[str]) -> None:
        if labels:
            self.api("POST", f"issues/{number}/labels", {"labels": labels})

    def remove_label(self, number: int, label: str) -> None:
        try:
            self.api("DELETE", f"issues/{number}/labels/{label.replace(':', '%3A')}")
        except GitHubError as err:
            if "404" not in str(err) and "Label does not exist" not in str(err):
                raise

    def comment(self, number: int, body: str) -> None:
        self.api("POST", f"issues/{number}/comments", {"body": body})

    def close_issue(self, number: int, reason: str = "completed") -> None:
        self.api("PATCH", f"issues/{number}", {"state": "closed", "state_reason": reason})

    def ensure_label(self, name: str, color: str, description: str) -> None:
        try:
            self.api("POST", "labels", {"name": name, "color": color, "description": description})
        except GitHubError as err:
            if "already_exists" not in str(err) and "422" not in str(err):
                raise

    # Pull requests
    def find_pr(self, branch: str) -> dict | None:
        owner = self.repo.split("/")[0]
        prs = self.api("GET", f"pulls?state=open&head={owner}:{branch}")
        return prs[0] if prs else None

    def create_pr(self, branch: str, title: str, body: str) -> dict:
        return self.api("POST", "pulls", {"title": title, "head": branch, "base": "main", "body": body})

    def pr_files(self, number: int) -> list[dict]:
        return self.api("GET", f"pulls/{number}/files?per_page=100", paginate=True)

    def merge_pr(self, number: int, title: str) -> None:
        self.api("PUT", f"pulls/{number}/merge", {"merge_method": "squash", "commit_title": title})

    def close_pr(self, number: int) -> None:
        self.api("PATCH", f"pulls/{number}", {"state": "closed"})

    def delete_branch(self, branch: str) -> None:
        try:
            self.api("DELETE", f"git/refs/heads/{branch}")
        except GitHubError:
            pass  # already deleted, for example by the repository's auto-delete setting

    # CI
    def ci_state(self, sha: str) -> tuple[str, str]:
        """Return (state, detail) of the ci-ok check: success, failure, pending or missing."""
        runs = self.api("GET", f"commits/{sha}/check-runs?check_name={CI_CHECK}").get("check_runs", [])
        if not runs:
            return "missing", ""
        latest = max(runs, key=lambda r: r.get("started_at") or "")
        if latest["status"] != "completed":
            return "pending", latest.get("html_url", "")
        state = "success" if latest["conclusion"] in ("success", "skipped", "neutral") else "failure"
        return state, latest.get("html_url", "")

    def failed_checks(self, sha: str) -> str:
        runs = self.api("GET", f"commits/{sha}/check-runs?per_page=100").get("check_runs", [])
        failed = [r for r in runs if r.get("conclusion") in ("failure", "timed_out", "cancelled") and r["name"] != CI_CHECK]
        lines = [f"- {r['name']}: {r.get('html_url', '')}" for r in failed]
        return "\n".join(lines) or "- (no failing job found; see the ci-ok check)"

    def wait_ci(self, sha: str) -> tuple[str, str]:
        deadline = time.monotonic() + CI_TIMEOUT_SECONDS
        while True:
            state, detail = self.ci_state(sha)
            if state in ("success", "failure"):
                return state, detail
            if time.monotonic() > deadline:
                return "timeout", detail
            time.sleep(CI_POLL_SECONDS)


@dataclass
class Git:
    root: Path
    worktrees: Path

    def __call__(self, *args: str, cwd: Path | None = None) -> str:
        return run(["git", *args], cwd=cwd or self.root)

    def fetch(self) -> None:
        self("fetch", "--prune", "origin")

    def tasks(self) -> dict[str, dict]:
        """Every task spec on origin/main, by id."""
        out: dict[str, dict] = {}
        for path in self("ls-tree", "--name-only", "origin/main", "tasks/").split():
            name = Path(path).name
            if name.startswith("T-") and name.endswith(".toml"):
                spec = tomllib.loads(self("show", f"origin/main:{path}"))
                spec["path"] = path
                out[spec.get("id", name[:-5])] = spec
        return out

    def worktree(self, branch: str, existing: bool) -> Path:
        path = self.worktrees / branch.replace("/", "-")
        if path.exists():
            self("worktree", "remove", "--force", str(path))
        start = f"origin/{branch}" if existing else "origin/main"
        self("worktree", "add", "-B", branch, str(path), start)
        return path

    def remove_worktree(self, path: Path) -> None:
        run(["git", "worktree", "remove", "--force", str(path)], cwd=self.root, check=False)

    def head(self, path: Path) -> str:
        return self("rev-parse", "HEAD", cwd=path).strip()

    def version(self, toml_text: str) -> str:
        return tomllib.loads(toml_text).get("workspace", {}).get("package", {}).get("version", "")

    def version_bumped(self, path: Path) -> bool:
        """True if the worktree's workspace version differs from origin/main's."""
        return self.version((path / "Cargo.toml").read_text()) != self.version(self("show", "origin/main:Cargo.toml"))

    def push(self, path: Path, branch: str) -> None:
        self("push", "-u", "origin", branch, cwd=path)


@dataclass
class AgentResult:
    block: dict
    cost_usd: float
    text: str


@dataclass
class Claude:
    log_dir: Path
    flags: list[str] = field(default_factory=lambda: shlex.split(os.environ.get("CONDUCTOR_CLAUDE_FLAGS", DEFAULT_CLAUDE_FLAGS)))

    def __call__(self, role: str, prompt: str, cwd: Path) -> AgentResult:
        cmd = ["claude", "--agent", role, "--output-format", "json", *self.flags, "-p", f"[conductor] {prompt}"]
        try:
            proc = subprocess.run(cmd, cwd=cwd, capture_output=True, text=True, timeout=AGENT_TIMEOUT_SECONDS)
        except subprocess.TimeoutExpired:
            return AgentResult({"status": "blocked", "reason": "env-or-infra", "details": f"{role} timed out"}, 0.0, "")
        self.log_dir.mkdir(parents=True, exist_ok=True)
        stamp = time.strftime("%Y%m%d-%H%M%S")
        (self.log_dir / f"{stamp}-{role}.json").write_text(proc.stdout or proc.stderr)
        try:
            data = json.loads(proc.stdout)
        except json.JSONDecodeError:
            if USAGE_LIMIT.search(proc.stdout + proc.stderr):
                raise OutOfTokens(proc.stderr.strip() or proc.stdout.strip()) from None
            details = (proc.stderr or proc.stdout).strip()[-2000:]
            return AgentResult({"status": "blocked", "reason": "env-or-infra", "details": details}, 0.0, "")
        text = data.get("result", "") or ""
        if data.get("is_error") and USAGE_LIMIT.search(text):
            raise OutOfTokens(text)
        return AgentResult(parse_block(text), float(data.get("total_cost_usd") or 0.0), text)


def parse_block(text: str) -> dict:
    """The last ```conductor block of an agent's final message, or a blocked result if there is none."""
    blocks = BLOCK.findall(text)
    if not blocks:
        return {"status": "blocked", "reason": "env-or-infra", "details": "the agent ended without a ```conductor block"}
    try:
        block = json.loads(blocks[-1])
    except json.JSONDecodeError as err:
        return {"status": "blocked", "reason": "env-or-infra", "details": f"unreadable ```conductor block: {err}"}
    if not isinstance(block, dict):
        return {"status": "blocked", "reason": "env-or-infra", "details": "the ```conductor block is not a JSON object"}
    return block
