#!/usr/bin/env python3
from __future__ import annotations

import datetime as dt
import json
import os
import re
import shutil
import stat
import subprocess
import sys
import tempfile
from collections.abc import Iterable
from dataclasses import dataclass
from pathlib import Path

DAILY = 7
WEEKLY = 4
LARGEST_COPY = 512 * 1024**2
CHUNK = 1024 * 1024
NEW = "new.age"
RECEIPT = "receipt.json"
LARGEST_RECEIPT = 4096
PART = ".part"
SUFFIX = ".tar.zst.age"
COPY_NAME = re.compile(r"(\d{4}-\d{2}-\d{2})\.tar\.zst\.age")
RCLONE_SECONDS = 60 * 60
PREFIX = "home_t3_backup"


class KeepError(RuntimeError):
    pass


@dataclass(frozen=True)
class Places:
    incoming: Path
    kept: Path
    state: Path
    metrics: Path
    rclone_config: Path
    remote: str
    rclone: str = "rclone"


HOME = Places(
    incoming=Path("/var/lib/t3-backup/incoming"),
    kept=Path("/var/lib/t3-backup/kept"),
    state=Path("/var/lib/t3-backup/state.json"),
    metrics=Path("/var/lib/node-exporter-textfile/t3_backup.prom"),
    rclone_config=Path("/var/lib/offsite-backup/rclone.conf"),
    remote="gdrive:home-t3-threads",
)


def name_of(day: dt.date) -> str:
    return f"{day.isoformat()}{SUFFIX}"


def copies(folder: Path) -> dict[dt.date, Path]:
    found = {}
    for path in folder.iterdir():
        match = COPY_NAME.fullmatch(path.name)
        if match:
            found[dt.date.fromisoformat(match[1])] = path
    return dict(sorted(found.items()))


def to_keep(days: Iterable[dt.date]) -> set[dt.date]:
    ordered = sorted(days)
    first_of_week: dict[tuple[int, int], dt.date] = {}
    for day in ordered:
        first_of_week.setdefault(day.isocalendar()[:2], day)
    return set(ordered[-DAILY:]) | set(list(first_of_week.values())[-WEEKLY:])


def open_plain(path: Path) -> int:
    descriptor = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    if not stat.S_ISREG(os.fstat(descriptor).st_mode):
        os.close(descriptor)
        raise KeepError(f"{path.name} is not a plain file")
    return descriptor


def replace_text(path: Path, text: str, mode: int) -> None:
    descriptor, draft = tempfile.mkstemp(dir=path.parent, prefix=f".{path.name}.")
    try:
        with os.fdopen(descriptor, "w") as file:
            file.write(text)
            file.flush()
            os.fchmod(file.fileno(), mode)
            os.fsync(file.fileno())
        os.replace(draft, path)
    except BaseException:
        Path(draft).unlink(missing_ok=True)
        raise


class Keeper:
    def __init__(self, places: Places, now: dt.datetime):
        self.places = places
        self.now = now
        self.second_upload = 0.0

    def accept(self) -> None:
        source = self.places.incoming / NEW
        try:
            descriptor = open_plain(source)
        except FileNotFoundError:
            return
        with os.fdopen(descriptor, "rb") as file:
            found = os.fstat(file.fileno())
            written = dt.datetime.fromtimestamp(found.st_mtime, dt.timezone.utc)
            days = list(copies(self.places.kept))
            if days and days[-1] > self.now.date():
                raise KeepError("the newest copy is from the future: check the clock")
            day = min(written, self.now).date()
            if days and day <= days[-1]:
                source.unlink()
                raise KeepError(f"a copy for {day} is there already, the new one is dropped")
            if found.st_size > LARGEST_COPY:
                source.unlink()
                raise KeepError("the new copy is too large and is dropped")
            part = self.places.kept / PART
            with part.open("wb") as target:
                left = found.st_size
                while left and (chunk := file.read(min(CHUNK, left))):
                    target.write(chunk)
                    left -= len(chunk)
                if left:
                    raise KeepError("the new copy became shorter while it was read")
                target.flush()
                os.fsync(target.fileno())
            os.utime(part, (self.now.timestamp(), min(written, self.now).timestamp()))
            part.replace(self.places.kept / name_of(day))
        source.unlink()

    def rotate(self) -> None:
        found = copies(self.places.kept)
        for day in found.keys() - to_keep(found):
            found[day].unlink()

    def rclone(self, config: Path, *arguments: str) -> str:
        done = subprocess.run(
            [self.places.rclone, "--config", str(config), "--drive-use-trash=false", *arguments],
            capture_output=True,
            text=True,
            timeout=RCLONE_SECONDS,
            check=False,
        )
        if done.returncode:
            raise KeepError(f"rclone {arguments[0]} failed: {done.stderr.strip()[-300:]}")
        return done.stdout

    def mirror(self) -> None:
        wanted = {path.name: path.stat().st_size for path in copies(self.places.kept).values()}
        if not wanted:
            return
        remote = self.places.remote
        with tempfile.TemporaryDirectory(prefix="t3-backup-") as folder:
            config = Path(shutil.copyfile(self.places.rclone_config, Path(folder) / "rclone.conf"))
            config.chmod(0o600)
            self.rclone(config, "mkdir", remote)
            self.rclone(config, "copy", "--include", f"*{SUFFIX}", str(self.places.kept), remote)
            there = self.remote_sizes(config)
            if any(there.get(name) != size for name, size in wanted.items()):
                raise KeepError("the copies on the remote differ from the local ones")
            for name in there.keys() - wanted.keys():
                self.rclone(config, "deletefile", f"{remote}/{name}")
        state = json.dumps({"mirrored_at": self.now.timestamp()})
        replace_text(self.places.state, state, 0o600)

    def remote_sizes(self, config: Path) -> dict[str, int]:
        entries = json.loads(self.rclone(config, "lsjson", "--files-only", self.places.remote))
        return {
            entry["Name"]: entry["Size"] for entry in entries if COPY_NAME.fullmatch(entry["Name"])
        }

    def read_second_upload(self) -> None:
        try:
            descriptor = open_plain(self.places.incoming / RECEIPT)
        except FileNotFoundError:
            return
        with os.fdopen(descriptor, "rb") as file:
            receipt = json.loads(file.read(LARGEST_RECEIPT))
        self.second_upload = float(receipt.get("second_upload", 0))

    def mirrored_at(self) -> float:
        try:
            return json.loads(self.places.state.read_text())["mirrored_at"]
        except FileNotFoundError:
            return 0.0

    def write_metrics(self, success: bool) -> None:
        values = {
            "last_run_timestamp_seconds": self.now.timestamp(),
            "last_run_success": int(success),
            "mirror_last_success_timestamp_seconds": self.mirrored_at(),
            "second_upload_timestamp_seconds": self.second_upload,
        }
        found = [path.stat() for path in copies(self.places.kept).values()]
        values["copies"] = len(found)
        if found:
            values["last_copy_timestamp_seconds"] = found[-1].st_mtime
            values["last_copy_bytes"] = found[-1].st_size
            values["largest_copy_bytes"] = max(copy.st_size for copy in found)
        lines = []
        for name, value in values.items():
            lines += [f"# TYPE {PREFIX}_{name} gauge", f"{PREFIX}_{name} {value}"]
        replace_text(self.places.metrics, "\n".join(lines) + "\n", 0o644)

    def run(self) -> bool:
        errors = []
        for step in (self.accept, self.rotate, self.mirror, self.read_second_upload):
            try:
                step()
            except (KeepError, OSError, ValueError, TypeError, AttributeError, subprocess.TimeoutExpired) as error:
                errors.append(str(error))
        for error in errors:
            print(error, file=sys.stderr)
        self.write_metrics(not errors)
        return not errors


def main() -> int:
    os.umask(0o077)
    return 0 if Keeper(HOME, dt.datetime.now(dt.timezone.utc)).run() else 1


if __name__ == "__main__":
    sys.exit(main())
