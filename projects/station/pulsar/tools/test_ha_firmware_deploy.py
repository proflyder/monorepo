#!/usr/bin/env python3

from __future__ import annotations

import contextlib
import io
import json
import sys
import tempfile
import threading
import unittest
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import ha_firmware_deploy as deployer

ENTITY = "update.spalnia_iandeks_stantsiia_midi_firmware"
MOTION = "text.spalnia_iandeks_stantsiia_midi_music_motion_allow_list"
DEVICE_ENTITIES = [
    ENTITY,
    "text.spalnia_iandeks_stantsiia_midi_wake_word",
    MOTION,
    "switch.spalnia_iandeks_stantsiia_midi_mute",
]
ALLOW = " 192.0.2.27 , junk"
OLD = "v0.5.1000"
TAG = "v0.5.1001"


class FakeStation:

    def __init__(self, tag: str):
        self.tag = tag
        self.installed = OLD
        self.latest = OLD
        self.state = "on"
        self.update_calls = 0
        self.install_calls = 0
        self.polls = 0
        self.latest_after_updates = 0
        self.install_delay_polls = 1
        self.drop_install = False
        self.revert_after_polls = None
        self._install_at = None
        self._revert_at = None
        self.motion = ""
        self.motion_sets = 0
        self.motion_rejects = False
        self.device_entities = list(DEVICE_ENTITIES)
        self.templates = []

    def snapshot(self) -> dict:
        return {
            "entity_id": ENTITY,
            "state": self.state,
            "attributes": {
                "installed_version": self.installed,
                "latest_version": self.latest,
            },
        }

    def poll(self) -> None:
        self.polls += 1
        if self._install_at is not None:
            if self.polls - self._install_at >= self.install_delay_polls:
                self.installed = self.tag
                self.state = "on"
                self._install_at = None
                if self.revert_after_polls is not None:
                    self._revert_at = self.polls + self.revert_after_polls
        if self._revert_at is not None and self.polls >= self._revert_at:
            self.installed = OLD
            self.state = "on"

    def check_updates(self) -> None:
        self.update_calls += 1
        if self.update_calls >= self.latest_after_updates:
            self.latest = self.tag

    def install(self) -> None:
        self.install_calls += 1
        self.state = "unavailable"
        self._install_at = self.polls


class _Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    @property
    def station(self) -> FakeStation:
        return self.server.station

    def log_message(self, *args) -> None:
        pass

    def _json(self, payload: dict, code: int = 200) -> None:
        body = json.dumps(payload).encode("utf-8")
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def _authorized(self) -> bool:
        if self.headers.get("Authorization") != "Bearer test-token":
            self._json({"message": "unauthorized"}, 401)
            return False
        return True

    def do_GET(self) -> None:
        if not self._authorized():
            return
        if self.path == "/api/states/" + MOTION:
            self._json({"entity_id": MOTION, "state": self.station.motion})
            return
        if self.path != "/api/states/" + ENTITY:
            self._json({"message": "not found"}, 404)
            return
        self.station.poll()
        self._json(self.station.snapshot())

    def do_POST(self) -> None:
        if not self._authorized():
            return
        length = int(self.headers.get("Content-Length") or 0)
        payload = json.loads(self.rfile.read(length) or b"{}")
        if self.path == "/api/template":
            template = payload.get("template", "")
            self.station.templates.append(template)
            if f"device_id('{ENTITY}')" in template:
                self._json(self.station.device_entities)
            else:
                self._json(None)
            return
        if self.path == "/api/services/text/set_value" and payload.get("entity_id") == MOTION:
            self.station.motion_sets += 1
            if not self.station.motion_rejects:
                self.station.motion = payload.get("value", "")
            self._json([])
            return
        if payload.get("entity_id") != ENTITY:
            self._json({"message": "wrong entity"}, 400)
            return
        if self.path == "/api/services/homeassistant/update_entity":
            self.station.check_updates()
            self._json([])
        elif self.path == "/api/services/update/install":
            self.station.install()
            if self.station.drop_install:
                self.close_connection = True
                return
            self._json([])
        else:
            self._json({"message": "not found"}, 404)


def start_server(station: FakeStation) -> ThreadingHTTPServer:
    server = ThreadingHTTPServer(("127.0.0.1", 0), _Handler)
    server.daemon_threads = True
    server.station = station
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    return server


def run_deploy(server: ThreadingHTTPServer, *extra: str, allow: str = ALLOW) -> int:
    port = server.server_address[1]
    argv = [
        "--tag",
        TAG,
        "--ha-url",
        f"http://127.0.0.1:{port}",
        "--entity-id",
        ENTITY,
        "--token-file",
        str(_TOKEN_FILE),
        "--http-timeout",
        "2",
        "--poll-interval",
        "0.05",
        "--latest-timeout",
        "1.5",
        "--latest-retrigger",
        "0.2",
        "--install-timeout",
        "2",
        "--stability",
        "0.6",
        "--unavailable-tolerance",
        "0.6",
        "--motion-timeout",
        "0.5",
        *extra,
    ]
    if allow:
        argv += ["--motion-allow", allow]
    out = io.StringIO()
    with contextlib.redirect_stdout(out), contextlib.redirect_stderr(out):
        code = deployer.main(argv)
    captured = out.getvalue()
    assert "test-token" not in captured, "the tool printed the HA token"
    assert "192.0.2.27" not in captured, "the tool printed the allow list"
    return code


_TOKEN_FILE = None
_TOKEN_DIR = None


def setUpModule() -> None:
    global _TOKEN_FILE, _TOKEN_DIR
    _TOKEN_DIR = tempfile.TemporaryDirectory(prefix="pulsar-deploy-test-")
    _TOKEN_FILE = Path(_TOKEN_DIR.name) / "ha_token"
    _TOKEN_FILE.write_text("test-token\n", encoding="utf-8")


def tearDownModule() -> None:
    _TOKEN_DIR.cleanup()


class DeployTests(unittest.TestCase):
    def setUp(self) -> None:
        self.station = FakeStation(TAG)
        self.server = start_server(self.station)

    def tearDown(self) -> None:
        self.server.shutdown()
        self.server.server_close()

    def test_already_installed(self) -> None:
        self.station.installed = TAG
        self.station.latest = TAG
        self.assertEqual(run_deploy(self.server), 0)
        self.assertEqual(self.station.install_calls, 0)
        self.assertEqual(self.station.update_calls, 0)
        self.assertEqual(self.station.motion, "192.0.2.27")

    def test_normal_install(self) -> None:
        self.station.latest_after_updates = 2
        self.station.install_delay_polls = 2
        self.assertEqual(run_deploy(self.server), 0)
        self.assertGreaterEqual(self.station.update_calls, 2)
        self.assertEqual(self.station.install_calls, 1)
        self.assertEqual(self.station.installed, TAG)
        self.assertEqual(self.station.motion, "192.0.2.27")
        self.assertEqual(self.station.motion_sets, 1)

    def test_a_matching_allow_list_is_only_verified(self) -> None:
        self.station.installed = TAG
        self.station.motion = "192.0.2.27"
        self.assertEqual(run_deploy(self.server), 0)
        self.assertEqual(self.station.motion_sets, 0)

    def test_a_station_that_ignores_the_allow_list_fails_the_deploy(self) -> None:
        self.station.installed = TAG
        self.station.motion_rejects = True
        self.assertEqual(run_deploy(self.server), 1)
        self.assertGreaterEqual(self.station.motion_sets, 1)

    def test_the_allow_list_is_required_and_must_hold_an_address(self) -> None:
        self.station.installed = TAG
        self.assertEqual(run_deploy(self.server, allow=""), 1)
        self.assertEqual(run_deploy(self.server, allow="junk"), 1)
        self.assertEqual(self.station.motion_sets, 0)

    def test_the_motion_entity_comes_from_the_device_of_the_update_entity(self) -> None:
        self.station.installed = TAG
        self.assertEqual(run_deploy(self.server), 0)
        self.assertEqual(self.station.motion, "192.0.2.27")
        self.assertEqual(len(self.station.templates), 1)

    def test_an_explicit_motion_entity_skips_the_registry(self) -> None:
        self.station.installed = TAG
        self.assertEqual(run_deploy(self.server, "--motion-entity", MOTION), 0)
        self.assertEqual(self.station.templates, [])

    def test_a_device_without_the_text_entity_fails_the_deploy(self) -> None:
        self.station.installed = TAG
        self.station.device_entities = [ENTITY]
        self.assertEqual(run_deploy(self.server), 1)
        self.assertEqual(self.station.motion_sets, 0)

    def test_pick_motion_entity(self) -> None:
        self.assertEqual(deployer.pick_motion_entity(DEVICE_ENTITIES), MOTION)
        self.assertEqual(deployer.pick_motion_entity(["text.a_motion_allow"]), "text.a_motion_allow")
        self.assertIsNone(deployer.pick_motion_entity(["sensor.a_motion_allow_list"]))
        with self.assertRaises(deployer.HaError):
            deployer.pick_motion_entity(["text.a_motion_allow_list", "text.b_motion_allow_list"])
        self.assertEqual(deployer.canonical_allow(" ::FFFF:192.0.2.28 ,x, 10.0.0.1"), "::ffff:192.0.2.28,10.0.0.1")

    def test_latest_never_appears(self) -> None:
        self.station.latest_after_updates = 10**9
        self.assertEqual(run_deploy(self.server), 1)
        self.assertEqual(self.station.install_calls, 0)
        self.assertGreaterEqual(self.station.update_calls, 2)

    def test_install_call_drops_the_connection(self) -> None:
        self.station.drop_install = True
        self.station.install_delay_polls = 2
        self.assertEqual(run_deploy(self.server), 0)
        self.assertEqual(self.station.install_calls, 1)
        self.assertEqual(self.station.installed, TAG)

    def test_rollback_after_install(self) -> None:
        self.station.install_delay_polls = 1
        self.station.revert_after_polls = 2
        self.assertEqual(run_deploy(self.server), 1)
        self.assertEqual(self.station.installed, OLD)


if __name__ == "__main__":
    unittest.main()
