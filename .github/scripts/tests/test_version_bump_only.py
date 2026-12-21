"""Tests for .github/scripts/version_bump_only.py, on throwaway git repositories.

Run: python3 -m unittest discover -s .github/scripts/tests
"""

from __future__ import annotations

import subprocess
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parents[1] / "version_bump_only.py"

MANIFEST = """[workspace]
members = ["crates/*"]

[workspace.package]
version = "{version}"
edition = "2024"

[workspace.dependencies]
serde = "{serde}"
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
version = "{serde}"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "{checksum}"
"""


class VersionBumpOnlyTests(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.repo = Path(self.dir.name)
        self.git("init", "-q")
        self.git("config", "user.email", "ci@example.invalid")
        self.git("config", "user.name", "ci")
        self.base = self.commit(version="1.0.0")

    def tearDown(self):
        self.dir.cleanup()

    def git(self, *args: str) -> str:
        return subprocess.run(["git", *args], cwd=self.repo, check=True, capture_output=True, text=True).stdout

    def commit(self, version: str, serde: str = "1.0.200", checksum: str = "aaaa", lock_version: str | None = None,
               extra: str = "") -> str:
        (self.repo / "Cargo.toml").write_text(MANIFEST.format(version=version, serde=serde) + extra)
        (self.repo / "Cargo.lock").write_text(LOCK.format(version=lock_version or version, serde=serde,
                                                          checksum=checksum))
        self.git("add", "-A")
        self.git("commit", "-q", "--allow-empty", "-m", version)
        return self.git("rev-parse", "HEAD").strip()

    def run_script(self, base: str, head: str) -> str:
        return subprocess.run(["python3", str(SCRIPT), base, head], cwd=self.repo, check=True,
                              capture_output=True, text=True).stdout.strip()

    def test_a_bare_version_bump_is_version_only(self):
        head = self.commit(version="1.0.1")
        self.assertEqual(self.run_script(self.base, head), "true")

    def test_no_change_is_version_only(self):
        head = self.commit(version="1.0.0")
        self.assertEqual(self.run_script(self.base, head), "true")

    def test_a_dependency_bump_is_not_version_only(self):
        head = self.commit(version="1.0.1", serde="1.0.201", checksum="bbbb")
        self.assertEqual(self.run_script(self.base, head), "false")

    def test_a_registry_package_version_alone_is_not_version_only(self):
        (self.repo / "Cargo.lock").write_text(LOCK.format(version="1.0.0", serde="1.0.999", checksum="aaaa"))
        self.git("commit", "-q", "-am", "lock only")
        head = self.git("rev-parse", "HEAD").strip()
        self.assertEqual(self.run_script(self.base, head), "false")

    def test_another_manifest_change_is_not_version_only(self):
        head = self.commit(version="1.0.1", extra='\n[profile.release]\nlto = true\n')
        self.assertEqual(self.run_script(self.base, head), "false")

    def test_an_unknown_base_is_not_version_only(self):
        head = self.commit(version="1.0.1")
        self.assertEqual(self.run_script("0" * 40, head), "false")


if __name__ == "__main__":
    unittest.main()
