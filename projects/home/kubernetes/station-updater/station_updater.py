#!/usr/bin/env python3

from __future__ import annotations

import ipaddress
import json
import os
import re
import ssl
import sys
import threading
import time
import urllib.error
import urllib.request
from dataclasses import dataclass, field
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from datetime import datetime, timezone
from urllib.parse import quote

HTTP_TIMEOUT = 15.0
SERVICE_ACCOUNT = "/var/run/secrets/kubernetes.io/serviceaccount"
POLICY_PATH = "/apis/image.toolkit.fluxcd.io/v1/namespaces/flux-system/imagepolicies/{name}"
REPOSITORY_PATH = "/apis/image.toolkit.fluxcd.io/v1/namespaces/flux-system/imagerepositories/{name}"
STATE_PATH = "/api/v1/namespaces/{namespace}/configmaps/{name}"
STATE_KEY = "failed"
OFFLINE_STATES = ("unavailable", "unknown")
VERSION = re.compile(r"^v?(\d+)\.(\d+)\.(\d+)$")
ENTITY_ID = re.compile(r"^[a-z_]+\.[a-z0-9_]+$")
MOTION_SUFFIXES = ("_motion_allow_list", "_motion_allow")
TRANSPORT_ERRORS = (urllib.error.URLError, TimeoutError, OSError, json.JSONDecodeError)


class UpdateError(Exception):
    pass


class StationFailure(UpdateError):
    pass


def log(event: str, **fields) -> None:
    record = {"time": datetime.now(timezone.utc).isoformat(timespec="seconds"), "event": event, **fields}
    print(json.dumps(record, sort_keys=True), flush=True)


def parse_version(value) -> tuple[int, int, int] | None:
    match = VERSION.match(str(value or "").strip())
    return tuple(int(part) for part in match.groups()) if match else None


def decide(desired: str | None, installed: str | None, failed: set[str]) -> str:
    wanted = parse_version(desired)
    if wanted is None:
        return "no-release"
    if desired in failed:
        return "failed-before"
    current = parse_version(installed)
    if current is None:
        return "install"
    if wanted == current:
        return "up-to-date"
    if wanted < current:
        return "newer-installed"
    return "install"


def canonical_allow(value: str) -> str:
    peers = []
    for part in str(value or "").split(","):
        try:
            peers.append(str(ipaddress.ip_address(part.strip())))
        except ValueError:
            continue
    return ",".join(peers)


def pick_motion_entity(entities: list[str]) -> str | None:
    for suffix in MOTION_SUFFIXES:
        matches = sorted(e for e in entities if e.startswith("text.") and e.endswith(suffix))
        if len(matches) == 1:
            return matches[0]
        if matches:
            raise UpdateError(f"several motion allow list entities: {', '.join(matches)}")
    return None


class Http:
    def __init__(self, base: str, token: str, context: ssl.SSLContext | None = None, timeout: float = HTTP_TIMEOUT):
        self.base = base.rstrip("/")
        self._token = token
        self.context = context
        self.timeout = timeout

    def request(self, method: str, path: str, payload=None, content_type: str = "application/json"):
        data = None if payload is None else json.dumps(payload).encode("utf-8")
        request = urllib.request.Request(self.base + path, data=data, method=method)
        request.add_header("Authorization", "Bearer " + self._token)
        request.add_header("Content-Type", content_type)
        with urllib.request.urlopen(request, timeout=self.timeout, context=self.context) as response:
            body = response.read()
        return json.loads(body) if body else None


class HomeAssistant:
    def __init__(self, http: Http):
        self.http = http

    def state(self, entity: str) -> dict:
        try:
            return self.http.request("GET", "/api/states/" + quote(entity, safe="")) or {}
        except urllib.error.HTTPError as error:
            raise UpdateError(f"GET state {entity} failed with HTTP {error.code}") from None
        except TRANSPORT_ERRORS as error:
            raise UpdateError(f"GET state {entity} failed: {error}") from None

    def call(self, domain: str, service: str, payload: dict):
        return self.http.request("POST", f"/api/services/{domain}/{service}", payload)

    def device_entities(self, entity: str) -> list[str]:
        if not ENTITY_ID.match(entity):
            raise UpdateError(f"invalid entity id {entity!r}")
        template = "{{ device_entities(device_id('%s')) | tojson }}" % entity
        try:
            entities = self.http.request("POST", "/api/template", {"template": template})
        except (urllib.error.HTTPError, *TRANSPORT_ERRORS) as error:
            raise UpdateError(f"template call failed: {error}") from None
        if not isinstance(entities, list):
            raise UpdateError(f"{entity} has no device in the Home Assistant registry")
        return [item for item in entities if isinstance(item, str)]


class Kube:
    def __init__(self, http: Http):
        self.http = http

    @classmethod
    def in_cluster(cls) -> "Kube":
        host = os.environ["KUBERNETES_SERVICE_HOST"]
        port = os.environ.get("KUBERNETES_SERVICE_PORT", "443")
        with open(f"{SERVICE_ACCOUNT}/token", encoding="utf-8") as handle:
            token = handle.read().strip()
        context = ssl.create_default_context(cafile=f"{SERVICE_ACCOUNT}/ca.crt")
        return cls(Http(f"https://{host}:{port}", token, context))

    def latest_tag(self, policy: str) -> str | None:
        try:
            doc = self.http.request("GET", POLICY_PATH.format(name=policy)) or {}
        except (urllib.error.HTTPError, *TRANSPORT_ERRORS) as error:
            raise UpdateError(f"cannot read ImagePolicy {policy}: {error}") from None
        latest = (doc.get("status") or {}).get("latestRef") or {}
        tag = latest.get("tag")
        return tag if isinstance(tag, str) else None

    def read_failed(self, namespace: str, name: str) -> set[str]:
        try:
            doc = self.http.request("GET", STATE_PATH.format(namespace=namespace, name=name)) or {}
        except (urllib.error.HTTPError, *TRANSPORT_ERRORS) as error:
            raise UpdateError(f"cannot read ConfigMap {namespace}/{name}: {error}") from None
        return decode_failed((doc.get("data") or {}).get(STATE_KEY))

    def write_failed(self, namespace: str, name: str, failed: set[str]) -> None:
        patch = {"data": {STATE_KEY: encode_failed(failed)}}
        try:
            self.http.request("PATCH", STATE_PATH.format(namespace=namespace, name=name), patch,
                              content_type="application/merge-patch+json")
        except (urllib.error.HTTPError, *TRANSPORT_ERRORS) as error:
            raise UpdateError(f"cannot write ConfigMap {namespace}/{name}: {error}") from None

    def request_scan(self, repository: str, now: str) -> None:
        patch = {"metadata": {"annotations": {"reconcile.fluxcd.io/requestedAt": now}}}
        try:
            self.http.request("PATCH", REPOSITORY_PATH.format(name=repository), patch,
                              content_type="application/merge-patch+json")
        except (urllib.error.HTTPError, *TRANSPORT_ERRORS) as error:
            raise UpdateError(f"cannot request a scan of {repository}: {error}") from None


def decode_failed(raw) -> set[str]:
    try:
        value = json.loads(raw) if raw else []
    except (TypeError, json.JSONDecodeError):
        return set()
    if not isinstance(value, list):
        return set()
    return {item for item in value if isinstance(item, str) and parse_version(item) is not None}


def encode_failed(failed: set[str]) -> str:
    return json.dumps(sorted(failed, key=lambda tag: parse_version(tag) or (0, 0, 0)))


class Metrics:
    def __init__(self):
        self._lock = threading.Lock()
        self.install_failed_total = 0
        self.installed_total = 0
        self.failed_versions: set[str] = set()
        self.outcome = ""
        self.station_unavailable = 0

    def update(self, **values) -> None:
        with self._lock:
            for key, value in values.items():
                setattr(self, key, value)

    def count(self, name: str) -> None:
        with self._lock:
            setattr(self, name, getattr(self, name) + 1)

    def render(self) -> str:
        with self._lock:
            lines = [
                "# TYPE station_updater_install_failed_total counter",
                f"station_updater_install_failed_total {self.install_failed_total}",
                "# TYPE station_updater_installed_total counter",
                f"station_updater_installed_total {self.installed_total}",
                "# TYPE station_updater_failed_versions gauge",
                f"station_updater_failed_versions {len(self.failed_versions)}",
                "# TYPE station_updater_failed_version gauge",
            ]
            lines += [f'station_updater_failed_version{{tag="{tag}"}} 1' for tag in sorted(self.failed_versions)]
            lines += [
                "# TYPE station_updater_station_unavailable gauge",
                f"station_updater_station_unavailable {self.station_unavailable}",
            ]
            if self.outcome:
                lines += [
                    "# TYPE station_updater_last_outcome gauge",
                    f'station_updater_last_outcome{{outcome="{self.outcome}"}} 1',
                ]
        return "\n".join(lines) + "\n"


def serve_metrics(metrics: Metrics, port: int) -> ThreadingHTTPServer:
    class Handler(BaseHTTPRequestHandler):
        def do_GET(self):
            if self.path != "/metrics":
                self.send_error(404)
                return
            body = metrics.render().encode("utf-8")
            self.send_response(200)
            self.send_header("Content-Type", "text/plain; version=0.0.4")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def log_message(self, *args):
            return

    server = ThreadingHTTPServer(("0.0.0.0", port), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server


def attributes(state: dict) -> dict:
    value = state.get("attributes")
    return value if isinstance(value, dict) else {}


def installed_version(state: dict) -> str | None:
    value = attributes(state).get("installed_version")
    return value if isinstance(value, str) else None


def latest_version(state: dict) -> str | None:
    value = attributes(state).get("latest_version")
    return value if isinstance(value, str) else None


def entity_state(state: dict) -> str:
    value = state.get("state")
    return value if isinstance(value, str) else "unknown"


@dataclass
class Settings:
    entity: str
    motion_allow: str
    button: str = ""
    policy: str = "pulsar-firmware"
    poll: float = 30.0
    offer_timeout: float = 300.0
    retrigger: float = 30.0
    install_timeout: float = 600.0
    stability: float = 90.0
    unavailable_tolerance: float = 30.0
    motion_timeout: float = 120.0
    state_namespace: str = ""
    state_name: str = ""
    metrics_port: int = 0

    @classmethod
    def from_env(cls, env=os.environ) -> "Settings":
        entity = env.get("ENTITY_ID", "")
        if not ENTITY_ID.match(entity):
            raise UpdateError("ENTITY_ID must be a Home Assistant update entity id")
        motion = env.get("MOTION_ALLOW", "")
        if not canonical_allow(motion):
            raise UpdateError("MOTION_ALLOW must hold at least one address")
        button = env.get("BUTTON_ENTITY", "")
        if button and not ENTITY_ID.match(button):
            raise UpdateError("BUTTON_ENTITY must be an entity id")
        return cls(entity=entity, motion_allow=motion, button=button,
                   policy=env.get("IMAGE_POLICY", "pulsar-firmware"),
                   poll=float(env.get("POLL_SECONDS", "30")),
                   state_namespace=env.get("STATE_NAMESPACE", ""),
                   state_name=env.get("STATE_CONFIGMAP", ""),
                   metrics_port=int(env.get("METRICS_PORT", "0")))


@dataclass
class Updater:
    ha: HomeAssistant
    kube: Kube
    settings: Settings
    clock: object = time.monotonic
    sleep: object = time.sleep
    failed: set[str] = field(default_factory=set)
    unfinished: str | None = None
    button_seen: str | None = None
    metrics: Metrics = field(default_factory=Metrics)

    def persists(self) -> bool:
        return bool(self.settings.state_namespace and self.settings.state_name)

    def load_failed(self) -> None:
        if self.persists():
            self.failed = self.kube.read_failed(self.settings.state_namespace, self.settings.state_name)
            log("failed-loaded", failed=sorted(self.failed))
        self.metrics.update(failed_versions=set(self.failed))

    def save_failed(self) -> None:
        self.metrics.update(failed_versions=set(self.failed))
        if not self.persists():
            return
        try:
            self.kube.write_failed(self.settings.state_namespace, self.settings.state_name, self.failed)
        except UpdateError as error:
            log("failed-save-error", error=str(error))

    def _wait(self, timeout: float, check, what: str):
        deadline = self.clock() + timeout
        last = None
        while True:
            try:
                done, last = check()
            except UpdateError as error:
                done, last = False, str(error)
            if done:
                return last
            if self.clock() >= deadline:
                raise UpdateError(f"{what} within {timeout:g} s (last: {last!r})")
            self.sleep(min(self.settings.poll / 6, max(0.0, deadline - self.clock())))

    def wait_offer(self, tag: str) -> None:
        entity = self.settings.entity
        next_trigger = [0.0]

        def check():
            if self.clock() >= next_trigger[0]:
                try:
                    self.ha.call("homeassistant", "update_entity", {"entity_id": entity})
                except (urllib.error.HTTPError, *TRANSPORT_ERRORS) as error:
                    log("update-entity-failed", error=str(error))
                next_trigger[0] = self.clock() + self.settings.retrigger
            offered = latest_version(self.ha.state(entity))
            return offered == tag, offered

        self._wait(self.settings.offer_timeout, check, f"Home Assistant did not offer {tag}")

    def start_install(self) -> None:
        try:
            self.ha.call("update", "install", {"entity_id": self.settings.entity})
        except urllib.error.HTTPError as error:
            if error.code < 500:
                raise UpdateError(f"update.install failed with HTTP {error.code}") from None
            log("install-call-restarting", status=error.code)
        except TRANSPORT_ERRORS as error:
            log("install-call-restarting", error=str(error))

    def wait_installed(self, tag: str) -> None:
        seen = (None, None)

        def check():
            nonlocal seen
            seen = (None, None)
            state = self.ha.state(self.settings.entity)
            seen = (entity_state(state), installed_version(state))
            return seen[0] != "unavailable" and seen[1] == tag, seen

        try:
            self._wait(self.settings.install_timeout, check, f"station did not report {tag} installed")
        except UpdateError as error:
            if seen[0] == "unavailable" or seen[1] is not None:
                raise StationFailure(str(error)) from None
            raise

    def watch_stability(self, tag: str) -> None:
        deadline = self.clock() + self.settings.stability
        unavailable_since = None
        while True:
            now = self.clock()
            try:
                state = self.ha.state(self.settings.entity)
            except UpdateError:
                if now >= deadline:
                    raise
                unavailable_since = None
                self.sleep(min(self.settings.poll / 6, deadline - now))
                continue
            if entity_state(state) == "unavailable":
                unavailable_since = now if unavailable_since is None else unavailable_since
            else:
                unavailable_since = None
                current = installed_version(state)
                if current is not None and current != tag:
                    raise StationFailure(f"station rolled back to {current} after installing {tag}")
            if unavailable_since is not None and now - unavailable_since > self.settings.unavailable_tolerance:
                raise StationFailure(f"station stayed unavailable after installing {tag}")
            if now >= deadline and unavailable_since is None:
                return
            self.sleep(self.settings.poll / 6 if now >= deadline
                       else min(self.settings.poll / 6, deadline - now))

    def apply_motion_allow(self) -> None:
        entity = pick_motion_entity(self.ha.device_entities(self.settings.entity))
        if entity is None:
            raise UpdateError(f"the device of {self.settings.entity} has no motion allow list entity")
        wanted = canonical_allow(self.settings.motion_allow)

        def check():
            current = entity_state(self.ha.state(entity))
            if current != wanted:
                try:
                    self.ha.call("text", "set_value", {"entity_id": entity, "value": wanted})
                except (urllib.error.HTTPError, *TRANSPORT_ERRORS) as error:
                    log("motion-set-failed", error=str(error))
            return current == wanted, current

        self._wait(self.settings.motion_timeout, check, f"{entity} did not take the motion allow list")

    def install(self, tag: str, before: str | None) -> str:
        resumed = self.unfinished == tag and before == tag
        log("install-resume" if resumed else "install-start", tag=tag, installed=before)
        self.unfinished = tag
        try:
            if not resumed:
                self.wait_offer(tag)
                self.start_install()
                self.wait_installed(tag)
            self.watch_stability(tag)
            self.apply_motion_allow()
        except StationFailure as error:
            self.unfinished = None
            self.failed.add(tag)
            self.metrics.count("install_failed_total")
            self.save_failed()
            try:
                after = installed_version(self.ha.state(self.settings.entity))
            except UpdateError:
                after = None
            log("install-failed", tag=tag, error=str(error), installed=after,
                rolled_back=after is not None and after != tag)
            return "failed"
        except UpdateError as error:
            log("install-unfinished", tag=tag, error=str(error))
            return "unfinished"
        self.unfinished = None
        self.metrics.count("installed_total")
        self.forget_older_failures(tag)
        log("install-done", tag=tag, previous=before)
        return "installed"

    def forget_older_failures(self, tag: str) -> None:
        newer = {item for item in self.failed if parse_version(item) > parse_version(tag)}
        if newer != self.failed:
            self.failed = newer
            self.save_failed()

    def check_button(self, now_iso: str) -> bool:
        if not self.settings.button:
            return False
        try:
            pressed = entity_state(self.ha.state(self.settings.button))
        except UpdateError as error:
            log("button-unreadable", error=str(error))
            return False
        if pressed in OFFLINE_STATES or pressed == self.button_seen:
            return False
        if self.button_seen is None:
            self.button_seen = pressed
            return False
        self.button_seen = pressed
        self.failed.clear()
        self.save_failed()
        try:
            self.kube.request_scan(self.settings.policy, now_iso)
        except UpdateError as error:
            log("scan-request-failed", error=str(error))
        log("button-pressed", at=pressed)
        return True

    def tick(self, now_iso: str) -> str:
        self.check_button(now_iso)
        desired = self.kube.latest_tag(self.settings.policy)
        state = self.ha.state(self.settings.entity)
        offline = entity_state(state) in OFFLINE_STATES
        self.metrics.update(station_unavailable=int(offline))
        if offline:
            return "station-unavailable"
        installed = installed_version(state)
        action = decide(desired, installed, self.failed)
        if action == "install" or (action == "up-to-date" and self.unfinished == desired):
            return self.install(desired, installed)
        return action

    def run(self) -> None:
        last = None
        while True:
            try:
                self.load_failed()
                break
            except UpdateError as error:
                log("failed-load-error", error=str(error))
                self.sleep(self.settings.poll)
        while True:
            try:
                outcome = self.tick(datetime.now(timezone.utc).isoformat(timespec="seconds"))
            except UpdateError as error:
                outcome = "error"
                log("tick-error", error=str(error))
            self.metrics.update(outcome=outcome)
            if outcome != last:
                log("tick", outcome=outcome)
                last = outcome
            self.sleep(self.settings.poll)


def main(env=os.environ) -> int:
    try:
        settings = Settings.from_env(env)
        token_file = env.get("HA_TOKEN_FILE", "")
        with open(token_file, encoding="utf-8") as handle:
            token = handle.read().strip()
        if not token or not env.get("HA_URL"):
            raise UpdateError("HA_URL and HA_TOKEN_FILE are required")
        updater = Updater(HomeAssistant(Http(env["HA_URL"], token)), Kube.in_cluster(), settings)
    except (UpdateError, OSError, KeyError, ValueError) as error:
        log("startup-failed", error=str(error))
        return 1
    if settings.metrics_port:
        serve_metrics(updater.metrics, settings.metrics_port)
    log("started", entity=settings.entity, policy=settings.policy, button=settings.button or None)
    updater.run()
    return 0


if __name__ == "__main__":
    sys.exit(main())
