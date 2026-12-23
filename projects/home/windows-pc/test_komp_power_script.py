#!/usr/bin/env python3
from __future__ import annotations

import re
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
SCRIPT = HERE / "komp-power.ps1"
INSTALL = HERE / "install-lock-task.ps1"
LIGHT = HERE / "install-light.ps1"


class KompPowerAllowlistTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.raw = SCRIPT.read_bytes()
        cls.text = cls.raw.decode("utf-8-sig")

    def test_script_exists_and_is_utf8_with_bom(self):
        self.assertTrue(SCRIPT.is_file())
        self.assertTrue(self.raw.startswith(b"\xef\xbb\xbf"), "komp-power.ps1 must be UTF-8 with BOM")

    def test_reads_the_original_ssh_command(self):
        self.assertIn("$env:SSH_ORIGINAL_COMMAND", self.text)

    def test_only_the_documented_words_are_compared(self):
        comparisons = re.findall(r"-ceq\s+'([^']*)'", self.text)
        self.assertEqual(
            comparisons,
            ["shutdown", "cancel", "lock", "light-on", "light-off", "light-status", "status"],
        )
        self.assertNotRegex(self.text, r"-i?eq\s")

    def test_shutdown_actions_are_exactly_the_two_documented_ones(self):
        self.assertIn("/s /t 60", self.text)
        self.assertIn("/c 'Рикардо: выключение через минуту'", self.text)
        self.assertIn("& shutdown.exe /a", self.text)
        self.assertIn("exit 1", self.text)
        self.assertRegex(self.text, r"\[Console\]::Error\.WriteLine\('komp-power: ")

    def test_lock_runs_only_the_fixed_scheduled_task(self):
        self.assertIn(r"& schtasks.exe /run /tn '\Home\KompLock'", self.text)
        code = re.sub(r"<#.*?#>", "", self.text, flags=re.S)
        code = "\n".join(line for line in code.splitlines() if not line.lstrip().startswith("#"))
        self.assertNotIn("LockWorkStation", code)
        self.assertNotIn("rundll32", code)
        self.assertEqual(self.text.count("schtasks.exe"), 1)

    def test_status_reports_the_lock_state_without_any_execution(self):
        self.assertIn("Get-Process -Name LogonUI", self.text)
        self.assertIn("Get-Process -Name explorer", self.text)
        self.assertIn("'locked'", self.text)
        self.assertIn("'unlocked'", self.text)
        status = self.text.split("if ($requested -ceq 'status')", 1)[1]
        status = status.split("[Console]::Error", 1)[0]
        self.assertIn("exit 0", status)
        self.assertNotIn("Write-Output", status)
        self.assertNotIn("schtasks", status)
        self.assertNotIn("shutdown", status)
        self.assertNotIn("ssh", status.lower())

    def test_light_words_only_run_the_installed_helper_with_fixed_arguments(self):
        text = self.text.replace("\r\n", "\n")
        for word, action in (("light-on", "on"), ("light-off", "off"), ("light-status", "status")):
            self.assertIn(f"if ($requested -ceq '{word}') {{\n    Invoke-KompLight '{action}'\n}}", text)
        self.assertEqual(text.count("& $LightHelper $Action"), 1)
        self.assertIn(r"Join-Path $env:ProgramFiles 'Home\KompLight'", text)
        self.assertNotIn("& $requested", text)

    def test_light_helper_is_refused_before_it_runs_when_others_can_write_it(self):
        body = self.text.split("function Invoke-KompLight", 1)[1].split("$requested =", 1)[0]
        run = body.index("& $LightHelper")
        for guard in (
            "[IO.File]::Exists($LightHelper)",
            "[IO.Directory]::GetAccessControl($LightDir)",
            "[IO.File]::GetAccessControl($LightHelper)",
            "if (-not $trusted)",
        ):
            self.assertLess(body.index(guard), run)
        self.assertEqual(body.count("exit 1"), 2)
        self.assertIn("exit $LASTEXITCODE", body)
        mask = int(re.search(r"\$WriteMask = (0x[0-9A-F]+)", self.text).group(1), 16)
        read_and_execute = 0x1200A9
        self.assertEqual(mask & read_and_execute, 0)
        for right in (0x2, 0x4, 0x10, 0x40, 0x100, 0x10000, 0x40000, 0x80000, 0x10000000, 0x40000000):
            self.assertTrue(mask & right, hex(right))

    def test_install_script_creates_the_interactive_task(self):
        install = INSTALL.read_text(encoding="utf-8")
        self.assertIn("KompLock", install)
        self.assertIn(r"$TaskPath = '\Home\'", install)
        self.assertIn("rundll32.exe", install)
        self.assertIn("user32.dll,LockWorkStation", install)
        self.assertIn("-LogonType Interactive", install)
        self.assertIn("Register-ScheduledTask", install)
        self.assertNotIn("New-ScheduledTaskTrigger", install)

    def test_no_general_purpose_execution_surfaces(self):
        code = re.sub(r"<#.*?#>", "", self.text, flags=re.S)
        code = "\n".join(line for line in code.splitlines() if not line.lstrip().startswith("#"))
        code = code.lower()
        for forbidden in (
            "invoke-expression",
            "iex ",
            "start-process",
            "add-type",
            "new-object",
            "out-file",
            "set-content",
            "add-content",
            "-command",
            "cmd.exe",
            "read-host",
            "[scriptblock]",
            ".invoke(",
        ):
            self.assertNotIn(forbidden, code, f"unexpected execution surface: {forbidden}")


class LightHelperTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.text = LIGHT.read_text(encoding="ascii")
        cls.source = cls.text.split("$Source = @'\n", 1)[1].split("\n'@\n", 1)[0]
        cls.script = cls.text.replace(cls.source, "")

    def test_only_the_global_switch_commands_are_sent(self):
        commands = dict(re.findall(r"const byte (\w+) = (0x[0-9A-F]+);", self.source))
        self.assertEqual(
            commands,
            {"ReportId": "0x01", "ReadCommand": "0xBA", "WriteCommand": "0xBB", "ReplyHeader": "0x5A"},
        )
        self.assertEqual(
            set(re.findall(r"Exchange\(stream, (\w+),", self.source)), {"ReadCommand", "WriteCommand"}
        )
        self.assertEqual(self.source.count("WriteAsync("), 1)
        for forbidden in ("Feature", "SetOutputReport", "DeviceIoControl", "WriteFile"):
            self.assertNotIn(forbidden, self.source)

    def test_device_is_found_by_ids_and_usage_not_by_a_fixed_path(self):
        self.assertIn('"vid_0db0&pid_0076"', self.source)
        self.assertIn("UsagePage = 0xFF00", self.source)
        self.assertIn("SetupDiEnumDeviceInterfaces", self.source)
        self.assertNotIn("hid#", self.source.lower())

    def test_replies_are_checked_and_a_change_is_read_back(self):
        self.assertIn("TimeoutMs = 1000", self.source)
        self.assertIn("reply[0] != ReportId || reply[1] != ReplyHeader", self.source)
        change = self.source.split("Exchange(stream, WriteCommand", 1)[1]
        self.assertLess(change.index("Exchange(stream, ReadCommand"), change.index("actual != wanted"))

    @unittest.skipUnless(shutil.which("pwsh"), "PowerShell is not installed")
    def test_scripts_parse_and_the_helper_compiles_as_csharp_5(self):
        check = """
$ErrorActionPreference = 'Stop'
foreach ($path in $args) {
    $tokens = $null
    $errors = $null
    [void][Management.Automation.Language.Parser]::ParseFile($path, [ref]$tokens, [ref]$errors)
    if ($errors.Count) { throw "${path}: $errors" }
}
$text = [IO.File]::ReadAllText($args[1])
$source = ($text -split "= @'\\n", 2)[1]
$source = ($source -split "\\n'@", 2)[0]
Add-Type -TypeDefinition $source -IgnoreWarnings -CompilerOptions '/langversion:5'
"""
        with tempfile.TemporaryDirectory() as folder:
            script = Path(folder) / "check.ps1"
            script.write_text(check, encoding="ascii")
            result = subprocess.run(
                ["pwsh", "-NoProfile", "-File", str(script), str(SCRIPT), str(LIGHT)],
                capture_output=True,
                text=True,
                timeout=120,
            )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_helper_directory_is_locked_before_the_helper_is_compiled(self):
        self.assertIn(r"Join-Path $env:ProgramFiles 'Home\KompLight'", self.script)
        self.assertNotIn("ProgramData", self.script)
        self.assertLess(self.script.index("'/inheritance:r'"), self.script.index("Add-Type"))
        self.assertEqual(
            set(re.findall(r"\*(S-1-[0-9-]+):", self.script)), {"S-1-5-18", "S-1-5-32-544"}
        )
        self.assertIn("#Requires -RunAsAdministrator", self.script)


if __name__ == "__main__":
    unittest.main()
