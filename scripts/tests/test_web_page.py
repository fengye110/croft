"""croft web's page (#342): the terminal model's tests.

The model's tests are JavaScript (web_term_test.js) and run under node when
node is on PATH, as it is on CI's runners. Icons now reach the page as inline
pictures, so there is no icon font left to check (docs/ICONS.md).
"""

import shutil
import subprocess
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent


class TerminalModel(unittest.TestCase):
    @unittest.skipUnless(shutil.which("node"), "node is not installed")
    def test_the_terminal_model_passes_its_tests(self):
        r = subprocess.run(
            ["node", str(ROOT / "scripts" / "tests" / "web_term_test.js")],
            capture_output=True,
            text=True,
        )
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)


if __name__ == "__main__":
    unittest.main()
