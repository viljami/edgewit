"""Tests for how `roles.py ci` splits a PR into red-gated rounds."""

from __future__ import annotations

import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROLES = Path(__file__).resolve().parents[1] / "roles.py"


class RoundTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.repo = Path(self.tmp.name)
        self.git("init", "-q", "-b", "main")
        self.git("config", "user.email", "t@example.com")
        self.git("config", "user.name", "t")
        self.write("crates/edgewit/src/config.rs", "pub fn limit() -> u32 {\n    15\n}\n")
        self.base = self.commit("base", role=None)

    def tearDown(self):
        self.tmp.cleanup()

    def git(self, *args: str) -> str:
        return subprocess.run(["git", *args], cwd=self.repo, check=True, capture_output=True, text=True).stdout.strip()

    def write(self, path: str, text: str) -> None:
        target = self.repo / path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(text)

    def commit(self, message: str, role: str | None) -> str:
        self.git("add", "-A")
        trailer = f"\n\nAgent-Role: {role}" if role else ""
        self.git("commit", "-q", "-m", message + trailer)
        return self.git("rev-parse", "HEAD")

    def rounds(self) -> list[dict[str, str]]:
        output = self.repo / "github_output"
        env = {**os.environ, "ROLES_TARGET_REPO": str(self.repo), "GITHUB_OUTPUT": str(output)}
        result = subprocess.run([sys.executable, str(ROLES), "ci", self.base, "HEAD"], env=env, capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        return json.loads(output.read_text().removeprefix("rounds=").strip())

    def add_test(self, name: str) -> str:
        self.write(f"crates/edgewit/tests/{name}.rs", f"#[test]\nfn {name}() {{}}\n")
        return self.commit(f"test {name}", "test-writer")

    def test_builder_commit_after_tests_closes_a_round(self):
        red = self.add_test("ac1_limit")
        self.write("crates/edgewit/src/config.rs", "pub fn limit() -> u32 {\n    16\n}\n")
        self.commit("fix", "builder")
        self.assertEqual([r["red"] for r in self.rounds()], [red])

    def test_comment_only_builder_commit_does_not_close_a_round(self):
        self.add_test("gap_pins_minimum")
        self.write("crates/edgewit/src/config.rs", "// Why: the writer needs 15 MB.\npub fn limit() -> u32 {\n\n    15\n}\n")
        self.commit("explain the minimum", "builder")
        self.assertEqual(self.rounds(), [])

    def test_comment_only_commit_leaves_the_round_open_for_the_real_fix(self):
        red = self.add_test("r2_limit")
        self.write("crates/edgewit/src/config.rs", "// Why: the writer needs 15 MB.\npub fn limit() -> u32 {\n    15\n}\n")
        self.commit("comment", "builder")
        self.write("crates/edgewit/src/config.rs", "// Why: the writer needs 15 MB.\npub fn limit() -> u32 {\n    16\n}\n")
        self.commit("fix", "builder")
        self.assertEqual([r["red"] for r in self.rounds()], [red])

    def test_code_hidden_next_to_a_comment_still_closes_a_round(self):
        red = self.add_test("ac2_limit")
        self.write("crates/edgewit/src/config.rs", "pub fn limit() -> u32 {\n    16 // changed\n}\n")
        self.commit("fix with trailing comment", "builder")
        self.assertEqual([r["red"] for r in self.rounds()], [red])

    def test_non_rust_builder_change_closes_a_round(self):
        red = self.add_test("ac3_docs")
        self.write("README.md", "# Edgewit\n")
        self.commit("docs", "builder")
        self.assertEqual([r["red"] for r in self.rounds()], [red])


if __name__ == "__main__":
    unittest.main()
