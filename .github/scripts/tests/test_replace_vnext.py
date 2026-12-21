"""Tests for .github/scripts/replace_vnext.py, on a throwaway directory."""

import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parents[1] / "replace_vnext.py"


class ReplaceVnextTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name)
        self.write("docs/roadmap.md", "Done in vNEXT. Write `vNEXT` for the next release.\n")
        self.write("site/src/content/docs/project/roadmap.md", "Shipped in vNEXT.\n")
        self.write("README.md", "Since vNEXT.\n")
        self.write("crates/edgewit/src/main.rs", '// vNEXT\nconst V: &str = "vNEXT";\n')
        self.write("CHANGELOG.md", "vNEXT\n")

    def tearDown(self):
        self.tmp.cleanup()

    def write(self, path, text):
        file = self.root / path
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_text(text)

    def read(self, path):
        return (self.root / path).read_text()

    def run_script(self, *args):
        return subprocess.run([sys.executable, "-I", str(SCRIPT), *args], cwd=self.root, capture_output=True,
                              text=True)

    def test_replaces_the_placeholder_in_docs_the_site_and_readmes(self):
        result = self.run_script("1.2.0")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.read("docs/roadmap.md"), "Done in 1.2.0. Write `vNEXT` for the next release.\n")
        self.assertEqual(self.read("site/src/content/docs/project/roadmap.md"), "Shipped in 1.2.0.\n")
        self.assertEqual(self.read("README.md"), "Since 1.2.0.\n")
        self.assertEqual(sorted(result.stdout.split()),
                         ["README.md", "docs/roadmap.md", "site/src/content/docs/project/roadmap.md"])

    def test_never_touches_code_or_other_files(self):
        self.run_script("1.2.0")
        self.assertEqual(self.read("crates/edgewit/src/main.rs"), '// vNEXT\nconst V: &str = "vNEXT";\n')
        self.assertEqual(self.read("CHANGELOG.md"), "vNEXT\n")

    def test_rejects_anything_but_a_version(self):
        self.assertEqual(self.run_script("v1.2.0").returncode, 2)
        self.assertEqual(self.run_script().returncode, 2)
        self.assertEqual(self.read("docs/roadmap.md"), "Done in vNEXT. Write `vNEXT` for the next release.\n")


if __name__ == "__main__":
    unittest.main()
