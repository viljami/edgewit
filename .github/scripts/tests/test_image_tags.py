"""Tests for .github/scripts/image_tags.py."""

import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from image_tags import image_tags  # noqa: E402

SHA = "0123456789abcdef"
REMOTE = "\n".join(f"{SHA}\trefs/tags/{tag}" for tag in (
    "v3.9.0", "v4.0.0", "v4.0.0^{}", "v4.0.1", "v4.1.0", "v4.10.0", "v5.0.0-alpha.1", "nightly"))


class ImageTagsTest(unittest.TestCase):
    def test_a_branch_publishes_its_name(self):
        self.assertEqual(image_tags("refs/heads/main", SHA, REMOTE), ["main", "sha-0123456"])
        self.assertEqual(image_tags("refs/heads/claude/x", SHA, REMOTE), ["claude-x", "sha-0123456"])

    def test_the_newest_release_takes_every_tag(self):
        self.assertEqual(image_tags("refs/tags/v4.10.0", SHA, REMOTE), ["sha-0123456", "4.10.0", "4.10", "latest"])

    def test_the_newest_patch_of_an_older_minor_takes_x_y_only(self):
        self.assertEqual(image_tags("refs/tags/v4.0.1", SHA, REMOTE), ["sha-0123456", "4.0.1", "4.0"])

    def test_an_older_patch_moves_nothing(self):
        self.assertEqual(image_tags("refs/tags/v4.0.0", SHA, REMOTE), ["sha-0123456", "4.0.0"])

    def test_a_prerelease_takes_only_its_own_tag(self):
        self.assertEqual(image_tags("refs/tags/v5.0.0-alpha.1", SHA, REMOTE), ["sha-0123456", "5.0.0-alpha.1"])

    def test_another_ref_is_refused(self):
        with self.assertRaises(ValueError):
            image_tags("refs/tags/nightly", SHA, REMOTE)


if __name__ == "__main__":
    unittest.main()
