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
test indices::create_rejects_upper_case_names ... FAILED
test edgewit::config::unknown_keys_are_rejected ... ok
test old_test ... ok
"""


class JudgeTests(unittest.TestCase):
    def test_new_tests_fail_and_already_holding_tests_pass(self):
        problems, table = red_gate.judge({"create_rejects_upper_case_names", "unknown_keys_are_rejected"}, LOG, 101,
                                         ["config::unknown_keys"])
        self.assertEqual(problems, [])
        self.assertIn("| `unknown_keys_are_rejected` | already holds | ok | ✅ |", table)

    def test_a_new_test_that_passes_is_a_problem(self):
        problems, _ = red_gate.judge({"unknown_keys_are_rejected"}, LOG, 101, [])
        self.assertEqual(len(problems), 1)
        self.assertIn("catches nothing", problems[0])

    def test_an_already_holding_test_that_fails_is_a_problem(self):
        problems, _ = red_gate.judge({"create_rejects_upper_case_names"}, LOG, 101, ["indices::create_"])
        self.assertIn("already_holds", problems[0])

    def test_a_filter_selects_by_the_full_test_path(self):
        problems, _ = red_gate.judge({"unknown_keys_are_rejected"}, LOG, 101, ["indices::"])
        self.assertEqual(len(problems), 1)  # indices:: does not select config::unknown_keys_are_rejected

    def test_old_id_filters_still_select_their_tests(self):
        log = "test t001_ac17_existing_behavior ... ok\ntest t001_ac1_new_behavior ... FAILED\n"
        problems, _ = red_gate.judge({"t001_ac17_existing_behavior", "t001_ac1_new_behavior"}, log, 101, ["t001_ac17_"])
        self.assertEqual(problems, [])

    def test_helpers_that_never_run_are_ignored(self):
        problems, table = red_gate.judge({"create_rejects_upper_case_names", "free_port"}, LOG, 101, [])
        self.assertEqual(problems, [])
        self.assertNotIn("free_port", table)

    def test_tests_that_do_not_compile_count_as_red(self):
        problems, table = red_gate.judge({"rejects_x"}, "error[E0425]: cannot find function", 101, [])
        self.assertEqual(problems, [])
        self.assertIn("do not compile", table)

    def test_everything_passing_with_no_new_test_is_a_problem(self):
        problems, _ = red_gate.judge(set(), LOG, 0, [])
        self.assertEqual(problems, ["no new test found, and every test passes"])

    def test_already_holds_reads_the_task(self):
        task = {"acceptance": [
            {"id": "AC16", "check": "cargo test -p edgewit --test config rejects_"},
            {"id": "AC17", "already_holds": True, "check": "cargo test -p edgewit --test config unknown_keys::"},
        ]}
        self.assertEqual(red_gate.already_holds(task), ["unknown_keys::"])


class CheckFilterTests(unittest.TestCase):
    def test_options_and_their_values_are_not_filters(self):
        self.assertEqual(red_gate.check_filters("cargo test -p edgewit-e2e --test compat indices::create_   # with make e2e"),
                         ["indices::create_"])

    def test_filters_after_dashes_and_in_every_cargo_test(self):
        check = "cargo test -p a --test b -- one:: two --skip three && cargo test --lib config::tests::four && grep -q x f"
        self.assertEqual(red_gate.check_filters(check), ["one::", "two", "config::tests::four"])

    def test_a_check_without_cargo_test_has_no_filters(self):
        self.assertEqual(red_gate.check_filters("grep -q 'cargo' README.md && make lint"), [])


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
            write("crates/edgewit/tests/config.rs", "#[test]\nfn old() {}\n#[tokio::test]\nasync fn rejects_new() {}\n")
            write("crates/edgewit/src/lib.rs", "pub fn not_a_test() {}\n")
            git("add", "-A")
            git("commit", "-q", "-m", "red")
            self.assertEqual(red_gate.new_test_functions(repo, base, "HEAD"), {"rejects_new"})


if __name__ == "__main__":
    unittest.main()
