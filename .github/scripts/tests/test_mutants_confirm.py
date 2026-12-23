"""Tests for .github/scripts/mutants_confirm.py, without a build or a server."""

import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import mutants_confirm  # noqa: E402


def span(start, end):
    return {"start": dict(zip(("line", "column"), start)), "end": dict(zip(("line", "column"), end))}


class MutantsConfirmTest(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.directory = Path(directory.name)
        self.source = self.directory / "lib.rs"
        self.source.write_text("a < b\nc && d\n")

    def confirm(self, answers, minutes="5", missed=("less", "and")):
        """Runs the script on mutants of `source`; `answers` says whether the comparison passes on each text of it."""
        mutants = [
            {"name": "less", "file": str(self.source), "span": span((1, 3), (1, 4)), "replacement": "<="},
            {"name": "and", "file": str(self.source), "span": span((2, 3), (2, 5)), "replacement": "||"},
        ]
        (self.directory / "mutants.json").write_text(json.dumps(mutants))
        (self.directory / "missed.txt").write_text("".join(f"{name}\n" for name in missed))
        with (
            mock.patch.object(mutants_confirm, "passes", lambda: answers[self.source.read_text()]),
            mock.patch.object(mutants_confirm.subprocess, "run"),
            mock.patch.object(sys, "argv", ["mutants_confirm.py", str(self.directory), minutes]),
        ):
            status = mutants_confirm.main()
        self.assertEqual(self.source.read_text(), "a < b\nc && d\n")
        noticed = self.directory / "compat.txt"
        return status, noticed.read_text().splitlines() if noticed.exists() else []

    def test_only_the_mutants_the_comparison_fails_on_are_noticed(self):
        answers = {"a < b\nc && d\n": True, "a <= b\nc && d\n": True, "a < b\nc || d\n": False}
        self.assertEqual(self.confirm(answers), (0, ["and"]))

    def test_nothing_is_noticed_when_the_comparison_fails_without_a_mutant(self):
        self.assertEqual(self.confirm({"a < b\nc && d\n": False}), (1, []))

    def test_a_mutant_there_is_no_time_for_stays_missed(self):
        self.assertEqual(self.confirm({"a < b\nc && d\n": True}, minutes="-1"), (0, []))

    def test_without_survivors_nothing_is_built(self):
        self.assertEqual(self.confirm({}, missed=()), (0, []))

    def test_a_mutant_can_span_lines_with_other_than_ascii_characters(self):
        text = "// é\nfn f() {\n    1\n}\n"
        self.assertEqual(mutants_confirm.mutated(text, span((3, 5), (4, 1)), "2\n"), "// é\nfn f() {\n    2\n}\n")


if __name__ == "__main__":
    unittest.main()
