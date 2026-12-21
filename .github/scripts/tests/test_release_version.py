"""Tests for .github/scripts/release_version.py: the pure parts, and a run on a throwaway git repository.

Run: python3 -m unittest discover -s .github/scripts/tests
"""

from __future__ import annotations

import importlib.util
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parents[1] / "release_version.py"
spec = importlib.util.spec_from_file_location("release_version", SCRIPT)
release_version = importlib.util.module_from_spec(spec)
spec.loader.exec_module(release_version)

MANIFEST = """[workspace]
members = ["crates/*"]

[workspace.package]
version = "{version}"
edition = "2024"

[workspace.dependencies]
serde = {{ version = "1.0.0" }}
"""

LOCK = """version = 4

[[package]]
name = "edgewit"
version = "{version}"
dependencies = [
 "serde",
]

[[package]]
name = "serde"
version = "{version}"
source = "registry+https://github.com/rust-lang/crates.io-index"
"""


class PureTest(unittest.TestCase):
    def test_bump(self):
        self.assertEqual(release_version.bump("3.40.0", "patch"), "3.40.1")
        self.assertEqual(release_version.bump("3.40.2", "minor"), "3.41.0")
        self.assertEqual(release_version.bump("3.40.2", "major"), "4.0.0")
        self.assertEqual(release_version.bump("2.0.0-alpha.3", "major"), "2.0.0-alpha.4")

    def test_highest_class_wins_and_patch_is_the_default(self):
        self.assertEqual(release_version.highest([]), "patch")
        self.assertEqual(release_version.highest(["patch", "minor", "patch"]), "minor")
        self.assertEqual(release_version.highest(["minor", "major"]), "major")

    def test_trailers_and_labels(self):
        self.assertEqual(release_version.classes_in_message("Add x\n\nSemver: minor\nAgent-Role: builder\n"), ["minor"])
        self.assertEqual(release_version.classes_in_message("Fix the semver: minor typo"), [])
        self.assertEqual(release_version.classes_in_labels(["high-risk", "semver:major", "semver:huge"]), ["major"])

    def test_only_workspace_packages_change_in_the_lock(self):
        lock = release_version.set_lock_version(LOCK.format(version="1.0.0"), "1.0.0", "1.1.0")
        self.assertIn('name = "edgewit"\nversion = "1.1.0"', lock)
        self.assertIn('name = "serde"\nversion = "1.0.0"', lock)

    def test_only_the_workspace_version_changes_in_the_manifest(self):
        manifest = release_version.set_manifest_version(MANIFEST.format(version="1.0.0"), "1.1.0")
        self.assertEqual(manifest, MANIFEST.format(version="1.1.0"))


class RunTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.repo = Path(self.tmp.name)
        self.git("init", "-q", "-b", "main")
        (self.repo / "Cargo.toml").write_text(MANIFEST.format(version="1.0.0"))
        (self.repo / "Cargo.lock").write_text(LOCK.format(version="1.0.0"))
        (self.repo / "docs").mkdir()
        (self.repo / "docs" / "roadmap.md").write_text("Done in vNEXT. Write `vNEXT` for the next release.\n")
        self.base = self.commit("Start")

    def tearDown(self):
        self.tmp.cleanup()

    def git(self, *args):
        return subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@example.com", *args], cwd=self.repo,
                              capture_output=True, text=True, check=True).stdout.strip()

    def commit(self, message):
        self.git("add", "-A")
        self.git("commit", "-q", "--allow-empty", "-m", message)
        return self.git("rev-parse", "HEAD")

    def run_script(self, fallback):
        env = {k: v for k, v in os.environ.items() if k not in {"GH_TOKEN", "GITHUB_REPOSITORY"}}
        return subprocess.run([sys.executable, "-I", str(SCRIPT), fallback], cwd=self.repo, env=env,
                              capture_output=True, text=True, check=True).stdout.strip()

    def test_bumps_by_the_highest_trailer_since_the_fallback(self):
        self.commit("Fix a\n\nSemver: patch")
        self.commit("Add b\n\nSemver: minor")
        self.assertEqual(self.run_script(self.base), "1.1.0")
        self.assertIn('version = "1.1.0"', (self.repo / "Cargo.toml").read_text())
        self.assertEqual((self.repo / "docs" / "roadmap.md").read_text(),
                         "Done in 1.1.0. Write `vNEXT` for the next release.\n")

    def test_counts_only_commits_since_the_last_release(self):
        self.commit("Add b\n\nSemver: minor")
        self.commit("Release 1.1.0\n\nRelease-Version: 1.1.0")
        self.commit("Fix c")
        self.assertEqual(self.run_script(self.base), "1.0.1")

    def test_nothing_to_release(self):
        self.commit("Release 1.1.0\n\nRelease-Version: 1.1.0")
        self.assertEqual(self.run_script(self.base), "")
        self.assertIn('version = "1.0.0"', (self.repo / "Cargo.toml").read_text())


if __name__ == "__main__":
    unittest.main()
