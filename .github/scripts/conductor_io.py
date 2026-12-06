"""Side effects for the conductor: GitHub (REST through `gh api`), git worktrees and the Claude CLI.

Everything here is thin on purpose. The pipeline logic is in conductor.py and is tested with fakes.
Human-owned (lives under .github/).
"""

from __future__ import annotations

import json
import os
import re
import shlex
import signal
import subprocess
import sys
import threading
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
# Roles share artifacts, never context. Claude Code's auto memory keeps notes per working folder, and
# every role and round of a task runs in the same worktree folder, so it must be off for agents.
AGENT_ENV = {"CLAUDE_CODE_DISABLE_AUTO_MEMORY": "1"}
# lean-ctx compresses what agents' shell commands print (cargo, clippy, git, gh, docker), the bulk of
# their tokens. The agents' Bash hook (.github/scripts/lean-ctx-hook.sh) hands each command to
# `lean-ctx hook rewrite` only when this switch is set, so interactive role sessions are unchanged.
# The role hook still checks the original command; lean-ctx keeps exit codes.
LEAN_CTX_ENV = {"CONDUCTOR_LEAN_CTX": "1", "LEAN_CTX_NO_UPDATE_CHECK": "1"}
USAGE_LIMIT = re.compile(r"usage limit|rate limit|credit balance|quota|overloaded", re.IGNORECASE)
BLOCK = re.compile(r"```conductor\s*\n(.*?)```", re.DOTALL)


LOG_FILE: Path | None = None  # set by conductor.py; every progress line is also appended here
CI_PROGRESS_SECONDS = 5 * 60


def log(message: str) -> None:
    """One timestamped progress line on stderr (stdout is kept for the digest) and in the log file."""
    line = f"{time.strftime('%H:%M:%S')} {message}"
    print(line, file=sys.stderr, flush=True)
    if LOG_FILE is not None:
        LOG_FILE.parent.mkdir(parents=True, exist_ok=True)
        with LOG_FILE.open("a") as handle:
            handle.write(line + "\n")


def lean_ctx_enabled(setting: str, found: str | None) -> bool:
    """CONDUCTOR_LEAN_CTX: `auto` uses lean-ctx when it is installed, `on` requires it, `off` never uses it."""
    if setting == "off":
        return False
    if setting == "on" and found is None:
        sys.exit("CONDUCTOR_LEAN_CTX=on, but lean-ctx is not on PATH (install: cargo install lean-ctx)")
    if setting not in ("auto", "on"):
        sys.exit(f"CONDUCTOR_LEAN_CTX must be auto, on or off, not {setting!r}")
    return found is not None


def agent_env(lean_ctx: bool) -> dict[str, str]:
    return {**AGENT_ENV, **LEAN_CTX_ENV} if lean_ctx else dict(AGENT_ENV)


def tool_summary(name: str, args: dict) -> str:
    """A one-line view of an agent's tool call."""
    detail = (args.get("command") or args.get("file_path") or args.get("pattern") or args.get("url")
              or args.get("description") or args.get("skill") or args.get("query") or "")
    detail = " ".join(str(detail).split())
    return f"{name}: {detail[:110]}{'…' if len(detail) > 110 else ''}" if detail else name


def parse_stream(lines, on_tool) -> dict | None:
    """Read Claude's stream-json events: report each tool call, return the final result event."""
    result = None
    for line in lines:
        try:
            event = json.loads(line)
        except json.JSONDecodeError:
            continue
        if event.get("type") == "assistant":
            for part in event.get("message", {}).get("content", []):
                if part.get("type") == "tool_use":
                    on_tool(tool_summary(part.get("name", "?"), part.get("input") or {}))
        elif event.get("type") == "result":
            result = event
    return result


class StopNow(Exception):
    """The human asked a second time to stop: stop at once, wherever the conductor is."""


class OutOfTokens(Exception):
    """The Claude CLI refused to run because a usage limit was reached. Stop cleanly."""


class GitHubError(Exception):
    pass


def run(cmd: list[str], cwd: Path | None = None, stdin: str | None = None, check: bool = True) -> str:
    # Own session: a Ctrl-C in the terminal reaches only the conductor, which decides what stops.
    proc = subprocess.run(cmd, cwd=cwd, input=stdin, capture_output=True, text=True, start_new_session=True)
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

    def pr(self, number: int) -> dict:
        return self.api("GET", f"pulls/{number}")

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
        start = time.monotonic()
        next_note = start + CI_PROGRESS_SECONDS
        log(f"  CI: waiting for {CI_CHECK} on {sha[:8]}")
        while True:
            state, detail = self.ci_state(sha)
            now = time.monotonic()
            minutes = int((now - start) // 60)
            if state in ("success", "failure"):
                log(f"  CI: {state} after {minutes} min {detail}")
                return state, detail
            if now - start > CI_TIMEOUT_SECONDS:
                log(f"  CI: timed out after {minutes} min {detail}")
                return "timeout", detail
            if now >= next_note:
                log(f"  CI: still {state} ({minutes} min) {detail}")
                next_note = now + CI_PROGRESS_SECONDS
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

    def clean(self, path: Path) -> list[str]:
        """Drop everything uncommitted in a worktree, so the next role sees only commits.

        Ignored files (target/) stay, so builds remain cached. Returns what was dropped.
        """
        left = [line[3:] for line in self("status", "--porcelain", "--untracked-files=all", cwd=path).splitlines()]
        if left:
            self("reset", "--hard", "--quiet", "HEAD", cwd=path)
            self("clean", "-fd", "--quiet", cwd=path)
        return left

    def head(self, path: Path) -> str:
        return self("rev-parse", "HEAD", cwd=path).strip()

    def version(self, toml_text: str) -> str:
        return tomllib.loads(toml_text).get("workspace", {}).get("package", {}).get("version", "")

    def version_bumped(self, path: Path) -> bool:
        """True if the worktree's workspace version differs from origin/main's."""
        return self.version((path / "Cargo.toml").read_text()) != self.version(self("show", "origin/main:Cargo.toml"))

    def push(self, path: Path, branch: str) -> None:
        # The lease overwrites only what the last fetch saw, such as a branch pushed by an interrupted
        # run that never got its PR; a push by anyone else since then makes this fail instead.
        self("push", "--force-with-lease", "-u", "origin", branch, cwd=path)


@dataclass
class AgentResult:
    block: dict
    cost_usd: float
    text: str


@dataclass
class Claude:
    log_dir: Path
    flags: list[str] = field(default_factory=lambda: shlex.split(os.environ.get("CONDUCTOR_CLAUDE_FLAGS", DEFAULT_CLAUDE_FLAGS)))
    lean_ctx: bool = False

    def __call__(self, role: str, prompt: str, cwd: Path) -> AgentResult:
        cmd = ["claude", "--agent", role, "--output-format", "stream-json", "--verbose", *self.flags,
               "-p", f"[conductor] {prompt}"]
        self.log_dir.mkdir(parents=True, exist_ok=True)
        transcript = self.log_dir / f"{time.strftime('%Y%m%d-%H%M%S')}-{role}.jsonl"
        log(f"  {role}: started (transcript {transcript})")
        errors = transcript.with_suffix(".stderr")
        with errors.open("w") as err_out:
            # Own session, so the agent keeps working through a first Ctrl-C ("stop after this item").
            proc = subprocess.Popen(cmd, cwd=cwd, stdout=subprocess.PIPE, stderr=err_out, text=True,
                                    start_new_session=True, env={**os.environ, **agent_env(self.lean_ctx)})
        timer = threading.Timer(AGENT_TIMEOUT_SECONDS, kill_group, (proc,))
        timer.start()
        try:
            with transcript.open("w") as out:
                def lines():
                    for line in proc.stdout:
                        out.write(line)
                        out.flush()
                        yield line
                data = parse_stream(lines(), lambda tool: log(f"    {role} › {tool}"))
            proc.wait()
            stderr = errors.read_text()
        except BaseException:
            kill_group(proc)  # stopping now: the agent and everything it started (cargo, docker, …)
            log(f"  {role}: stopped")
            raise
        finally:
            timer.cancel()
        if data is None:
            if USAGE_LIMIT.search(stderr):
                raise OutOfTokens(stderr.strip()) from None
            timed_out = proc.returncode is not None and proc.returncode < 0
            details = f"{role} timed out" if timed_out else (stderr.strip()[-2000:] or "no result from the claude CLI")
            return AgentResult({"status": "blocked", "reason": "env-or-infra", "details": details}, 0.0, "")
        text = data.get("result", "") or ""
        if data.get("is_error") and USAGE_LIMIT.search(text):
            raise OutOfTokens(text)
        return AgentResult(parse_block(text), float(data.get("total_cost_usd") or 0.0), text)


def kill_group(proc: subprocess.Popen) -> None:
    """Stop a process and its children: TERM, then KILL after 10 seconds."""
    for sig in (signal.SIGTERM, signal.SIGKILL):
        try:
            os.killpg(proc.pid, sig)
        except (ProcessLookupError, PermissionError):
            return
        try:
            proc.wait(timeout=10)
            return
        except subprocess.TimeoutExpired:
            continue


def parse_block(text: str) -> dict:
    """The last ```conductor block of an agent's final message, or a blocked result if there is none."""
    blocks = BLOCK.findall(text)
    if not blocks:
        return {"status": "blocked", "reason": "env-or-infra", "details": "the agent ended without a ```conductor block"}
    try:
        block = json.loads(blocks[-1])
    except json.JSONDecodeError as err:
        return {"status": "blocked", "reason": "env-or-infra",
                "details": f"unreadable ```conductor block (it must be JSON): {err}. It began: {blocks[-1][:200]!r}"}
    if not isinstance(block, dict):
        return {"status": "blocked", "reason": "env-or-infra", "details": "the ```conductor block is not a JSON object"}
    return block
