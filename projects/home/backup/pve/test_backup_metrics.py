from __future__ import annotations

import importlib.util
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

HERE = Path(__file__).resolve().parent
SPEC = importlib.util.spec_from_file_location("backup_metrics", HERE / "backup_metrics.py")
metrics = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = metrics
SPEC.loader.exec_module(metrics)


def completed(command: list[str], returncode: int = 0, stdout: str = "") -> subprocess.CompletedProcess:
    return subprocess.CompletedProcess(command, returncode, stdout, "")


SAMPLE = json.dumps(
    [
        {"vmid": 100, "ctime": 1700000000, "size": 1000, "volid": "backup:backup/vzdump-qemu-100-old.vma.zst"},
        {"vmid": 100, "ctime": 1700100000, "size": 2000, "volid": "backup:backup/vzdump-qemu-100-new.vma.zst"},
        {"vmid": 101, "ctime": 1700050000, "size": 3000, "volid": "backup:backup/vzdump-qemu-101.vma.zst"},
        {"vmid": 102, "ctime": 1700060000, "size": 4000, "volid": "backup:backup/vzdump-lxc-102.tar.zst"},
        {"vmid": 104, "ctime": 1690000000, "size": 5000, "volid": "backup:backup/vzdump-qemu-104.vma.zst"},
    ]
)

RESOURCES = json.dumps(
    [
        {"vmid": 100, "name": "haos", "type": "qemu"},
        {"vmid": 101, "name": "", "type": "qemu"},
        {"vmid": 102, "name": "vpn", "type": "lxc"},
    ]
)


JOBS = json.dumps([{"id": "nightly", "enabled": 1, "storage": "backup", "vmid": "100,101,102"}])


def is_jobs(command: list[str]) -> bool:
    return command[:3] == ["pvesh", "get", "/cluster/backup"]


def is_resources(command: list[str]) -> bool:
    return command[:3] == ["pvesh", "get", "/cluster/resources"]


class VzdumpMetricsTests(unittest.TestCase):
    def test_parse_array_object_and_json_lines(self) -> None:
        self.assertEqual(len(metrics.parse_pvesm_output(SAMPLE)), 5)
        wrapped = json.dumps({"data": json.loads(SAMPLE)})
        self.assertEqual(len(metrics.parse_pvesm_output(wrapped)), 5)
        lines = "\n".join(json.dumps(item) for item in json.loads(SAMPLE))
        self.assertEqual(len(metrics.parse_pvesm_output(lines)), 5)
        self.assertEqual(metrics.parse_pvesm_output("not json"), [])

    def test_newest_archive_per_guest_wins(self) -> None:
        guests = metrics.newest_per_guest(metrics.parse_pvesm_output(SAMPLE))
        self.assertEqual(sorted(guests), [100, 101, 102, 104])
        self.assertEqual(guests[100].ctime, 1700100000)
        self.assertEqual(guests[100].size, 2000)
        self.assertIn("100-new", guests[100].volid)

    def test_guest_name_from_qm_and_pct_config(self) -> None:
        self.assertEqual(metrics.parse_guest_name("cores: 2\nname: haos\n"), "haos")
        self.assertEqual(metrics.parse_guest_name("hostname: vpn\n"), "vpn")
        self.assertEqual(metrics.parse_guest_name("cores: 2\n"), "")

    def test_guest_name_falls_back_to_notes_file(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            archive = Path(tmp) / "vzdump-qemu-100.vma.zst"
            archive.write_bytes(b"x")
            archive.with_name(archive.name + ".notes").write_text("haos guest\n", encoding="utf-8")

            def runner(command: list[str], timeout: int = 60) -> subprocess.CompletedProcess:
                if command[:2] == ["qm", "config"]:
                    return completed(command, 1)
                if command[:2] == ["pct", "config"]:
                    return completed(command, 1)
                if command[:2] == ["pvesm", "path"]:
                    return completed(command, 0, str(archive) + "\n")
                raise AssertionError(command)

            with patch.object(metrics, "run_command", side_effect=runner):
                self.assertEqual(metrics.guest_name(100, "backup:backup/x"), "haos guest")

    def test_render_escapes_label_values(self) -> None:
        guest = metrics.GuestBackup(100, 1700000000, 10, "v", 'we"ird\\name')
        text = metrics.render_metrics([guest])
        self.assertIn('guest="we\\"ird\\\\name"', text)
        self.assertIn('home_vzdump_last_backup_timestamp_seconds{vmid="100"', text)

    def test_main_writes_metrics_atomically(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            output = Path(tmp) / "node-exporter" / "vzdump.prom"

            def runner(command: list[str], timeout: int = 60) -> subprocess.CompletedProcess:
                if is_resources(command):
                    return completed(command, 0, RESOURCES)
                if is_jobs(command):
                    return completed(command, 0, JOBS)
                if command[:2] == ["pvesh", "get"] and command[2].endswith("/storage/backup/content"):
                    return completed(command, 0, SAMPLE)
                if command[:3] == ["qm", "config", "101"]:
                    return completed(command, 0, "name: lab-k3s\n")
                raise AssertionError(command)

            with patch.object(metrics, "run_command", side_effect=runner):
                code = metrics.main(["--storage", "backup", "--output", str(output)])
            self.assertEqual(code, 0)
            text = output.read_text(encoding="utf-8")
            self.assertIn('vmid="100",guest="haos"', text)
            self.assertIn('vmid="101",guest="lab-k3s"', text)
            self.assertIn('vmid="102",guest="vpn"', text)
            self.assertIn("home_vzdump_last_backup_bytes", text)
            self.assertNotIn('vmid="104"', text)
            self.assertEqual([item.name for item in output.parent.iterdir()], ["vzdump.prom"])

    def test_archives_of_deleted_guests_are_ignored(self) -> None:
        def runner(command: list[str], timeout: int = 60) -> subprocess.CompletedProcess:
            if is_resources(command):
                return completed(command, 0, json.dumps({"data": [{"vmid": 102, "name": "vpn"}]}))
            if is_jobs(command):
                return completed(command, 0, JOBS)
            if command[2].endswith("/storage/backup/content"):
                return completed(command, 0, SAMPLE)
            raise AssertionError(command)

        with patch.object(metrics, "run_command", side_effect=runner):
            guests = metrics.collect("backup")
        self.assertEqual([(item.vmid, item.guest) for item in guests], [(102, "vpn")])

    def test_archive_of_a_guest_outside_the_jobs_is_ignored(self) -> None:
        resources = json.dumps([*json.loads(RESOURCES), {"vmid": 104, "name": "node"}])

        def runner(command: list[str], timeout: int = 60) -> subprocess.CompletedProcess:
            if is_resources(command):
                return completed(command, 0, resources)
            if is_jobs(command):
                return completed(command, 0, JOBS)
            if command[2].endswith("/storage/backup/content"):
                return completed(command, 0, SAMPLE)
            return completed(command, 1)

        with patch.object(metrics, "run_command", side_effect=runner):
            guests = metrics.collect("backup")
        self.assertEqual([item.vmid for item in guests], [100, 101, 102])

    def test_scheduled_guests_follow_the_enabled_jobs_of_the_storage(self) -> None:
        cases = {
            '[{"vmid": "100, 104", "enabled": 1}]': {100, 104},
            '[{"vmid": "100"}, {"vmid": "101"}]': {100, 101},
            '[{"vmid": "100", "enabled": 0}]': set(),
            '[{"vmid": "100", "storage": "other"}]': set(),
            '[{"all": 1, "exclude": "104"}]': {100, 101},
            "[]": set(),
        }
        for jobs, expected in cases.items():
            with self.subTest(jobs=jobs), patch.object(
                metrics, "run_command", return_value=completed([], 0, jobs)
            ):
                self.assertEqual(metrics.scheduled_guests("backup", {100, 101, 104}), expected)

    def test_scheduled_guests_fail_when_the_jobs_cannot_be_read(self) -> None:
        with patch.object(metrics, "run_command", return_value=completed([], 1)):
            with self.assertRaises(RuntimeError):
                metrics.scheduled_guests("backup", {100})

    def test_only_deleted_guests_left_fails(self) -> None:
        def runner(command: list[str], timeout: int = 60) -> subprocess.CompletedProcess:
            if is_resources(command):
                return completed(command, 0, "[]")
            if is_jobs(command):
                return completed(command, 0, JOBS)
            return completed(command, 0, SAMPLE)

        with patch.object(metrics, "run_command", side_effect=runner):
            self.assertEqual(metrics.main(["--output", "/nonexistent/ignored.prom"]), 1)

    def test_main_fails_when_cluster_resources_fail(self) -> None:
        def runner(command: list[str], timeout: int = 60) -> subprocess.CompletedProcess:
            if is_resources(command):
                return completed(command, 1)
            return completed(command, 0, SAMPLE)

        with patch.object(metrics, "run_command", side_effect=runner):
            self.assertEqual(metrics.main(["--output", "/nonexistent/ignored.prom"]), 1)

    def test_main_fails_when_pvesm_fails(self) -> None:
        with patch.object(metrics, "run_command", return_value=completed([], 1)):
            self.assertEqual(metrics.main(["--output", "/nonexistent/ignored.prom"]), 1)


if __name__ == "__main__":
    unittest.main()
