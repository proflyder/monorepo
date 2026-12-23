from __future__ import annotations

import os
import shutil
import signal
import subprocess
import tempfile
import unittest
from pathlib import Path

STATION = Path(__file__).resolve().parents[1]
KIT = STATION / "tools/quasar-root-kit"
APPLIED = STATION / "configs/station-applied"
STATUS = STATION / "scripts/station-status.sh"
RESTORE = STATION / "scripts/restore-ota-fortress.sh"
RESTORED = ("activate_adb.sh", "device_ota_update.sh", "ota_script.pub", "launch.json", "onboot.sh")
DEVICE_DIRS = ("system/vendor/quasar", "data/quasar", "data/local/tmp")
OLD_KEEPER = "#!/bin/sh\nwhile :; do sleep 60; done\n"
STOCK = "#!/bin/sh\necho stock\n"

FAKE_ADB = """#!/usr/bin/env bash
[[ "$1" == -s ]] && shift 2
on_device() { sed -E "s#/(system/vendor/quasar|data/quasar|data/local/tmp)#$DEVICE/\\\\1#g" <<< "$1"; }
case "$1" in
  shell) shift; exec bash -c "$(on_device "$*")" ;;
  push) cp "$2" "$(on_device "$3")" ;;
esac
"""
STUBS = {
    "adb": FAKE_ADB,
    "id": "#!/bin/sh\necho 'uid=0(root)'\n",
    "sha256sum": "#!/bin/sh\nopenssl dgst -sha256 -r \"$1\"\n",
    "hostname": "#!/bin/sh\necho 192.0.2.5\n",
    "ps": "#!/bin/sh\n[ ! -f \"$DEVICE/keeper-started\" ] || echo '99999999 root sh /data/quasar/rootkeeper.sh'\n",
    "setsid": "#!/bin/sh\ncat \"$2\" > \"$DEVICE/keeper-started\"\n",
    "sed": "#!/bin/sh\n[ \"$1\" = -i ] || exec /usr/bin/sed \"$@\"\n"
    "/usr/bin/sed \"$2\" \"$3\" > \"$3.new\" && cat \"$3.new\" > \"$3\" && rm \"$3.new\"\n",
    "reboot": "#!/bin/sh\ntouch \"$DEVICE/rebooted\"\n",
    "timeout": "#!/bin/sh\nshift\nexit 0\n",
}
SILENT = ("ip", "dig", "avahi-browse", "mount", "pidof", "sleep", "nc", "ipconfig", "iptables", "fw_printenv")


class StationRootTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        self.device = self.root / "device"
        for name in DEVICE_DIRS:
            (self.device / name).mkdir(parents=True)
        self.quasar = self.device / "system/vendor/quasar"
        for name in ("activate_adb.sh", "device_ota_update.sh"):
            (self.quasar / name).write_text(STOCK)
        (self.quasar / "onboot.sh").write_text("#!/bin/sh\n")
        (self.quasar / "ota_script.pub").write_text("stock key\n")
        shutil.copy(APPLIED / "launch.json", self.quasar / "launch.json")
        self.keeper = self.device / "data/quasar/rootkeeper.sh"

        lab = self.root / "lab/mitm"
        lab.mkdir(parents=True)
        shutil.copy(KIT / "station-root.sh", lab)
        shutil.copytree(APPLIED, lab / "station-applied")
        self.script = lab / "station-root.sh"
        self.bin = self.root / "bin"
        self.bin.mkdir()
        for name, text in {**STUBS, **dict.fromkeys(SILENT, "#!/bin/sh\nexit 0\n")}.items():
            (self.bin / name).write_text(text)
            (self.bin / name).chmod(0o755)
        platform_tools = self.root / "lab/tools/platform-tools"
        platform_tools.mkdir(parents=True)
        shutil.copy(self.bin / "adb", platform_tools / "adb")

    def run_script(self, script: Path, *args: str) -> str:
        result = subprocess.run(
            ["bash", str(script), *args],
            env={
                **os.environ,
                "PATH": f"{self.bin}:{os.environ['PATH']}",
                "DEVICE": str(self.device),
                "HOME": str(self.root),
                "COLUMN_IP": "192.0.2.13",
                "STATION_IP": "192.0.2.13",
                "ROUTER": "192.0.2.1",
            },
            stdin=subprocess.DEVNULL,
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertNotIn("[NO]", result.stdout.replace("[NO]\033[0m pub not swapped", ""), result.stderr)
        return result.stdout

    def assert_applied(self, name: str, path: Path):
        self.assertEqual(path.read_text(), (APPLIED / name).read_text())
        self.assertTrue(os.access(path, os.X_OK))

    def test_fortress_installs_the_applied_files(self):
        self.keeper.write_text(OLD_KEEPER)
        self.run_script(self.script, "--fortress")
        self.assert_applied("activate_adb.sh", self.quasar / "activate_adb.sh")
        self.assertEqual((self.quasar / "activate_adb.sh.orig").read_text(), STOCK)
        self.assert_applied("rootkeeper.sh", self.keeper)
        self.assertEqual((self.device / "keeper-started").read_text(), (APPLIED / "rootkeeper.sh").read_text())
        self.assertEqual(list((self.device / "data/local/tmp").iterdir()), [])

    def test_ota_block_installs_the_applied_file_and_can_be_undone(self):
        self.run_script(self.script, "--ota-off")
        self.assert_applied("device_ota_update.sh", self.quasar / "device_ota_update.sh")
        self.assertIn("OTA UNBLOCKED", self.run_script(self.script, "--ota-on"))
        self.assertEqual((self.quasar / "device_ota_update.sh").read_text(), STOCK)

    def test_status_recognises_the_applied_files(self):
        before = self.run_script(self.script, "--status")
        self.assertIn("adbd-fortress: off", before)
        self.assertIn("OTA block: off", before)
        self.run_script(self.script, "--fortress")
        self.run_script(self.script, "--ota-off")
        after = self.run_script(self.script, "--status")
        self.assertIn("adbd-fortress: ON", after)
        self.assertIn("OTA block: ON", after)
        self.assertIn("rootkeeper in /data: in place", after)
        self.assertIn("ALIVE and protected", self.run_script(self.script, "--router-off"))
        self.keeper.write_text(OLD_KEEPER)
        self.assertIn("older version", self.run_script(self.script, "--status"))

    def test_station_status_recognises_the_applied_files(self):
        report = self.run_script(STATUS)
        self.assertIn("ota applier: NOT THE APPLIED FILE", report)
        self.assertIn("adb wrapper: NOT THE APPLIED FILE", report)
        for name in ("activate_adb.sh", "device_ota_update.sh"):
            shutil.copy(APPLIED / name, self.quasar / name)
        report = self.run_script(STATUS)
        self.assertIn("ota applier: BLOCKED", report)
        self.assertIn("adb wrapper: FORTRESS", report)

    def test_the_rollback_restores_every_original_and_stops_only_the_keeper(self):
        for name in RESTORED:
            (self.quasar / f"{name}.orig").write_text(f"stock {name}\n")
        self.keeper.write_text(OLD_KEEPER)
        keeper = subprocess.Popen(["/bin/sleep", "60"])
        self.addCleanup(keeper.wait)
        self.addCleanup(keeper.kill)
        (self.bin / "ps").write_text(f"#!/bin/sh\necho '{keeper.pid} root sh /data/quasar/rootkeeper.sh'\n")
        self.assertIn("restored + reboot sent", self.run_script(RESTORE, "--yes"))
        self.assertEqual(keeper.wait(5), -signal.SIGTERM)
        for name in RESTORED:
            self.assertEqual((self.quasar / name).read_text(), f"stock {name}\n")
        self.assertFalse(self.keeper.exists())
        self.assertTrue((self.device / "rebooted").exists())

    def test_the_rollback_touches_nothing_when_an_original_is_missing(self):
        for name in RESTORED[:-1]:
            (self.quasar / f"{name}.orig").write_text(f"stock {name}\n")
        self.keeper.write_text(OLD_KEEPER)
        before = {name: (self.quasar / name).read_text() for name in RESTORED}
        self.assertNotIn("restored", self.run_script(RESTORE, "--yes"))
        self.assertEqual({name: (self.quasar / name).read_text() for name in RESTORED}, before)
        self.assertTrue(self.keeper.exists())
        self.assertFalse((self.device / "rebooted").exists())

    def test_fortress_can_be_removed_and_saves_the_boot_script(self):
        self.run_script(self.script, "--fortress")
        self.assertEqual((self.quasar / "onboot.sh.orig").read_text(), "#!/bin/sh\n")
        self.assertIn("rootkeeper.sh", (self.quasar / "onboot.sh").read_text())
        self.assertIn("keeper removed", self.run_script(self.script, "--fortress-off"))
        self.assertFalse(self.keeper.exists())
        self.assertEqual((self.quasar / "onboot.sh").read_text(), "#!/bin/sh\n")

    def test_an_exported_kit_carries_the_applied_files(self):
        for name in ("server.py", "rules.json", "chain.pem"):
            shutil.copy(KIT / name, self.script.parent)
        (self.script.parent / "leaf.key").write_text("test\n")
        self.run_script(self.script, "--export")
        archive = next(self.root.glob("yndx_export_*.tar.gz"))
        listing = subprocess.run(["tar", "-tzf", str(archive)], capture_output=True, text=True, check=True).stdout
        for name in ("activate_adb.sh", "device_ota_update.sh", "rootkeeper.sh"):
            self.assertIn(f"yndx/mitm/station-applied/{name}", listing)


if __name__ == "__main__":
    unittest.main()
