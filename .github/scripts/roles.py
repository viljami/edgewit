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
import tomllib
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
    (r"\bgh\s+pr\s+(merge|close|reopen|ready)\b", "merging, closing or readying pull requests (the conductor does)"),
    (r"\bgh\s+(label\b|pr\s+edit\b.*--(add|remove)-label|api\b.*/labels)", "changing labels"),
    # Agents may open inbox issues (`gh issue create` with a title and body) and comment, nothing more:
    # issue state, labels and priority belong to the conductor and the product owner's decisions.
    (r"\bgh\s+issue\s+(edit|close|reopen|delete|transfer|lock|unlock|pin|unpin|develop)\b", "changing issues (the conductor owns issue state)"),
    (r"\bgh\s+issue\s+create\b.*\s(--label|-l|--assignee|-a|--milestone|-m|--project|-p)\b", "labels or assignment on new issues (inbox issues are plain)"),
    (r"\bgh\s+api\b.*\s(-X|--method)[\s=]*(POST|PATCH|PUT|DELETE)\b", "writing through the GitHub API"),
    (r"\bgh\s+api\b.*\s(-f|-F|--field|--raw-field|--input)\b", "writing through the GitHub API"),
    (r"\bdocker\b.*--privileged", "privileged containers"),
    (r"\bdocker\b.*(-v|--volume)[\s=]+/:", "mounting the host root into a container"),
    (r"docker\.sock", "exposing the docker socket"),
    (r"\bdocker\b.*--(pid|ipc|uts|userns)[\s=]+host", "sharing host namespaces"),
    (r"\bdocker\b.*--(cap-add|device)\b", "extra container capabilities or devices"),
    (r"\bdocker\s+(push|login)\b", "pushing images or registry logins (CI publishes)"),
    (r"\bnc\b.*\s-[a-zA-Z]*[ec]\b", "nc with command execution"),
]
# Writing or force-passing snapshots changes test expectations: only roles with
# "may_record_snapshots" (the test writer) may do it.
SNAPSHOT_WRITE = re.compile(r"\bINSTA_(UPDATE=(always|unseen|new)|FORCE_PASS)|\bcargo\s+insta\s+(accept|review)\b|--accept\b")
AGENT_ROLE_LINE = re.compile(r"^Agent-Role:\s*(\S+)\s*$", re.MULTILINE)
SHELL_SPLIT = re.compile(r"\s*(?:&&|\|\||;|\||\n)\s*")


def expand(patterns: list[str]) -> list[str]:
    out: list[str] = []
    for pattern in patterns:
        out.extend(CONFIG["test_paths"] if pattern == "@tests" else [pattern])
    return out


def matches(path: str, patterns: list[str]) -> bool:
    return any(fnmatch.fnmatchcase(path, p) for p in expand(patterns))


def check_path(role: str, path: str) -> tuple[bool, str]:
    """Return (allowed, how).

    `how` is 'full', 'declarations', 'dev-deps-only' or 'no-dev-deps' when allowed, else a reason.
    The last three are partial permissions that CI checks on the actual diff.
    """
    rules = CONFIG["roles"].get(role)
    if rules is None:
        return False, f"unknown role '{role}'"
    if matches(path, CONFIG["secret_paths"]):
        return False, f"'{path}' looks like a secret file; secrets never go into the repo"
    if matches(path, CONFIG["protected"]):
        return False, f"'{path}' is human-owned (protected)"
    if matches(path, rules.get("deny", [])):
        return False, f"role '{role}' may not modify '{path}'"
    if matches(path, rules.get("no_dev_dependencies", [])):
        return True, "no-dev-deps"
    if matches(path, rules.get("allow", [])):
        return True, "full"
    if matches(path, rules.get("declarations_only", [])):
        return True, "declarations"
    if matches(path, rules.get("dev_dependencies_only", [])):
        return True, "dev-deps-only"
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
        if not target.is_relative_to(REPO):
            if target.is_relative_to(Path("/tmp")):
                return  # scratch files outside the repository are fine
            block(f"'{raw}' is outside the repository")
        allowed, reason = check_path(role, target.relative_to(REPO).as_posix())
        if not allowed:
            block(reason)
    elif tool == "Bash":
        command = args.get("command", "")
        for pattern, what in FORBIDDEN_COMMANDS:
            if re.search(pattern, command):
                block(what)
        if SNAPSHOT_WRITE.search(command) and not CONFIG["roles"][role].get("may_record_snapshots"):
            block(f"role '{role}' may not write or accept snapshots (they are test expectations)")
        if re.search(r"\bgit\s+(commit|push)\b", command) and not CONFIG["roles"][role].get("allow"):
            block(f"role '{role}' does not commit; report through the PR instead")
        if re.search(r"\bgit\s+commit\b", command) and f"Agent-Role: {role}" not in command:
            block(f"commit message must include the trailer 'Agent-Role: {role}'")
        if auto_allowed(role, command):
            print(json.dumps({"hookSpecificOutput": {
                "hookEventName": "PreToolUse",
                "permissionDecision": "allow",
                "permissionDecisionReason": f"allowed for role '{role}' by .github/roles.json",
            }}))


def auto_allowed(role: str, command: str) -> bool:
    """True if every segment of the command starts with one of the role's auto-allowed commands."""
    prefixes = CONFIG["roles"][role].get("auto_allow_commands", [])
    if not prefixes or "$(" in command or "`" in command:
        return False
    segments = [s for s in SHELL_SPLIT.split(command.strip()) if s]
    return all(any(s == p or s.startswith(p + " ") for p in prefixes) for s in segments)


def git(*args: str) -> str:
    return subprocess.run(["git", *args], cwd=REPO, check=True, capture_output=True, text=True).stdout


def comment_only_commit(commit: str) -> bool:
    """True when every changed line of the commit is a blank line or a `//` comment in a .rs file."""
    for path in git("diff", "--name-only", f"{commit}^", commit).split():
        if not path.endswith(".rs"):
            return False
        for line in git("diff", "-U0", f"{commit}^", commit, "--", path).splitlines():
            if line.startswith(("+++", "---")) or not line.startswith(("+", "-")):
                continue
            body = line[1:].strip()
            if body and not body.startswith("//"):
                return False
    return True


def declaration_only_change(commit: str, path: str) -> bool:
    diff = git("diff", "-U0", f"{commit}^", commit, "--", path)
    changed = [line[1:].strip() for line in diff.splitlines()
               if line[:1] in "+-" and not line.startswith(("+++", "---"))]
    return all(line in DECLARATION_LINES for line in changed)


def dev_dependency_tables(manifest: dict) -> tuple[dict, dict]:
    """Split a Cargo.toml into (its dev-dependency tables, everything else)."""
    rest = {k: v for k, v in manifest.items() if k not in ("dev-dependencies", "dev_dependencies", "target")}
    dev = {"dev-dependencies": manifest.get("dev-dependencies"), "dev_dependencies": manifest.get("dev_dependencies")}
    for cfg, table in manifest.get("target", {}).items():
        dev[f"target.{cfg}"] = {k: v for k, v in table.items() if k in ("dev-dependencies", "dev_dependencies")}
        rest[f"target.{cfg}"] = {k: v for k, v in table.items() if k not in ("dev-dependencies", "dev_dependencies")}
    return dev, rest


def manifest_at(commit: str, path: str) -> dict:
    try:
        return tomllib.loads(git("show", f"{commit}:{path}"))
    except subprocess.CalledProcessError:
        return {}  # file does not exist at that commit


def manifest_change_ok(commit: str, path: str, how: str) -> bool:
    before_dev, before_rest = dev_dependency_tables(manifest_at(f"{commit}^", path))
    after_dev, after_rest = dev_dependency_tables(manifest_at(commit, path))
    if how == "dev-deps-only":
        return before_rest == after_rest
    return before_dev == after_dev


def ci(base: str, head: str) -> None:
    errors: list[str] = []
    # A PR is a sequence of rounds: test-writer commits, then builder commits, repeated.
    # Every round that a builder follows is red-gated: at its last test-writer commit, each test
    # added since the commit before the round's first test-writer commit must fail.
    # Test-writer commits with no builder after them (HARDEN) only have to be green.
    # Builder commits that only change comments fix nothing, so they do not close a round.
    rounds: list[dict[str, str]] = []
    round_start = round_tests = None
    for commit in git("rev-list", "--reverse", "--no-merges", f"{base}..{head}").split():
        short = commit[:8]
        # Read "Agent-Role:" from any line of the message, not only git's trailer block: a blank
        # line before other trailers would otherwise hide the role and make the commit look human.
        roles = set(AGENT_ROLE_LINE.findall(git("log", "-1", "--format=%B", commit)))
        if len(roles) > 1:
            errors.append(f"{short}: more than one Agent-Role ({', '.join(sorted(roles))})")
            continue
        if not roles:
            continue
        role = roles.pop()
        if role == "test-writer":
            round_start = round_start or commit
            round_tests = commit
        elif role == "builder" and round_tests and not comment_only_commit(commit):
            rounds.append({"base": f"{round_start}^", "red": round_tests, "name": round_tests[:8]})
            round_start = round_tests = None
        for path in git("diff", "--name-only", f"{commit}^", commit).split():
            allowed, how = check_path(role, path)
            if not allowed:
                errors.append(f"{short} ({role}): {how}")
            elif how == "declarations" and not declaration_only_change(commit, path):
                errors.append(f"{short} ({role}): '{path}' may only gain or lose '#[cfg(test)] mod tests;'")
            elif how == "dev-deps-only" and not manifest_change_ok(commit, path, how):
                errors.append(f"{short} ({role}): '{path}' may only change [dev-dependencies]")
            elif how == "no-dev-deps" and not manifest_change_ok(commit, path, how):
                errors.append(f"{short} ({role}): '{path}' must not change [dev-dependencies] (they shape the locked tests)")
    if output := os.environ.get("GITHUB_OUTPUT"):
        with open(output, "a", encoding="utf-8") as handle:
            handle.write(f"rounds={json.dumps(rounds)}\n")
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
