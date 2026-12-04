#!/usr/bin/env python3
"""Enforce agent role boundaries from .github/roles.json.

Usage:
  roles.py hook <role>        Claude Code PreToolUse hook (reads tool call JSON on stdin; exit 2 blocks).
  roles.py ci <base> <head>   CI check over every commit in base..head that carries an Agent-Role trailer.

Agent commits carry the trailer `Agent-Role: <role>`. Commits without it are human commits.
"""

from __future__ import annotations

import fnmatch
import json
import os
import re
import subprocess
import sys
from pathlib import Path

POLICY_ROOT = Path(__file__).resolve().parents[2]
# CI runs the policy from the base branch against the PR checkout given in ROLES_TARGET_REPO,
# so a PR cannot loosen its own rules.
REPO = Path(os.environ.get("ROLES_TARGET_REPO", POLICY_ROOT)).resolve()
CONFIG = json.loads((POLICY_ROOT / ".github" / "roles.json").read_text())
EDIT_TOOLS = {"Write", "Edit", "MultiEdit", "NotebookEdit"}
DECLARATION_LINES = {"", "#[cfg(test)]", "mod tests;"}
# Shell commands no agent may run, whatever its role.
FORBIDDEN_COMMANDS = [
    (r"\bgit\s+push\b.*\s(--force|-f)\b", "force push"),
    (r"--no-verify\b", "skipping git hooks"),
    (r"\bgit\s+config\b", "changing git config"),
    (r"\bgh\s+pr\s+merge\b", "merging pull requests"),
    (r"\bgh\s+(label\b|pr\s+edit\b.*--(add|remove)-label|api\b.*/labels)", "changing labels"),
]


def expand(patterns: list[str]) -> list[str]:
    out: list[str] = []
    for pattern in patterns:
        out.extend(CONFIG["test_paths"] if pattern == "@tests" else [pattern])
    return out


def matches(path: str, patterns: list[str]) -> bool:
    return any(fnmatch.fnmatchcase(path, p) for p in expand(patterns))


def check_path(role: str, path: str) -> tuple[bool, str]:
    """Return (allowed, how). `how` is 'full' or 'declarations' when allowed, else a reason."""
    rules = CONFIG["roles"].get(role)
    if rules is None:
        return False, f"unknown role '{role}'"
    if matches(path, CONFIG["secret_paths"]):
        return False, f"'{path}' looks like a secret file; secrets never go into the repo"
    if matches(path, CONFIG["protected"]):
        return False, f"'{path}' is human-owned (protected)"
    if matches(path, rules.get("deny", [])):
        return False, f"role '{role}' may not modify '{path}'"
    if matches(path, rules.get("allow", [])):
        return True, "full"
    if matches(path, rules.get("declarations_only", [])):
        return True, "declarations"
    return False, f"role '{role}' may not modify '{path}'"


def block(message: str) -> None:
    print(f"BLOCKED by role policy: {message}. If this blocks the task, stop with status: blocked.", file=sys.stderr)
    sys.exit(2)


def hook(role: str) -> None:
    call = json.load(sys.stdin)
    tool, args = call.get("tool_name", ""), call.get("tool_input", {})
    if tool in EDIT_TOOLS:
        raw = args.get("file_path") or args.get("notebook_path") or ""
        target = Path(raw if os.path.isabs(raw) else REPO / raw).resolve()
        if target.is_relative_to(Path("/tmp")):
            return
        if not target.is_relative_to(REPO):
            block(f"'{raw}' is outside the repository")
        allowed, reason = check_path(role, target.relative_to(REPO).as_posix())
        if not allowed:
            block(reason)
    elif tool == "Bash":
        command = args.get("command", "")
        for pattern, what in FORBIDDEN_COMMANDS:
            if re.search(pattern, command):
                block(what)
        if re.search(r"\bgit\s+(commit|push)\b", command) and not CONFIG["roles"][role].get("allow"):
            block(f"role '{role}' does not commit; report through the PR instead")
        if re.search(r"\bgit\s+commit\b", command) and f"Agent-Role: {role}" not in command:
            block(f"commit message must include the trailer 'Agent-Role: {role}'")


def git(*args: str) -> str:
    return subprocess.run(["git", *args], cwd=REPO, check=True, capture_output=True, text=True).stdout


def declaration_only_change(commit: str, path: str) -> bool:
    diff = git("diff", "-U0", f"{commit}^", commit, "--", path)
    changed = [line[1:].strip() for line in diff.splitlines()
               if line[:1] in "+-" and not line.startswith(("+++", "---"))]
    return all(line in DECLARATION_LINES for line in changed)


def ci(base: str, head: str) -> None:
    errors: list[str] = []
    last_test_writer = None
    builder_seen = False
    for commit in git("rev-list", "--reverse", "--no-merges", f"{base}..{head}").split():
        role = git("log", "-1", "--format=%(trailers:key=Agent-Role,valueonly)", commit).strip()
        if not role:
            continue
        short = commit[:8]
        if role == "builder":
            builder_seen = True
        if role == "test-writer":
            if builder_seen:
                errors.append(f"{short}: test-writer commit after builder commits (tests must be locked first)")
            last_test_writer = commit
        for path in git("diff", "--name-only", f"{commit}^", commit).split():
            allowed, how = check_path(role, path)
            if not allowed:
                errors.append(f"{short} ({role}): {how}")
            elif how == "declarations" and not declaration_only_change(commit, path):
                errors.append(f"{short} ({role}): '{path}' may only gain or lose '#[cfg(test)] mod tests;'")
    if output := os.environ.get("GITHUB_OUTPUT"):
        with open(output, "a", encoding="utf-8") as handle:
            handle.write(f"red_commit={last_test_writer or ''}\n")
    for error in errors:
        print(f"::error::{error}")
    if errors:
        sys.exit(1)
    print("Role boundaries respected.")


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "hook":
        hook(sys.argv[2])
    elif len(sys.argv) == 4 and sys.argv[1] == "ci":
        ci(sys.argv[2], sys.argv[3])
    else:
        sys.exit(__doc__)
