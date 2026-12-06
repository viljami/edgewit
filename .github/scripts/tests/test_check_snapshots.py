"""Tests for .github/scripts/check-snapshots.sh, on throwaway git repositories.

Run: python3 -m unittest discover -s .github/scripts/tests
"""

from __future__ import annotations

import subprocess
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parents[1] / "check-snapshots.sh"
SNAPS = "crates/e2e/tests/compat/snapshots"


class CheckSnapshotsTests(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.repo = Path(self.dir.name)
        subprocess.run(["git", "init", "-q"], cwd=self.repo, check=True)
        self.write("crates/e2e/tests/compat/root.rs", """
#[rstest]
async fn t001_ac1_cluster_info_is_documented() {
    assert_json_snapshot!("t001_ac1_cluster_info", body);
}
async fn f2_pretty_rejects(value: &str) {
    insta::with_settings!({ snapshot_suffix => value }, { assert_json_snapshot!(body); });
}
""")

    def tearDown(self):
        self.dir.cleanup()

    def write(self, path: str, text: str) -> None:
        file = self.repo / path
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_text(text)
        subprocess.run(["git", "add", path], cwd=self.repo, check=True)

    def snap(self, name: str, source: str = "crates/e2e/tests/compat/root.rs") -> None:
        self.write(f"{SNAPS}/{name}.snap", f"---\nsource: {source}\nexpression: body\n---\n{{}}\n")

    def check(self) -> subprocess.CompletedProcess:
        return subprocess.run(["bash", str(SCRIPT)], cwd=self.repo, capture_output=True, text=True, check=False)

    def test_snapshots_named_by_string_function_suffix_or_counter_pass(self):
        self.snap("compat__root__t001_ac1_cluster_info")
        self.snap("compat__root__f2_pretty_rejects@yes")
        self.snap("compat__root__f2_pretty_rejects-2")
        result = self.check()
        self.assertEqual(result.returncode, 0, result.stdout)

    def test_snapshot_of_a_renamed_test_fails(self):
        self.snap("compat__root__t001_ac9_gone")
        result = self.check()
        self.assertEqual(result.returncode, 1)
        self.assertIn("compat__root__t001_ac9_gone.snap", result.stdout)

    def test_snapshot_whose_source_file_is_gone_fails(self):
        self.snap("compat__health__t001_ac1_cluster_info", source="crates/e2e/tests/compat/health.rs")
        result = self.check()
        self.assertEqual(result.returncode, 1)
        self.assertIn("compat__health__t001_ac1_cluster_info.snap", result.stdout)

    def test_a_name_that_only_prefixes_another_does_not_count(self):
        self.snap("compat__root__t001_ac1_cluster")
        self.assertEqual(self.check().returncode, 1)

    def test_pending_snapshots_still_fail(self):
        self.write(f"{SNAPS}/compat__root__x.snap.new", "")
        result = self.check()
        self.assertEqual(result.returncode, 1)
        self.assertIn("Pending snapshots", result.stdout)


if __name__ == "__main__":
    unittest.main()
