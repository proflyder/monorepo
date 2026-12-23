#!/usr/bin/env python3

from __future__ import annotations

import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

TOOLS = Path(__file__).resolve().parent
PACKAGES = {
    "aioesphomeapi": (
        "APIClient MediaPlayerCommand MediaPlayerState UpdateCommand "
        "VoiceAssistantEventType VoiceAssistantTimerEventType"
    ),
}
DESCRIPTIONS = {
    "deconz_read.py": "Read the state and network parameters of a deCONZ server",
    "esphome_check.py": "Check the ESPHome API of a station",
    "ha_firmware_deploy.py": "",
}


class HelpTest(unittest.TestCase):
    def test_every_tool_prints_its_help(self):
        with tempfile.TemporaryDirectory() as stubs:
            for package, names in PACKAGES.items():
                Path(stubs, f"{package}.py").write_text("".join(f"{name} = None\n" for name in names.split()))
            for name, description in DESCRIPTIONS.items():
                with self.subTest(name):
                    result = subprocess.run(
                        [sys.executable, str(TOOLS / name), "--help"],
                        env={"PYTHONPATH": stubs, "COLUMNS": "200"},
                        capture_output=True,
                        text=True,
                        check=False,
                    )
                    self.assertEqual(result.returncode, 0, result.stderr)
                    self.assertIn(description, result.stdout)


if __name__ == "__main__":
    unittest.main()
