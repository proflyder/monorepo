#!/usr/bin/env python3
from __future__ import annotations

import os
import shutil
import subprocess
import tempfile
import time
import unittest
from pathlib import Path

STATION = Path(__file__).resolve().parents[1]
APPLIED = STATION / "configs/station-applied"
START = STATION / "ble-gateway/station/start.sh"
DUMP = STATION / "configs/dump-station.sh"
ROOTS = ("/data/", "/etc/", "/system/", "/bkupgrade", "/proc/sys/", "/var/run/")
LIMIT = 1048576


class StationBootTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.device = Path(tmp.name).resolve()
        self.quasar = self.device / "data/quasar"
        self.gateway = self.quasar / "ble-gateway"
        self.bin = self.device / "bin"
        for path in (self.gateway, self.bin, self.device / "etc/init.d", self.device / "var/run",
                     self.device / "system/vendor/quasar", self.device / "proc/sys/vm", self.device / "bkupgrade"):
            path.mkdir(parents=True)
        for name in ("mount", "sync", "iptables", "ip6tables", "pidof", "ps", "pkill", "route", "start-stop-daemon"):
            self.stub(self.bin / name, "exit 1")
        self.stub(self.bin / "sleep", "kill $PPID")

    def stub(self, path: Path, body: str):
        path.write_text(f"#!/bin/sh\n{body}\n")
        path.chmod(0o755)

    def run_on_device(self, script: Path, *args: str) -> None:
        text = script.read_text()
        for root in ROOTS:
            text = text.replace(root, f"{self.device}{root}")
        copy = self.device / script.name
        copy.write_text(text)
        subprocess.run(
            ["/bin/sh", str(copy), *args],
            env={**os.environ, "PATH": f"{self.bin}:{os.environ['PATH']}"},
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            timeout=30,
            check=False,
        )

    def appears(self, path: Path) -> bool:
        deadline = time.monotonic() + 3
        while not path.exists() and time.monotonic() < deadline:
            time.sleep(0.02)
        return path.exists()

    def test_a_reused_pid_does_not_keep_the_gateway_down(self):
        started = self.device / "started"
        self.stub(self.gateway / "ble-gateway", f"touch '{started}'")
        (self.device / "var/run/ble-gateway.pid").write_text(str(os.getpid()))
        self.run_on_device(START)
        self.assertTrue(self.appears(started))

    def test_a_running_gateway_is_not_started_twice(self):
        started = self.device / "started"
        self.stub(self.gateway / "ble-gateway", f"touch '{started}'")
        self.stub(self.bin / "pidof", "exit 0")
        self.run_on_device(START)
        time.sleep(0.2)
        self.assertFalse(started.exists())

    def test_the_keeper_rotates_both_gateway_logs(self):
        logs = [self.gateway / name for name in ("ble-gateway.log", "ble-gateway.out")]
        for log in logs:
            log.write_bytes(b"x" * (LIMIT + 1))
        self.run_on_device(APPLIED / "rootkeeper.sh")
        for log in logs:
            self.assertEqual(log.stat().st_size, 0)
            self.assertEqual(log.with_name(f"{log.name}.1").stat().st_size, LIMIT + 1)

    def test_only_a_boot_starts_the_keeper(self):
        started = self.device / "keeper"
        self.stub(self.quasar / "rootkeeper.sh", f"touch '{started}'")
        self.run_on_device(APPLIED / "onboot.sh", "stop")
        time.sleep(0.2)
        self.assertFalse(started.exists())
        self.run_on_device(APPLIED / "onboot.sh", "start")
        self.assertTrue(self.appears(started))

    def test_the_repaired_chrony_config_is_the_reference_file(self):
        shutil.copy(APPLIED / "chrony.conf", self.quasar)
        config = self.device / "etc/chrony.conf"
        config.write_text("server ntp.yantp.net iburst\n")
        self.run_on_device(APPLIED / "yandex-block.sh")
        self.assertEqual(config.read_text(), (APPLIED / "chrony.conf").read_text())

    def test_the_dump_needs_an_address_and_uses_only_that_device(self):
        calls = self.device / "calls"
        self.stub(self.bin / "adb", f"echo \"$*\" >> '{calls}'")
        for serial in ("", "192.0.2.13:5555"):
            env = {**os.environ, "ADB": str(self.bin / "adb"), "OUT": str(self.device / "dump"), "SERIAL": serial}
            subprocess.run(["bash", str(DUMP)], env=env, capture_output=True, timeout=60, check=False)
            self.assertEqual(calls.exists(), bool(serial))
        lines = calls.read_text().splitlines()
        self.assertEqual(lines[0], "connect 192.0.2.13:5555")
        self.assertTrue(all(line.startswith("-s 192.0.2.13:5555 ") for line in lines[1:]), lines)
        self.assertGreater(len(lines), 10)


if __name__ == "__main__":
    unittest.main()
