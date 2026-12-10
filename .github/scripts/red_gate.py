"""Red check: before the builder starts, the test writer's new tests must fail against the code they describe.

The conductor runs it after the first test-writer step of a feature (docs/workflow.md, "Red check"). At the test
writer's last commit (new tests + the code from before the task) it builds the image and runs every test, e2e
included, with --no-fail-fast. Each test function added since <base> must FAIL, except the tests of acceptance
criteria the task marks `already_holds = true`: those pin behavior that exists already, so they must PASS.
A test belongs to a criterion when the criterion's `check` selects it: a test filter of a `cargo test` in the check
is part of the test's full path, as cargo matches filters (`indices::create_` selects `indices::create_rejects_...`).
Added functions that never show up in the results are helpers or fixtures and are ignored.
Human-owned.
"""

from __future__ import annotations

import os
import re
import shlex
import subprocess
from pathlib import Path

from roles import CONFIG, matches

FN = re.compile(r"^\+\s*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+(\w+)")
RESULT = re.compile(r"^test (\S+) \.\.\. (ok|FAILED|ignored)", re.MULTILINE)
IMAGE, CONTAINER = "edgewit:red", "edgewit-red"


def git(cwd: Path, *args: str) -> str:
    return subprocess.run(["git", *args], cwd=cwd, check=True, capture_output=True, text=True).stdout


def new_test_functions(cwd: Path, base: str, red: str) -> set[str]:
    names: set[str] = set()
    for path in git(cwd, "diff", "--name-only", base, red).split():
        if matches(path, CONFIG["test_paths"]) and path.endswith(".rs"):
            diff = git(cwd, "diff", "-U0", base, red, "--", path)
            names.update(m.group(1) for line in diff.splitlines() if (m := FN.match(line)))
    return names


# cargo test options that take a value, and libtest options that do (after `--`): their value is not a filter.
CARGO_VALUE = {"-p", "--package", "--test", "--bench", "--bin", "--example", "--features", "-F", "--manifest-path",
               "--target", "--target-dir", "-j", "--jobs", "--profile", "--exclude", "--color", "--config", "-Z"}
LIBTEST_VALUE = {"--skip", "--test-threads", "--format", "--color", "--logfile", "-Z", "--shuffle-seed"}


def check_filters(check: str) -> list[str]:
    """The test-name filters of every `cargo test` in a check command, as cargo passes them on."""
    try:
        words = shlex.split(check, comments=True)
    except ValueError:
        return []
    filters: list[str] = []
    for i, word in enumerate(words):
        if word != "test" or i == 0 or words[i - 1] != "cargo":
            continue
        after_dashes, skip = False, False
        for arg in words[i + 1:]:
            if arg in {"&&", "||", ";", "|"}:
                break
            if skip:
                skip = False
            elif arg == "--" and not after_dashes:
                after_dashes = True
            elif arg.startswith("-"):
                skip = "=" not in arg and arg in (LIBTEST_VALUE if after_dashes else CARGO_VALUE)
            else:
                filters.append(arg)
    return filters


def already_holds(task: dict) -> list[str]:
    """Test filters of the criteria whose behavior exists before the task is built (from their checks)."""
    return [f for a in task.get("acceptance", []) if a.get("already_holds") for f in check_filters(a.get("check", ""))]


def judge(new: set[str], log: str, exit_code: int, held: list[str]) -> tuple[list[str], str]:
    """Problems (empty when every new test behaves as required) and a Markdown table of the new tests.
    `held`: the test filters of the criteria marked `already_holds`."""
    results = RESULT.findall(log)
    rows, problems = [], []
    for name in sorted(new):
        paths = [test for test, _ in results if re.search(rf"(^|::){re.escape(name)}($|::)", test)]
        outcomes = {outcome for test, outcome in results if test in paths}
        if not outcomes:
            continue
        pins = any(f in path for f in held for path in paths)
        good = outcomes == {"ok" if pins else "FAILED"}
        if not good:
            problems.append(f"`{name}` must pass: its criterion is marked `already_holds`" if pins
                            else f"`{name}` passes before the implementation, so it catches nothing")
        rows.append(f"| `{name}` | {'already holds' if pins else 'new'} | {', '.join(sorted(outcomes))} | {'✅' if good else '❌'} |")
    lines = ["| new test | behavior | result | as required |", "|---|---|---|---|", *rows]
    if not results:
        if exit_code == 0:
            problems.append("no test ran")
        lines.append("\nNo test results: the tests do not compile against the code before the task "
                     "(normal when the API is new). Red, but not verified per test.")
    elif not rows and exit_code == 0:
        problems.append("no new test found, and every test passes")
    return problems, "\n".join(lines)


def run_suite(cwd: Path) -> tuple[str, int]:
    """Builds the image at the worktree's HEAD and runs every test against it. Returns the log and exit code."""
    def sh(*cmd: str, env: dict | None = None) -> subprocess.CompletedProcess:
        return subprocess.run(cmd, cwd=cwd, capture_output=True, text=True, env=env)

    sh("docker", "rm", "-f", CONTAINER)
    build = sh("docker", "build", "-t", IMAGE, ".")
    if build.returncode == 0:
        sh("docker", "run", "-d", "--name", CONTAINER, "-p", "9200:9200", IMAGE)
    env = {**os.environ, "EDGEWIT_URL": "http://localhost:9200", "EDGEWIT_IMAGE": IMAGE}
    try:
        tests = sh("cargo", "test", "--workspace", "--locked", "--no-fail-fast", env=env)
    finally:
        sh("docker", "rm", "-f", CONTAINER)
    image_note = "" if build.returncode == 0 else f"docker build failed:\n{build.stderr[-2000:]}\n"
    return image_note + tests.stdout + tests.stderr, tests.returncode


def check(cwd: Path, base: str, task: dict) -> tuple[list[str], str]:
    """Runs the red check on the worktree's HEAD against the tests added since `base`."""
    red = git(cwd, "rev-parse", "HEAD").strip()
    log, exit_code = run_suite(cwd)
    return judge(new_test_functions(cwd, base, red), log, exit_code, already_holds(task))
