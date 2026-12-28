from __future__ import annotations

import datetime as dt
import hashlib
import importlib.util
import io
import json
import os
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

HERE = Path(__file__).resolve().parent
START = dt.datetime(2026, 3, 1, 12, tzinfo=dt.timezone.utc)
DAY = dt.timedelta(days=1)

FAKE_RCLONE = """#!/usr/bin/env python3
import json, os, pathlib, shutil, sys
arguments = sys.argv[1:]
log = pathlib.Path(__file__).with_name("calls")
with log.open("a") as file:
    file.write(json.dumps(arguments) + "\\n")
if pathlib.Path(__file__).with_name("offline").exists():
    sys.exit("no network")
assert arguments[0] == "--config" and pathlib.Path(arguments[1]).read_text() == "token"
assert arguments[2] == "--drive-use-trash=false"
command, *rest = arguments[3:]
def place(name):
    return pathlib.Path(name.removeprefix("gdrive:"))
if command == "mkdir":
    place(rest[0]).mkdir(exist_ok=True)
elif command == "copy":
    assert rest[:2] == ["--include", "*.tar.zst.age"]
    for path in pathlib.Path(rest[2]).glob("*.tar.zst.age"):
        shutil.copy2(path, place(rest[3]))
elif command == "lsjson":
    print(json.dumps([{"Name": p.name, "Size": p.stat().st_size} for p in place(rest[1]).iterdir()]))
elif command == "deletefile":
    place(rest[0]).unlink()
else:
    sys.exit("unknown command")
"""


def load(name: str):
    spec = importlib.util.spec_from_file_location(f"t3_backup_{name}", HERE / f"{name}.py")
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module


receive = load("receive")
keep = load("keep")


def request(body: bytes, size: int | None = None, digest: str | None = None) -> bytes:
    size = len(body) if size is None else size
    digest = digest or hashlib.sha256(body).hexdigest()
    return f"t3-backup 1 {size} {digest}\n".encode() + body


class Server(unittest.TestCase):
    def setUp(self) -> None:
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        for name in ("incoming", "kept", "drive"):
            (self.root / name).mkdir()
        self.rclone = self.root / "rclone"
        self.rclone.write_text(FAKE_RCLONE)
        self.rclone.chmod(0o755)
        (self.root / "rclone.conf").write_text("token")
        self.places = keep.Places(
            incoming=self.root / "incoming",
            kept=self.root / "kept",
            state=self.root / "state.json",
            metrics=self.root / "metrics.prom",
            rclone_config=self.root / "rclone.conf",
            remote=f"gdrive:{self.root / 'drive'}",
            rclone=str(self.rclone),
        )

    def send(self, data: bytes, now: dt.datetime = START) -> str:
        answers = io.BytesIO()
        receiver = receive.Receiver(self.places.incoming, io.BytesIO(data), answers, now)
        with patch.object(receive.signal, "alarm"), patch.object(receive, "SPARE_BYTES", 0):
            try:
                return receiver.receive()
            except receive.Refused as refusal:
                return f"refused {refusal}"

    def keep(self, now: dt.datetime = START) -> bool:
        with patch.object(sys, "stderr", io.StringIO()) as self.errors:
            return keep.Keeper(self.places, now).run()

    def keep_here(self, now: dt.datetime) -> None:
        with patch.object(keep.Keeper, "mirror"):
            self.assertTrue(self.keep(now), self.errors.getvalue())

    def day(self, body: bytes, now: dt.datetime, mirrored: bool = True) -> None:
        self.send(request(body), now)
        if mirrored:
            self.assertTrue(self.keep(now), self.errors.getvalue())
        else:
            self.keep_here(now)

    def kept(self) -> dict[str, bytes]:
        return {path.name[:10]: path.read_bytes() for path in sorted(self.places.kept.iterdir())}

    def drive(self) -> dict[str, bytes]:
        drive = self.root / "drive"
        return {path.name[:10]: path.read_bytes() for path in sorted(drive.iterdir())}

    def metrics(self) -> dict[str, float]:
        lines = self.places.metrics.read_text().splitlines()
        pairs = (line.split() for line in lines if not line.startswith("#"))
        return {name.removeprefix("home_t3_backup_"): float(value) for name, value in pairs}

    def incoming(self) -> list[str]:
        return sorted(path.name for path in self.places.incoming.iterdir())


class ReceiverTest(Server):
    def test_a_copy_is_stored_once(self) -> None:
        self.assertEqual(self.send(request(b"first")), "stored 2026-03-01")
        self.assertEqual((self.places.incoming / "new.age").read_bytes(), b"first")
        self.assertEqual(self.incoming(), [".lock", "new.age", "receipt.json"])

    def test_a_repeated_copy_counts_as_stored_and_another_one_is_not_taken(self) -> None:
        self.send(request(b"first"))
        self.assertEqual(self.send(request(b"first")), "stored 2026-03-01")
        self.assertTrue(self.keep())
        self.assertEqual(self.metrics()["second_upload_timestamp_seconds"], 0)
        self.assertEqual(self.send(request(b"second")), "taken 2026-03-01")
        self.assertTrue(self.keep())
        self.assertEqual(self.kept(), {"2026-03-01": b"first"})
        self.assertEqual(
            self.metrics()["second_upload_timestamp_seconds"], START.timestamp()
        )
        self.assertEqual(self.send(request(b"second"), START + DAY), "stored 2026-03-02")

    def test_a_bad_upload_leaves_nothing_and_does_not_use_up_the_day(self) -> None:
        cases = {
            "incomplete": request(b"half", size=10),
            "longer than announced": request(b"long", size=2),
            "wrong digest": request(b"body", digest="0" * 64),
            "too large": request(b"", size=receive.LARGEST_COPY + 1),
            "unknown request": b"ls /\n",
        }
        for reason, data in cases.items():
            with self.subTest(reason):
                self.assertEqual(self.send(data), f"refused {reason}")
                self.assertNotIn("new.age", self.incoming())
                self.assertNotIn(".part", self.incoming())
        for data in (b"", b"t3-backup 1 0 " + b"0" * 64 + b"\n", b"t3-backup 1 5 ../x\n"):
            self.assertEqual(self.send(data), "refused unknown request")
        self.assertEqual(self.send(request(b"good")), "stored 2026-03-01")

    def test_a_copy_without_room_is_refused(self) -> None:
        answers = io.BytesIO()
        source = io.BytesIO(request(b"body"))
        receiver = receive.Receiver(self.places.incoming, source, answers, START)
        with patch.object(receive.shutil, "disk_usage") as usage:
            usage.return_value.free = receive.SPARE_BYTES
            with self.assertRaisesRegex(receive.Refused, "no space"):
                receiver.receive()
        self.assertEqual(answers.getvalue(), b"")

    def test_a_clock_that_went_back_stops_the_receiver(self) -> None:
        self.send(request(b"first"))
        self.assertIn("clock", self.send(request(b"second"), START - DAY))

    def start(self) -> subprocess.Popen:
        return subprocess.Popen(
            [sys.executable, "-I", HERE / "receive.py", self.places.incoming],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
        )

    def test_a_killed_transfer_does_no_harm_and_a_second_one_waits_its_turn(self) -> None:
        body = b"x" * 100_000
        with self.start() as first:
            first.stdin.write(request(body[:10], size=len(body)))
            first.stdin.flush()
            line = first.stdout.readline()
            if line.startswith(b"refused no space"):
                first.stdin.close()
                self.skipTest("this machine has too little free space")
            self.assertEqual(line, b"send\n")
            with self.start() as second:
                output, _ = second.communicate(request(body))
            self.assertEqual((output, second.returncode), (b"refused busy\n", 1))
            first.kill()
        with self.start() as third:
            output, _ = third.communicate(request(body))
        today = dt.datetime.now(dt.timezone.utc).date().isoformat()
        self.assertEqual(output, f"send\nstored {today}\n".encode())
        self.assertEqual(third.returncode, 0)
        self.assertEqual((self.places.incoming / "new.age").read_bytes(), body)
        self.assertEqual((self.places.incoming / "new.age").stat().st_mode & 0o777, 0o600)


class KeeperTest(Server):
    def test_a_new_copy_is_kept_mirrored_and_measured(self) -> None:
        self.day(b"a" * 10, START)
        self.day(b"a" * 4, START + DAY)
        self.assertEqual(list(self.kept()), ["2026-03-01", "2026-03-02"])
        self.assertEqual(self.drive(), self.kept())
        self.assertNotIn("new.age", self.incoming())
        metrics = self.metrics()
        self.assertEqual(metrics["last_copy_timestamp_seconds"], (START + DAY).timestamp())
        self.assertEqual(metrics["last_copy_bytes"], 4)
        self.assertEqual(metrics["mirror_last_success_timestamp_seconds"], (START + DAY).timestamp())
        self.assertEqual((metrics["copies"], metrics["last_run_success"]), (2, 1))
        self.assertEqual(self.places.metrics.stat().st_mode & 0o777, 0o644)

    def test_seven_days_and_four_weeks_stay(self) -> None:
        for number in range(60):
            self.day(f"copy {number}".encode(), START + number * DAY, number % 20 == 19)
        days = [
            "2026-04-06",
            "2026-04-13",
            "2026-04-20",
            "2026-04-23",
            "2026-04-24",
            "2026-04-25",
            "2026-04-26",
            "2026-04-27",
            "2026-04-28",
            "2026-04-29",
        ]
        self.assertEqual(list(self.kept()), days)
        self.assertEqual(self.drive(), self.kept())

    def test_nothing_goes_when_nothing_comes(self) -> None:
        for number in range(12):
            self.day(b"copy", START + number * DAY, number == 11)
        before = self.kept()
        for later in (30, 400):
            self.assertTrue(self.keep(START + later * DAY))
        self.assertEqual(self.kept(), before)
        self.assertEqual(self.drive(), before)

    def test_a_stolen_key_needs_three_weeks_to_push_out_the_good_copies(self) -> None:
        for weekday in range(7):
            with self.subTest(weekday):
                self.setUp()
                begin = START + (30 + weekday) * DAY
                for number in range(30 + weekday):
                    self.day(b"good", START + number * DAY, mirrored=False)
                for number in range(21):
                    for minute in range(5):
                        now = begin + number * DAY + dt.timedelta(minutes=minute)
                        self.send(request(f"junk {number} {minute}".encode()), now)
                        self.keep_here(now)
                    self.assertIn(b"good", self.kept().values())
                self.assertTrue(self.keep(now))
                self.assertIn(b"good", self.drive().values())
                self.assertGreater(self.metrics()["second_upload_timestamp_seconds"], 0)

    def test_an_offline_mirror_loses_nothing_and_catches_up(self) -> None:
        self.day(b"first", START)
        offline = self.root / "offline"
        offline.touch()
        for number in range(1, 20):
            now = START + number * DAY
            self.send(request(b"next"), now)
            self.assertFalse(self.keep(now))
        self.assertEqual(self.metrics()["mirror_last_success_timestamp_seconds"], START.timestamp())
        self.assertEqual(self.metrics()["last_copy_timestamp_seconds"], now.timestamp())
        self.assertEqual(list(self.drive()), ["2026-03-01"])
        offline.unlink()
        self.assertTrue(self.keep(now))
        self.assertEqual(self.drive(), self.kept())

    def test_only_own_copies_are_removed_from_the_remote_and_an_empty_store_removes_none(self) -> None:
        drive = self.root / "drive"
        (drive / "notes.txt").write_text("notes")
        (drive / "2025-01-01.tar.zst.age").write_text("old")
        self.assertTrue(self.keep())
        self.assertFalse((self.root / "calls").exists())
        self.day(b"first", START)
        names = sorted(path.name for path in drive.iterdir())
        self.assertEqual(names, ["2026-03-01.tar.zst.age", "notes.txt"])

    def test_the_keeper_does_not_trust_the_receiver(self) -> None:
        self.day(b"good", START)
        new = self.places.incoming / "new.age"
        new.write_bytes(b"again")
        os.utime(new, (START.timestamp(), START.timestamp()))
        self.assertFalse(self.keep(START + DAY))
        self.assertFalse(new.exists())
        secret = self.root / "secret"
        secret.write_bytes(b"secret")
        new.symlink_to(secret)
        self.assertFalse(self.keep(START + DAY))
        self.assertEqual(self.kept(), {"2026-03-01": b"good"})
        new.unlink()
        new.write_bytes(b"from the future")
        future = (START + 90 * DAY).timestamp()
        os.utime(new, (future, future))
        self.assertTrue(self.keep(START + DAY))
        self.assertEqual(list(self.kept()), ["2026-03-01", "2026-03-02"])
        (self.places.incoming / "receipt.json").write_text("[]")
        self.assertFalse(self.keep(START + DAY))

    def test_a_clock_that_went_back_changes_no_copy(self) -> None:
        self.day(b"good", START + 9 * DAY)
        new = self.places.incoming / "new.age"
        new.write_bytes(b"next")
        os.utime(new, (START.timestamp(), START.timestamp()))
        self.assertFalse(self.keep(START))
        self.assertIn("check the clock", self.errors.getvalue())
        self.assertEqual(self.kept(), {"2026-03-10": b"good"})
        self.assertTrue(new.exists())


class InstallTest(unittest.TestCase):
    KEY = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIexample"

    def install(self, key: str, source: str) -> subprocess.CompletedProcess:
        with tempfile.NamedTemporaryFile("w") as file:
            file.write(key)
            file.flush()
            return subprocess.run(
                ["bash", HERE / "install.sh", "--dry-run", "host"],
                env={**os.environ, "T3_BACKUP_SENDER_KEY_FILE": file.name, "T3_BACKUP_FROM": source},
                capture_output=True,
                text=True,
                check=False,
            )

    def test_the_key_may_only_hand_over_a_copy(self) -> None:
        done = self.install(f"{self.KEY} t3-backup\n", "192.0.2.0/24,2001:db8::/32")
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual(
            done.stdout.splitlines()[-1],
            'from="192.0.2.0/24,2001:db8::/32",command="/usr/bin/python3 -I '
            '/usr/local/lib/t3-backup/receive.py /var/lib/t3-backup/incoming",'
            f"restrict {self.KEY}",
        )

    def test_anything_that_could_change_the_line_is_refused(self) -> None:
        for key, source in (
            (f"{self.KEY}\n{self.KEY}", "192.0.2.0/24"),
            (f'command="sh" {self.KEY}', "192.0.2.0/24"),
            ("not a key", "192.0.2.0/24"),
            (self.KEY, '192.0.2.1",command="sh'),
            (self.KEY, "*"),
            (self.KEY, ""),
        ):
            with self.subTest(key=key, source=source):
                self.assertNotEqual(self.install(key, source).returncode, 0)

    def test_every_file_of_the_setup_is_sent(self) -> None:
        sent = self.install(self.KEY, "192.0.2.1").stdout.split()
        used = re.findall(r'\$HERE"?/([\w.-]+\.(?:py|md|conf))', (HERE / "setup.sh").read_text())
        self.assertEqual(len(used), 4)
        self.assertLessEqual(set(used), set(sent))


class SetupTest(unittest.TestCase):
    COMMANDS = ("getent", "useradd", "usermod", "install", "sysctl", "systemctl", "cut", "rclone")

    def set_up(self, failing: str) -> tuple[int, list[str], str]:
        text = (HERE / "setup.sh").read_text()
        text = text.replace("$EUID", "0").replace("/var/lib/offsite-backup/rclone.conf", "/dev/null")
        text = text.replace("[[ -f $RCLONE_CONFIG ]]", "true")
        with tempfile.TemporaryDirectory() as folder:
            calls = Path(folder) / "calls"
            fakes = "".join(
                f'{name}() {{ echo "{name} $*" >>"{calls}"; [[ "{name} $*" != "{failing}" ]]; }}\n'
                for name in self.COMMANDS
            )
            done = subprocess.run(
                ["bash", "-c", fakes + text], capture_output=True, text=True, check=False
            )
            return done.returncode, calls.read_text().splitlines(), done.stderr

    def test_the_limit_is_raised_before_the_units_start(self) -> None:
        code, calls, errors = self.set_up("")
        self.assertEqual(code, 0, errors)
        limit = calls.index("sysctl --quiet --load=/etc/sysctl.d/60-inotify.conf")
        units = [index for index, call in enumerate(calls) if call.startswith("systemctl")]
        self.assertLess(limit, units[0])
        self.assertIn("systemctl start t3-backup.service", calls)

    def test_a_unit_that_does_not_run_fails_the_setup(self) -> None:
        for unit in ("t3-backup.path", "t3-backup.timer"):
            for failing in (f"systemctl restart {unit}", f"systemctl is-active --quiet {unit}"):
                with self.subTest(failing=failing):
                    code, _, errors = self.set_up(failing)
                    self.assertEqual(code, 1)
                    self.assertIn(f"{unit} does not run", errors)


if __name__ == "__main__":
    unittest.main()
