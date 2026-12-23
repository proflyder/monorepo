from __future__ import annotations

import base64
import contextlib
import gzip
import hashlib
import importlib.util
import io
import json
import os
from pathlib import Path
import shutil
import socket
import socketserver
import sqlite3
import struct
import subprocess
import sys
import tarfile
import tempfile
import threading
import time
import unittest
from unittest.mock import patch

HERE = Path(__file__).resolve().parent
SPEC = importlib.util.spec_from_file_location("offsite_backup", HERE / "offsite_backup.py")
backup = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = backup
SPEC.loader.exec_module(backup)

WS_GUID = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11"
DOWNLOAD_BODY = b"fake-home-assistant-backup"


class FakeWSConnection:
    def __init__(self, sock: socket.socket, initial: bytes = b""):
        self.sock = sock
        self.buffer = initial

    def _read_exact(self, size: int) -> bytes:
        while len(self.buffer) < size:
            chunk = self.sock.recv(4096)
            if not chunk:
                raise ConnectionError("closed")
            self.buffer += chunk
        data, self.buffer = self.buffer[:size], self.buffer[size:]
        return data

    def recv_json(self) -> dict:
        first, second = self._read_exact(2)
        length = second & 0x7F
        if length == 126:
            length = struct.unpack("!H", self._read_exact(2))[0]
        elif length == 127:
            length = struct.unpack("!Q", self._read_exact(8))[0]
        mask = self._read_exact(4) if second & 0x80 else b""
        payload = self._read_exact(length)
        if mask:
            payload = bytes(byte ^ mask[index % 4] for index, byte in enumerate(payload))
        return json.loads(payload.decode("utf-8"))

    def send_json(self, value: dict) -> None:
        payload = json.dumps(value).encode("utf-8")
        header = bytearray([0x81])
        if len(payload) < 126:
            header.append(len(payload))
        elif len(payload) < 65536:
            header.append(126)
            header.extend(struct.pack("!H", len(payload)))
        else:
            header.append(127)
            header.extend(struct.pack("!Q", len(payload)))
        self.sock.sendall(bytes(header) + payload)


class FakeHAHandler(socketserver.BaseRequestHandler):
    def handle(self) -> None:
        data = b""
        while b"\r\n\r\n" not in data:
            chunk = self.request.recv(4096)
            if not chunk:
                return
            data += chunk
        head, _, rest = data.partition(b"\r\n\r\n")
        lines = head.decode("latin-1").split("\r\n")
        request_line = lines[0]
        headers = {}
        for line in lines[1:]:
            key, _, value = line.partition(":")
            headers[key.strip().lower()] = value.strip()
        path = request_line.split(" ")[1]
        if path.startswith("/api/websocket"):
            self._websocket(headers, rest)
        elif path.startswith("/api/backup/download/"):
            if headers.get("authorization") != "Bearer test-token":
                self.request.sendall(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\n\r\n")
                return
            body = DOWNLOAD_BODY
            self.request.sendall(
                b"HTTP/1.1 200 OK\r\nContent-Length: "
                + str(len(body)).encode()
                + b"\r\nConnection: close\r\n\r\n"
                + body
            )
        else:
            self.request.sendall(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n")

    def _websocket(self, headers: dict, rest: bytes) -> None:
        key = headers.get("sec-websocket-key", "")
        accept = base64.b64encode(
            hashlib.sha1((key + WS_GUID).encode("ascii")).digest()
        ).decode("ascii")
        self.request.sendall(
            (
                "HTTP/1.1 101 Switching Protocols\r\n"
                "Upgrade: websocket\r\n"
                "Connection: Upgrade\r\n"
                f"Sec-WebSocket-Accept: {accept}\r\n\r\n"
            ).encode("ascii")
        )
        connection = FakeWSConnection(self.request, rest)
        connection.send_json({"type": "auth_required"})
        auth = connection.recv_json()
        if auth.get("type") != "auth" or auth.get("access_token") != "test-token":
            connection.send_json({"type": "auth_invalid"})
            return
        connection.send_json({"type": "auth_ok"})
        command = connection.recv_json()
        if command.get("type") != "backup/info":
            connection.send_json(
                {"id": command.get("id"), "type": "result", "success": False, "error": {}}
            )
            return
        connection.send_json(
            {
                "id": command.get("id"),
                "type": "result",
                "success": True,
                "result": {"backups": self.server.backups},
            }
        )


class FakeHAServer(socketserver.ThreadingTCPServer):
    allow_reuse_address = True
    daemon_threads = True

    def __init__(self, backups: list[dict]):
        super().__init__(("127.0.0.1", 0), FakeHAHandler)
        self.backups = backups
        self.thread = threading.Thread(target=self.serve_forever, daemon=True)

    def __enter__(self) -> "FakeHAServer":
        self.thread.start()
        return self

    def __exit__(self, *exc_info: object) -> None:
        self.shutdown()
        self.server_close()
        self.thread.join(timeout=5)


def make_restic_stub(directory: Path) -> Path:
    stub = directory / "restic-stub"
    stub.write_text(
        "#!/bin/sh\n"
        'printf "%s\\n" "$*" >> "$RESTIC_LOG"\n'
        'if [ "$1" = "backup" ]; then\n'
        "  for last do :; done\n"
        '  cp "$last/MANIFEST.json" "$RESTIC_LOG.manifest"\n'
        "fi\n"
        'if [ "$1" = "stats" ]; then\n'
        '  printf \'{"total_size": %s}\\n\' "${RESTIC_STUB_REPO_BYTES:-1000}"\n'
        "fi\n"
        'if [ -n "$RCLONE_CONFIG" ]; then printf "RCLONE_CONFIG=%s\\n" "$RCLONE_CONFIG" >> "$RESTIC_LOG.env"; fi\n'
        "exit 0\n",
        encoding="utf-8",
    )
    stub.chmod(0o755)
    return stub


def make_sqlite(path: Path, value: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    connection = sqlite3.connect(path)
    try:
        connection.execute("CREATE TABLE sample (value TEXT)")
        connection.execute("INSERT INTO sample VALUES (?)", (value,))
        connection.commit()
    finally:
        connection.close()


def make_ssh_stub(directory: Path) -> Path:
    stub = directory / "ssh-stub"
    stub.write_text(
        "#!/bin/sh\n"
        'cat "$BB_FAKE_TAR"\n',
        encoding="utf-8",
    )
    stub.chmod(0o755)
    return stub


def make_bb_export(
    directory: Path,
    timestamp: float,
    *,
    corrupt: bool = False,
    include_db: bool = True,
) -> Path:
    tgz = directory / "bb-server-export.tgz"
    if corrupt:
        tgz.write_bytes(b"this is not gzip")
    else:
        inner = io.BytesIO()
        entries = [("auth-secret", b"secret")]
        if include_db:
            entries.insert(0, ("files/bb.db", b"sqlite-database"))
        with tarfile.open(fileobj=inner, mode="w") as archive:
            for name, payload in entries:
                info = tarfile.TarInfo(name)
                info.size = len(payload)
                info.mtime = int(timestamp)
                archive.addfile(info, io.BytesIO(payload))
        tgz.write_bytes(gzip.compress(inner.getvalue()))
    os.utime(tgz, (timestamp, timestamp))

    outer = directory / "download.tar"
    with tarfile.open(outer, mode="w") as archive:
        archive.add(tgz, arcname="bb-server-export.tgz")
    return outer


class OffsiteBackupTests(unittest.TestCase):
    def setUp(self) -> None:
        self.temp = tempfile.TemporaryDirectory()
        self.root = Path(self.temp.name)
        self.now = backup.dt.datetime(2026, 11, 2, 5, 0, tzinfo=backup.UTC)
        self.openbao = self.root / "openbao"
        self.storage = self.root / "storage"
        self.staging_root = self.root / "staging"
        self.metrics = self.root / "offsite_backup.prom"
        self.state_file = self.root / "state.json"
        self.token = self.root / "ha.token"
        self.password = self.root / "restic.password"
        self.restic_log = self.root / "restic.log"
        self.token.write_text("test-token", encoding="utf-8")
        self.password.write_text("restic-password", encoding="utf-8")
        self.bb_key = self.root / "bb_ssh_key"
        self.bb_known_hosts = self.root / "bb_known_hosts"
        self.bb_key.write_text("private-key-placeholder", encoding="utf-8")
        self.bb_known_hosts.write_text(
            "192.0.2.30 ssh-ed25519 AAAA\n", encoding="utf-8"
        )

        self.openbao.mkdir()
        self.snapshot = self.openbao / "openbao-20261102T040000Z.snap"
        self.snapshot.write_bytes(b"raft-snapshot")
        os.utime(self.snapshot, (self.now.timestamp() - 3600,) * 2)

        make_sqlite(
            self.storage / "pvc-abc_home-assistant_scheduler-data" / "scheduler.db",
            "schedule",
        )
        bridge = self.storage / "pvc-def_home-assistant_ha-bridge-data"
        bridge.mkdir(parents=True)
        (bridge / "ledger.json").write_text('{"delivered": 1}', encoding="utf-8")
        make_sqlite(
            self.storage / "pvc-ghi_currency-bot_currency-bot-data" / "currency.db",
            "rates",
        )
        vault = self.storage / "pvc-jkl_vaultwarden_vaultwarden-data"
        make_sqlite(vault / "db.sqlite3", "users")
        (vault / "rsa_key.pem").write_text("jwt-signing-placeholder", encoding="utf-8")
        (vault / "attachments" / "u1").mkdir(parents=True)
        (vault / "attachments" / "u1" / "a1").write_bytes(b"attachment")
        (vault / "icon_cache").mkdir()
        (vault / "icon_cache" / "x.png").write_bytes(b"icon")

        self.backups = [
            {
                "backup_id": "newest",
                "date": (self.now - backup.dt.timedelta(hours=2)).isoformat(),
                "agent_id": "hassio.local",
            },
            {
                "backup_id": "older",
                "date": (self.now - backup.dt.timedelta(days=2)).isoformat(),
                "agent_id": "hassio.local",
            },
        ]
        self.server = FakeHAServer(self.backups)
        self.server.__enter__()
        self.addCleanup(self.server.__exit__, None, None, None)
        self.addCleanup(self.temp.cleanup)

    def config(self, **overrides: str) -> tuple[backup.Config, Path]:
        stub = make_restic_stub(self.root)
        values = {
            "RESTIC_REPOSITORY": "s3:http://127.0.0.1:9000/test-bucket",
            "RESTIC_PASSWORD_FILE": str(self.password),
            "OFFSITE_METRICS_FILE": str(self.metrics),
            "OFFSITE_STATE_FILE": str(self.state_file),
            "OFFSITE_STAGING_ROOT": str(self.staging_root),
            "OPENBAO_SNAPSHOT_DIR": str(self.openbao),
            "K3S_STORAGE_DIR": str(self.storage),
            "HA_URL": f"http://127.0.0.1:{self.server.server_address[1]}",
            "HA_TOKEN_FILE": str(self.token),
            "RESTIC_BIN": str(stub),
            "RESTIC_MAINTENANCE_WEEKDAY": str(self.now.weekday()),
            "SSH_BIN": str(make_ssh_stub(self.root)),
            "BB_SSH_KEY_FILE": str(self.bb_key),
            "BB_SSH_KNOWN_HOSTS": str(self.bb_known_hosts),
            "BB_SSH_TIMEOUT_SECONDS": "10",
        }
        values.update(overrides)
        return backup.Config.from_mapping(values), stub

    def test_parse_env_file_supports_comments_and_quotes(self) -> None:
        env = self.root / "env"
        env.write_text(
            "# comment\nexport A=1\nB='two words'\nC=\"three\"\n",
            encoding="utf-8",
        )
        self.assertEqual(
            backup.parse_env_file(env), {"A": "1", "B": "two words", "C": "three"}
        )

    def test_parse_env_error_does_not_echo_the_line(self) -> None:
        env = self.root / "env"
        env.write_text("SECRET_VALUE_WITHOUT_EQUALS\n", encoding="utf-8")
        with self.assertRaises(backup.BackupError) as raised:
            backup.parse_env_file(env)
        self.assertNotIn("SECRET_VALUE", str(raised.exception))

    def test_forbidden_names_are_refused(self) -> None:
        for name in ("openbao-seal.json", "recovery-keys.txt", "restic.key", "SEAL"):
            with self.subTest(name=name), self.assertRaises(backup.BackupError):
                backup.assert_safe_name(name)
        backup.assert_safe_name("ledger.json")

    def test_sqlite_backup_uses_online_copy_and_integrity_check(self) -> None:
        source = self.root / "source.db"
        make_sqlite(source, "value")
        dest = self.root / "copy.db"
        backup.sqlite_backup(source, dest, shutil.which("sqlite3") or "sqlite3")
        with sqlite3.connect(dest) as connection:
            self.assertEqual(connection.execute("SELECT value FROM sample").fetchone()[0], "value")

    def test_forget_groups_by_host_and_tags_with_weekly_prune(self) -> None:
        cfg, _stub = self.config()
        retention = "--keep-daily 7 --keep-weekly 4 --keep-monthly 6"
        sunday = self.now
        weekday = self.now + backup.dt.timedelta(days=1)
        self.assertEqual(sunday.weekday(), cfg.maintenance_weekday)
        with patch.dict(os.environ, {"RESTIC_LOG": str(self.restic_log)}):
            backup.restic_maintenance(cfg, weekday)
            weekday_calls = self.restic_log.read_text(encoding="utf-8").splitlines()
            self.restic_log.unlink()
            backup.restic_maintenance(cfg, sunday)
            sunday_calls = self.restic_log.read_text(encoding="utf-8").splitlines()

        self.assertEqual(weekday_calls, [f"forget --group-by host,tags {retention}"])
        self.assertEqual(sunday_calls[0], f"forget --group-by host,tags {retention} --prune")
        self.assertTrue(sunday_calls[1].startswith("check --read-data-subset=5%"))

    def test_full_run_collects_all_sources_and_writes_metrics(self) -> None:
        outer = make_bb_export(self.root, self.now.timestamp() - 1800)
        cfg, _stub = self.config(BB_SSH_TARGET="root@192.0.2.30")
        with patch.dict(
            os.environ, {"RESTIC_LOG": str(self.restic_log), "BB_FAKE_TAR": str(outer)}
        ):
            backup.execute(cfg, self.now)

        calls = self.restic_log.read_text(encoding="utf-8").splitlines()
        self.assertTrue(any(line.startswith("backup --tag offsite") for line in calls))
        forget = [line for line in calls if line.startswith("forget")]
        self.assertEqual(len(forget), 1)
        self.assertIn("--prune", forget[0])
        self.assertIn("--group-by host,tags", forget[0])
        self.assertTrue(any(line.startswith("check --read-data-subset=5%") for line in calls))

        self.assertEqual(list(self.staging_root.iterdir()), [])

        metrics = self.metrics.read_text(encoding="utf-8")
        self.assertIn("home_offsite_backup_last_run_success 1", metrics)
        self.assertIn(
            f"home_offsite_backup_last_success_timestamp_seconds {int(self.now.timestamp())}",
            metrics,
        )
        for source in backup.SOURCES:
            self.assertIn(f'source="{source}"', metrics)

        state = json.loads(self.state_file.read_text(encoding="utf-8"))
        self.assertEqual(int(state["last_success"]), int(self.now.timestamp()))
        self.assertGreater(state["last_bytes"], 0)

        manifest = self._last_staged_manifest()
        self.assertEqual(
            {item["source"] for item in manifest["files"]},
            set(backup.SOURCES),
        )
        self.assertNotIn("token", json.dumps(manifest).lower())
        self.assertNotIn("password", json.dumps(manifest).lower())

    def _last_staged_manifest(self) -> dict:
        return json.loads(
            Path(str(self.restic_log) + ".manifest").read_text(encoding="utf-8")
        )

    def test_stale_openbao_keeps_previous_success_and_reports_failure(self) -> None:
        self.state_file.write_text(
            json.dumps({"last_success": 111.0, "last_bytes": 42, "sources": {"ha": 222.0}}),
            encoding="utf-8",
        )
        old = self.now - backup.dt.timedelta(hours=48)
        old_snapshot = self.openbao / "openbao-20261031T050000Z.snap"
        self.snapshot.rename(old_snapshot)
        os.utime(old_snapshot, (old.timestamp(), old.timestamp()))
        cfg, _stub = self.config()
        with patch.dict(os.environ, {"RESTIC_LOG": str(self.restic_log)}):
            with self.assertRaises(backup.BackupError):
                backup.execute(cfg, self.now)
        metrics = self.metrics.read_text(encoding="utf-8")
        self.assertIn("home_offsite_backup_last_run_success 0", metrics)
        self.assertIn("home_offsite_backup_last_success_timestamp_seconds 111", metrics)
        self.assertIn('home_backup_source_timestamp_seconds{source="ha"} 222', metrics)
        self.assertFalse(self.restic_log.exists())

    def test_restic_failure_is_reported_without_leaking_output(self) -> None:
        failing = self.root / "restic-failing"
        failing.write_text(
            "#!/bin/sh\n"
            "echo 'Fatal: s3://user:se/cret@example.invalid/bucket key rclone-value: no space' >&2\n"
            "exit 1\n",
            encoding="utf-8",
        )
        failing.chmod(0o755)
        cfg, _stub = self.config(RESTIC_BIN=str(failing), AWS_SECRET_ACCESS_KEY="rclone-value")
        with self.assertRaises(backup.BackupError) as raised:
            backup.execute(cfg, self.now)
        message = str(raised.exception)
        for secret in ("cret", "user:", "rclone-value"):
            self.assertNotIn(secret, message)
        self.assertIn("Fatal: s3://***@example.invalid/bucket key ***: no space", message)
        metrics = self.metrics.read_text(encoding="utf-8")
        self.assertIn("home_offsite_backup_last_run_success 0", metrics)

    def test_unexpected_error_names_its_type_and_place_but_not_its_text(self) -> None:
        stderr = io.StringIO()
        with patch.object(backup, "parse_env_file", side_effect=ValueError("private text")), \
                patch.object(backup, "write_failure_metrics"), contextlib.redirect_stderr(stderr):
            self.assertEqual(backup.main(["--env", "/nonexistent"]), 1)
        self.assertIn("unexpected ValueError at ", stderr.getvalue())
        self.assertIn("offsite_backup.py:", stderr.getvalue())
        self.assertNotIn("private text", stderr.getvalue())

    def test_stale_lock_and_old_staging_are_removed_first(self) -> None:
        leftover = self.staging_root / "offsite-killed"
        leftover.mkdir(parents=True)
        (leftover / "data").write_text("old", encoding="utf-8")
        cfg, _stub = self.config()
        with patch.dict(os.environ, {"RESTIC_LOG": str(self.restic_log)}):
            backup.execute(cfg, self.now)
        self.assertEqual(self.restic_log.read_text(encoding="utf-8").splitlines()[0], "unlock")
        self.assertEqual(list(self.staging_root.iterdir()), [])

    def slow_restic(self) -> Path:
        slow = self.root / "restic-slow"
        slow.write_text('#!/bin/sh\n: > "$RESTIC_LOG"\nexec sleep 30\n', encoding="utf-8")
        slow.chmod(0o755)
        return slow

    def test_a_stalled_restic_is_stopped(self) -> None:
        cfg, _stub = self.config(RESTIC_BIN=str(self.slow_restic()))
        cfg.restic_timeout = 0.5
        with patch.dict(os.environ, {"RESTIC_LOG": str(self.restic_log)}):
            with self.assertRaisesRegex(backup.BackupError, "timed out"):
                backup.execute(cfg, self.now)
        self.assertEqual(list(self.staging_root.iterdir()), [])

    def test_sigterm_cleans_up_and_reports_a_failure(self) -> None:
        cfg, _stub = self.config(RESTIC_BIN=str(self.slow_restic()), MAX_SOURCE_AGE_HOURS="1e9")
        env = self.root / "env"
        settings = {
            "RESTIC_REPOSITORY": cfg.restic_repository, "RESTIC_PASSWORD_FILE": self.password,
            "OFFSITE_METRICS_FILE": self.metrics, "OFFSITE_STATE_FILE": self.state_file,
            "OFFSITE_STAGING_ROOT": self.staging_root, "OPENBAO_SNAPSHOT_DIR": self.openbao,
            "K3S_STORAGE_DIR": self.storage, "HA_URL": cfg.ha_url, "HA_TOKEN_FILE": self.token,
            "RESTIC_BIN": cfg.restic_bin, "MAX_SOURCE_AGE_HOURS": "1e9",
        }
        env.write_text("".join(f"{k}={v}\n" for k, v in settings.items()), encoding="utf-8")
        process = subprocess.Popen(
            [sys.executable, backup.__file__, "--env", str(env)],
            env={**os.environ, "RESTIC_LOG": str(self.restic_log)},
            stderr=subprocess.PIPE, text=True)
        self.addCleanup(process.kill)
        deadline = time.monotonic() + 20
        while not self.restic_log.exists() and process.poll() is None and time.monotonic() < deadline:
            time.sleep(0.05)
        process.terminate()
        _, errors = process.communicate(timeout=20)
        self.assertEqual(process.returncode, 1, errors)
        self.assertIn("stopped by SIGTERM", errors)
        self.assertEqual(list(self.staging_root.iterdir()), [])
        self.assertIn("home_offsite_backup_last_run_success 0",
                      self.metrics.read_text(encoding="utf-8"))

    def test_vaultwarden_db_is_online_copied_and_state_is_tarred(self) -> None:
        cfg, _stub = self.config()
        staging = self.root / "vw-staging"
        staging.mkdir()
        records = backup.copy_vaultwarden(cfg, staging)
        self.assertEqual([r.path for r in records],
                         ["sqlite/vaultwarden.sqlite3", "vaultwarden/files.tar"])
        with tarfile.open(staging / "vaultwarden" / "files.tar") as archive:
            names = sorted(archive.getnames())
        self.assertIn("rsa_key.pem", names)
        self.assertIn("attachments/u1/a1", names)
        self.assertFalse(any(n.startswith(("icon_cache", "db.sqlite3")) for n in names))

    def test_pvc_paths_are_resolved_by_suffix(self) -> None:
        scheduler = backup.find_pvc_file(
            self.storage, "_home-assistant_scheduler-data/scheduler.db"
        )
        self.assertTrue(scheduler.name == "scheduler.db")
        self.assertIn("pvc-abc_home-assistant_scheduler-data", str(scheduler))
        currency = backup.find_pvc_files(self.storage, "_currency-bot_currency-bot-data")
        self.assertEqual([item.name for item in currency], ["currency.db"])


    def test_staging_above_limit_is_not_uploaded(self) -> None:
        cfg, _stub = self.config(MAX_STAGING_BYTES="1")
        with patch.dict(os.environ, {"RESTIC_LOG": str(self.restic_log)}):
            with self.assertRaises(backup.BackupError) as raised:
                backup.execute(cfg, self.now)
        self.assertIn("MAX_STAGING_BYTES", str(raised.exception))
        self.assertFalse(self.restic_log.exists())
        self.assertIn("home_offsite_backup_last_run_success 0", self.metrics.read_text(encoding="utf-8"))

    def test_repository_above_limit_fails_the_run(self) -> None:
        cfg, _stub = self.config(MAX_REPO_BYTES="500")
        with patch.dict(os.environ, {"RESTIC_LOG": str(self.restic_log), "RESTIC_STUB_REPO_BYTES": "999"}):
            with self.assertRaises(backup.BackupError) as raised:
                backup.execute(cfg, self.now)
        self.assertIn("MAX_REPO_BYTES", str(raised.exception))
        metrics = self.metrics.read_text(encoding="utf-8")
        self.assertIn("home_offsite_backup_last_run_success 0", metrics)
        self.assertIn("home_offsite_backup_repo_bytes 999", metrics)

    def test_rclone_settings_reach_restic(self) -> None:
        cfg, _stub = self.config(RESTIC_REPOSITORY="rclone:gdrive:home-offsite",
                                 RCLONE_CONFIG="/var/lib/offsite-backup/rclone.conf")
        with patch.dict(os.environ, {"RESTIC_LOG": str(self.restic_log)}):
            backup.execute(cfg, self.now)
        env_log = Path(str(self.restic_log) + ".env").read_text(encoding="utf-8")
        self.assertIn("RCLONE_CONFIG=/var/lib/offsite-backup/rclone.conf", env_log)
        self.assertIn("home_offsite_backup_repo_bytes 1000", self.metrics.read_text(encoding="utf-8"))

    def test_bb_source_is_skipped_without_target(self) -> None:
        outer = self.root / "download.tar"
        outer.write_bytes(b"must not be read")
        cfg, _stub = self.config()
        stderr = io.StringIO()
        with patch.dict(
            os.environ, {"RESTIC_LOG": str(self.restic_log), "BB_FAKE_TAR": str(outer)}
        ), contextlib.redirect_stderr(stderr):
            backup.execute(cfg, self.now)
        self.assertIn("BB_SSH_TARGET is not set", stderr.getvalue())
        manifest = self._last_staged_manifest()
        self.assertNotIn("bb", {item["source"] for item in manifest["files"]})
        state = json.loads(self.state_file.read_text(encoding="utf-8"))
        self.assertNotIn("bb", state["sources"])

    def test_bb_source_downloads_and_uncompresses_the_export(self) -> None:
        timestamp = self.now.timestamp() - 1800
        outer = make_bb_export(self.root, timestamp)
        cfg, _stub = self.config(BB_SSH_TARGET="root@192.0.2.30")
        staging = self.root / "bb-staging"
        staging.mkdir()
        with patch.dict(os.environ, {"BB_FAKE_TAR": str(outer)}):
            record = backup.fetch_bb(cfg, staging, self.now)
        dest = staging / "bb" / "bb-server-export.tar"
        self.assertEqual(record.source, "bb")
        self.assertEqual(record.path, "bb/bb-server-export.tar")
        self.assertEqual(record.size, dest.stat().st_size)
        self.assertEqual(int(record.source_timestamp), int(timestamp))
        self.assertEqual(dest.stat().st_mode & 0o777, 0o600)
        with tarfile.open(dest, mode="r:") as archive:
            self.assertIn("files/bb.db", archive.getnames())

    def test_bb_source_rejects_a_corrupt_gzip_archive(self) -> None:
        outer = make_bb_export(self.root, self.now.timestamp() - 60, corrupt=True)
        cfg, _stub = self.config(BB_SSH_TARGET="root@192.0.2.30")
        staging = self.root / "bb-staging"
        staging.mkdir()
        with patch.dict(os.environ, {"BB_FAKE_TAR": str(outer)}):
            with self.assertRaises(backup.BackupError) as raised:
                backup.fetch_bb(cfg, staging, self.now)
        self.assertIn("gzip", str(raised.exception))
        self.assertFalse((staging / "bb" / "bb-server-export.tar").exists())

    def test_bb_source_age_uses_the_tar_member_mtime(self) -> None:
        old = self.now.timestamp() - 48 * 3600
        outer = make_bb_export(self.root, old)
        cfg, _stub = self.config(BB_SSH_TARGET="root@192.0.2.30")
        staging = self.root / "bb-staging"
        staging.mkdir()
        with patch.dict(os.environ, {"BB_FAKE_TAR": str(outer)}):
            with self.assertRaises(backup.BackupError) as raised:
                backup.fetch_bb(cfg, staging, self.now)
        self.assertIn("bb source is stale", str(raised.exception))


if __name__ == "__main__":
    unittest.main()
