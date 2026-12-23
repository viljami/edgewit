"""Tests for .github/scripts/mutants_report.py, with the GitHub API replaced by a recorder."""

import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import mutants_report  # noqa: E402


class MutantsReportTest(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.directory = Path(directory.name)

    def job(self, name, part, planned, **outcomes):
        out = self.directory / name / part / "mutants.out"
        out.mkdir(parents=True)
        (out / "mutants.json").write_text(json.dumps([{}] * planned))
        for outcome, mutants in outcomes.items():
            (out / f"{outcome}.txt").write_text("".join(f"{mutant}\n" for mutant in mutants))

    def comment(self):
        return mutants_report.comment(self.directory, "https://ci/7")

    def test_the_survivors_of_all_jobs_are_listed_with_the_changed_code_first(self):
        self.job("libs-0", "changed", 4, caught=["a", "b"], missed=["wal.rs:1"], unviable=["c"])
        self.job("api-0", "changed", 3, missed=["bulk.rs:9"], timeout=["d"])
        self.job("api-0", "share", 2, missed=["cat.rs:3"], caught=["e"])

        text = self.comment()

        order = [text.index(part) for part in ("last day's", "`bulk.rs:9`", "`wal.rs:1`", "tonight's", "`cat.rs:3`")]
        self.assertEqual(order, sorted(order))
        self.assertIn("2 of 5 mutants survived; no time for 1 more.", text)
        self.assertIn("1 of 2 mutants survived; no time for 0 more.", text)
        self.assertIn("https://ci/7", text)

    def test_a_night_without_survivors_says_nothing(self):
        self.job("libs-0", "share", 2, caught=["a"], timeout=["b"])
        self.assertIsNone(self.comment())

    def test_a_mutant_the_comparison_with_opensearch_noticed_is_caught(self):
        self.job("libs-0", "share", 4, caught=["a"], missed=["slice.rs:1", "wal.rs:2"], compat=["slice.rs:1"])

        text = self.comment()

        self.assertNotIn("slice.rs:1", text)
        self.assertIn("- `wal.rs:2`", text)
        self.assertIn("1 of 3 mutants survived; no time for 1 more.", text)

    def test_a_long_list_is_cut_at_a_line_and_links_the_run(self):
        missed = [f"crates/edgewit-core/src/wal.rs:{n}: replace + with -" for n in range(3000)]
        self.job("libs-0", "share", 3000, missed=missed)

        text = self.comment()

        self.assertLess(len(text), 65_536)
        *listed, _, last = text.splitlines()
        self.assertTrue(listed[-1].endswith("with -`"), listed[-1])
        self.assertIn("https://ci/7", last)

    def posted(self, *issues):
        writes = []

        def api(path, body=None):
            if body is None:
                return list(issues)
            writes.append(path)
            return {"number": 12}

        with mock.patch.object(mutants_report, "api", api):
            mutants_report.post("text")
        return writes

    def test_the_comment_goes_on_the_open_issue_or_a_new_one(self):
        known = {"title": mutants_report.TITLE, "number": 5}
        self.assertEqual(self.posted({"title": "other", "number": 4}, known), ["issues/5/comments"])
        self.assertEqual(self.posted(), ["issues", "issues/12/comments"])


if __name__ == "__main__":
    unittest.main()
