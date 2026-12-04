"""Tests for the red check: which new tests it finds, and how it judges their results."""

from __future__ import annotations

import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import red_gate  # noqa: E402

LOG = """
test t001_ac1_new_behavior ... FAILED
test edgewit::config::t001_ac17_existing_behavior ... ok
test old_test ... ok
"""


class JudgeTests(unittest.TestCase):
    def test_new_tests_fail_and_already_holding_tests_pass(self):
        problems, table = red_gate.judge({"t001_ac1_new_behavior", "t001_ac17_existing_behavior"}, LOG, 101, ["ac17"])
        self.assertEqual(problems, [])
        self.assertIn("| `t001_ac17_existing_behavior` | already holds | ok | ✅ |", table)

    def test_a_new_test_that_passes_is_a_problem(self):
        problems, _ = red_gate.judge({"t001_ac17_existing_behavior"}, LOG, 101, [])
        self.assertEqual(len(problems), 1)
        self.assertIn("catches nothing", problems[0])

    def test_an_already_holding_test_that_fails_is_a_problem(self):
        problems, _ = red_gate.judge({"t001_ac1_new_behavior"}, LOG, 101, ["ac1"])
        self.assertIn("already_holds", problems[0])

    def test_criterion_ids_match_whole_ids_only(self):
        problems, _ = red_gate.judge({"t001_ac17_existing_behavior"}, LOG, 101, ["ac1"])
        self.assertEqual(len(problems), 1)  # ac1 does not cover ac17

    def test_helpers_that_never_run_are_ignored(self):
        problems, table = red_gate.judge({"t001_ac1_new_behavior", "free_port"}, LOG, 101, [])
        self.assertEqual(problems, [])
        self.assertNotIn("free_port", table)

    def test_tests_that_do_not_compile_count_as_red(self):
        problems, table = red_gate.judge({"ac1_x"}, "error[E0425]: cannot find function", 101, [])
        self.assertEqual(problems, [])
        self.assertIn("do not compile", table)

    def test_everything_passing_with_no_new_test_is_a_problem(self):
        problems, _ = red_gate.judge(set(), LOG, 0, [])
        self.assertEqual(problems, ["no new test found, and every test passes"])

    def test_already_holds_reads_the_task(self):
        task = {"acceptance": [{"id": "AC16"}, {"id": "AC17", "already_holds": True}]}
        self.assertEqual(red_gate.already_holds(task), ["ac17"])


class NewTestFunctionTests(unittest.TestCase):
    def test_finds_functions_added_in_test_paths_only(self):
        with tempfile.TemporaryDirectory() as tmp:
            repo = Path(tmp)

            def git(*args: str) -> str:
                return subprocess.run(["git", *args], cwd=repo, check=True, capture_output=True, text=True).stdout.strip()

            def write(path: str, text: str) -> None:
                (repo / path).parent.mkdir(parents=True, exist_ok=True)
                (repo / path).write_text(text)

            git("init", "-q", "-b", "main")
            git("config", "user.email", "t@example.com")
            git("config", "user.name", "t")
            write("crates/edgewit/tests/config.rs", "#[test]\nfn old() {}\n")
            git("add", "-A")
            git("commit", "-q", "-m", "base")
            base = git("rev-parse", "HEAD")
            write("crates/edgewit/tests/config.rs", "#[test]\nfn old() {}\n#[tokio::test]\nasync fn ac1_new() {}\n")
            write("crates/edgewit/src/lib.rs", "pub fn not_a_test() {}\n")
            git("add", "-A")
            git("commit", "-q", "-m", "red")
            self.assertEqual(red_gate.new_test_functions(repo, base, "HEAD"), {"ac1_new"})


if __name__ == "__main__":
    unittest.main()
