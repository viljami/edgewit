"""Tests for the CI side of the role policy (.github/scripts/roles.py ci) on helper crates."""

from __future__ import annotations

import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROLES = Path(__file__).resolve().parents[1] / "roles.py"
ROOT_MANIFEST = '[workspace]\nmembers = ["crates/*"]\n'


def crate(name: str, dependencies: str = "", dev_dependencies: str = "") -> str:
    return f'[package]\nname = "{name}"\n\n[dependencies]\n{dependencies}\n[dev-dependencies]\n{dev_dependencies}'


class HelperCrateTests(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.repo = Path(self.dir.name)
        self.git("init", "-q", "-b", "main")
        self.write("Cargo.toml", ROOT_MANIFEST)
        self.write("crates/edgewit/Cargo.toml", crate("edgewit"))
        self.base = self.commit("human: base")

    def tearDown(self):
        self.dir.cleanup()

    def git(self, *args: str) -> str:
        return subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@example.com", *args],
                              cwd=self.repo, check=True, capture_output=True, text=True).stdout.strip()

    def write(self, path: str, text: str) -> None:
        (self.repo / path).parent.mkdir(parents=True, exist_ok=True)
        (self.repo / path).write_text(text)

    def commit(self, message: str) -> str:
        self.git("add", "-A")
        self.git("commit", "-q", "-m", message)
        return self.git("rev-parse", "HEAD")

    def ci(self) -> subprocess.CompletedProcess:
        env = {**os.environ, "ROLES_TARGET_REPO": str(self.repo)}
        return subprocess.run([sys.executable, str(ROLES), "ci", self.base, "HEAD"],
                              env=env, capture_output=True, text=True)

    def test_test_writer_may_create_a_testkit_crate_and_use_it_from_tests(self):
        self.write("crates/edgewit-testkit-fixtures/Cargo.toml", crate("edgewit-testkit-fixtures", 'serde_json = "1"\n'))
        self.write("crates/edgewit-testkit-fixtures/src/lib.rs", "pub fn index() {}\n")
        self.write("crates/edgewit/Cargo.toml", crate(
            "edgewit", dev_dependencies='edgewit-testkit-fixtures = { path = "../edgewit-testkit-fixtures" }\n'))
        self.write("Cargo.lock", "# lock\n")
        self.commit("tests: fixtures crate\n\nAgent-Role: test-writer")
        result = self.ci()
        self.assertEqual(result.returncode, 0, result.stdout)

    def test_builder_may_create_a_shared_library_crate(self):
        self.write("crates/edgewit-json/Cargo.toml", crate("edgewit-json", 'serde_json = "1"\n'))
        self.write("crates/edgewit-json/src/lib.rs", "pub fn parse() {}\n")
        self.write("crates/edgewit/Cargo.toml", crate("edgewit", 'edgewit-json = { path = "../edgewit-json" }\n'))
        self.commit("feat: shared json crate\n\nAgent-Role: builder")
        result = self.ci()
        self.assertEqual(result.returncode, 0, result.stdout)

    def test_builder_may_not_write_inside_a_testkit_crate(self):
        self.write("crates/edgewit-testkit-fixtures/src/lib.rs", "pub fn index() {}\n")
        self.commit("feat: sneaky\n\nAgent-Role: builder")
        result = self.ci()
        self.assertEqual(result.returncode, 1)
        self.assertIn("may not modify 'crates/edgewit-testkit-fixtures/src/lib.rs'", result.stdout)

    def test_shipped_crate_may_not_depend_on_a_testkit_crate(self):
        self.write("crates/edgewit/Cargo.toml", crate(
            "edgewit", 'edgewit-testkit-fixtures = { path = "../edgewit-testkit-fixtures" }\n'))
        self.commit("feat: uses test helpers\n\nAgent-Role: builder")
        result = self.ci()
        self.assertEqual(result.returncode, 1)
        self.assertIn("lists test helper 'edgewit-testkit-fixtures' as a shipped dependency", result.stdout)

    def test_workspace_inherited_dependency_on_a_testkit_crate_is_caught(self):
        self.write("Cargo.toml", ROOT_MANIFEST + '\n[workspace.dependencies]\n'
                   'edgewit-testkit-fixtures = { path = "crates/edgewit-testkit-fixtures" }\n')
        self.write("crates/edgewit/Cargo.toml", crate("edgewit", "edgewit-testkit-fixtures = { workspace = true }\n"))
        self.commit("feat: uses test helpers\n\nAgent-Role: builder")
        result = self.ci()
        self.assertEqual(result.returncode, 1)
        self.assertIn("lists test helper 'edgewit-testkit-fixtures' as a shipped dependency", result.stdout)

    def test_testkit_crates_may_depend_on_each_other(self):
        self.write("crates/edgewit-testkit-http/Cargo.toml", crate(
            "edgewit-testkit-http", 'edgewit-testkit-fixtures = { path = "../edgewit-testkit-fixtures" }\n'))
        self.commit("tests: http helpers\n\nAgent-Role: test-writer")
        result = self.ci()
        self.assertEqual(result.returncode, 0, result.stdout)

    def test_testkit_crate_may_have_regular_dependencies_on_shipped_crates_and_libraries(self):
        self.write("crates/edgewit-testkit-fixtures/Cargo.toml", crate(
            "edgewit-testkit-fixtures", 'serde_json = "1"\nedgewit = { path = "../edgewit" }\n'))
        self.write("crates/edgewit-testkit-http/Cargo.toml", crate(
            "edgewit-testkit-http", 'reqwest = "0.12"\nedgewit-testkit-fixtures = { path = "../edgewit-testkit-fixtures" }\n'))
        self.write("crates/edgewit/Cargo.toml", crate(
            "edgewit", dev_dependencies='edgewit-testkit-http = { path = "../edgewit-testkit-http" }\n'))
        self.commit("tests: helper crates\n\nAgent-Role: test-writer")
        result = self.ci()
        self.assertEqual(result.returncode, 0, result.stdout)

    def test_shipped_crate_may_not_reach_a_testkit_crate_through_another_crate(self):
        self.write("crates/edgewit-testkit-fixtures/Cargo.toml", crate("edgewit-testkit-fixtures"))
        self.write("crates/edgewit-json/Cargo.toml", crate(
            "edgewit-json", 'edgewit-testkit-fixtures = { path = "../edgewit-testkit-fixtures" }\n'))
        self.write("crates/edgewit/Cargo.toml", crate("edgewit", 'edgewit-json = { path = "../edgewit-json" }\n'))
        self.commit("human: wiring")
        result = self.ci()
        self.assertEqual(result.returncode, 1)
        self.assertIn("'crates/edgewit-json/Cargo.toml' lists test helper 'edgewit-testkit-fixtures'", result.stdout)
        self.assertIn("'crates/edgewit/Cargo.toml' would ship it too", result.stdout)

    def test_build_dependency_on_a_testkit_crate_is_caught(self):
        self.write("crates/edgewit/Cargo.toml", crate("edgewit") +
                   '\n[build-dependencies]\nedgewit-testkit-fixtures = { path = "../edgewit-testkit-fixtures" }\n')
        self.commit("feat: build script\n\nAgent-Role: builder")
        result = self.ci()
        self.assertEqual(result.returncode, 1)
        self.assertIn("lists test helper 'edgewit-testkit-fixtures'", result.stdout)

    def test_a_human_commit_is_held_to_the_rule_too(self):
        self.write("crates/edgewit/Cargo.toml", crate(
            "edgewit", 'edgewit-testkit-fixtures = { path = "../edgewit-testkit-fixtures" }\n'))
        self.commit("human: shortcut")
        self.assertEqual(self.ci().returncode, 1)


if __name__ == "__main__":
    unittest.main()
