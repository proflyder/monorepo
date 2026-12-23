from __future__ import annotations

import concurrent.futures
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

TOOLS = Path(__file__).resolve().parent
STUBS = {
    "numpy": "",
    "scipy/ndimage": "binary_closing = binary_opening = None\n",
    "faster_whisper": "WhisperModel = None\n",
}


def scripts() -> list[Path]:
    found = [path for path in TOOLS.glob("*/*.py") if not path.name.startswith("test_")]
    return sorted(path for path in found if "argparse" in path.read_text())


class HelpTest(unittest.TestCase):
    def test_every_tool_describes_itself(self):
        with tempfile.TemporaryDirectory() as stubs:
            for name, text in STUBS.items():
                module = Path(stubs, f"{name}.py")
                module.parent.mkdir(exist_ok=True)
                module.write_text(text)

            def run_help(script: Path) -> subprocess.CompletedProcess:
                return subprocess.run(
                    [sys.executable, str(script), "--help"],
                    env={"PYTHONPATH": stubs, "COLUMNS": "200"},
                    capture_output=True,
                    text=True,
                    check=False,
                )

            with concurrent.futures.ThreadPoolExecutor(4) as pool:
                results = list(zip(scripts(), pool.map(run_help, scripts())))
        self.assertGreater(len(results), 10)
        for script, result in results:
            with self.subTest(script.name):
                self.assertEqual(result.returncode, 0, result.stderr)
                description = result.stdout.split("\n\n")[1]
                self.assertFalse(description.startswith(("options:", "positional")), result.stdout)


if __name__ == "__main__":
    unittest.main()
