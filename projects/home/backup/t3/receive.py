#!/usr/bin/env python3
from __future__ import annotations

import datetime as dt
import fcntl
import hashlib
import json
import os
import re
import shutil
import signal
import sys
from pathlib import Path
from typing import BinaryIO

LARGEST_COPY = 512 * 1024**2
SPARE_BYTES = 10 * 1024**3
HEADER = re.compile(rb"t3-backup 1 ([1-9][0-9]{0,11}) ([0-9a-f]{64})\n")
LONGEST_HEADER = 128
CHUNK = 1024 * 1024
HEADER_SECONDS = 30
BODY_SECONDS = 30 * 60
NEW = "new.age"
PART = ".part"
RECEIPT = "receipt.json"
LOCK = ".lock"


class Refused(Exception):
    pass


def stop(signum: int, _frame: object) -> None:
    raise Refused("timeout" if signum == signal.SIGALRM else "stopped")


def read_receipt(folder: Path) -> dict:
    try:
        return json.loads((folder / RECEIPT).read_text())
    except FileNotFoundError:
        return {}


def sync_folder(folder: Path) -> None:
    descriptor = os.open(folder, os.O_RDONLY | os.O_DIRECTORY)
    try:
        os.fsync(descriptor)
    finally:
        os.close(descriptor)


def write_receipt(folder: Path, receipt: dict) -> None:
    draft = folder / f"{RECEIPT}{PART}"
    with draft.open("w") as file:
        json.dump(receipt, file)
        file.flush()
        os.fsync(file.fileno())
    draft.replace(folder / RECEIPT)
    sync_folder(folder)


def read_body(source: BinaryIO, part: Path, size: int, digest: str) -> None:
    seen = hashlib.sha256()
    left = size
    with part.open("xb") as file:
        while left:
            chunk = source.read(min(CHUNK, left))
            if not chunk:
                raise Refused("incomplete")
            seen.update(chunk)
            file.write(chunk)
            left -= len(chunk)
        if source.read(1):
            raise Refused("longer than announced")
        if seen.hexdigest() != digest:
            raise Refused("wrong digest")
        file.flush()
        os.fsync(file.fileno())


class Receiver:
    def __init__(self, folder: Path, source: BinaryIO, answers: BinaryIO, now: dt.datetime):
        self.folder = folder
        self.source = source
        self.answers = answers
        self.now = now

    def answer(self, text: str) -> None:
        self.answers.write(f"{text}\n".encode())
        self.answers.flush()

    def receive(self) -> str:
        match = HEADER.fullmatch(self.source.readline(LONGEST_HEADER))
        if match is None:
            raise Refused("unknown request")
        size, digest = int(match[1]), match[2].decode()
        if size > LARGEST_COPY:
            raise Refused("too large")
        with (self.folder / LOCK).open("w") as lock:
            try:
                fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except BlockingIOError as error:
                raise Refused("busy") from error
            return self.store(size, digest)

    def store(self, size: int, digest: str) -> str:
        receipt = read_receipt(self.folder)
        today = self.now.date().isoformat()
        last = receipt.get("date", "")
        if last > today:
            raise Refused("the clock of the server went back")
        if last == today:
            if receipt["sha256"] == digest:
                return f"stored {today}"
            write_receipt(self.folder, {**receipt, "second_upload": self.now.timestamp()})
            return f"taken {today}"
        if shutil.disk_usage(self.folder).free < size + SPARE_BYTES:
            raise Refused("no space")
        part = self.folder / PART
        part.unlink(missing_ok=True)
        self.answer("send")
        signal.alarm(BODY_SECONDS)
        try:
            read_body(self.source, part, size, digest)
            os.utime(part, (self.now.timestamp(), self.now.timestamp()))
            part.replace(self.folder / NEW)
        finally:
            part.unlink(missing_ok=True)
        sync_folder(self.folder)
        write_receipt(self.folder, {**receipt, "date": today, "sha256": digest})
        return f"stored {today}"


def main() -> int:
    os.umask(0o077)
    for number in (signal.SIGALRM, signal.SIGHUP, signal.SIGTERM):
        signal.signal(number, stop)
    signal.alarm(HEADER_SECONDS)
    receiver = Receiver(
        Path(sys.argv[1]), sys.stdin.buffer, sys.stdout.buffer, dt.datetime.now(dt.timezone.utc)
    )
    try:
        receiver.answer(receiver.receive())
    except Refused as refusal:
        receiver.answer(f"refused {refusal}")
        return 1
    except OSError as error:
        receiver.answer("refused server error")
        print(type(error).__name__, file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
