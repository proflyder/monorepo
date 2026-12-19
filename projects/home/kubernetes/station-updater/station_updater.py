#!/usr/bin/env python3

from __future__ import annotations

import ipaddress
import json
import os
import re
import ssl
import sys
import time
import urllib.error
import urllib.request
from dataclasses import dataclass, field
from datetime import datetime, timezone
from urllib.parse import quote

HTTP_TIMEOUT = 15.0
SERVICE_ACCOUNT = "/var/run/secrets/kubernetes.io/serviceaccount"
POLICY_PATH = "/apis/image.toolkit.fluxcd.io/v1/namespaces/flux-system/imagepolicies/{name}"
REPOSITORY_PATH = "/apis/image.toolkit.fluxcd.io/v1/namespaces/flux-system/imagerepositories/{name}"
VERSION = re.compile(r"^v?(\d+)\.(\d+)\.(\d+)$")
ENTITY_ID = re.compile(r"^[a-z_]+\.[a-z0-9_]+$")
MOTION_SUFFIXES = ("_motion_allow_list", "_motion_allow")
TRANSPORT_ERRORS = (urllib.error.URLError, TimeoutError, OSError, json.JSONDecodeError)


class UpdateError(Exception):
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

    def request_scan(self, repository: str, now: str) -> None:
        patch = {"metadata": {"annotations": {"reconcile.fluxcd.io/requestedAt": now}}}
        try:
            self.http.request("PATCH", REPOSITORY_PATH.format(name=repository), patch,
                              content_type="application/merge-patch+json")
        except (urllib.error.HTTPError, *TRANSPORT_ERRORS) as error:
            raise UpdateError(f"cannot request a scan of {repository}: {error}") from None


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
                   poll=float(env.get("POLL_SECONDS", "30")))


@dataclass
class Updater:
    ha: HomeAssistant
    kube: Kube
    settings: Settings
    clock: object = time.monotonic
    sleep: object = time.sleep
    failed: set[str] = field(default_factory=set)
    button_seen: str | None = None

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
        def check():
            state = self.ha.state(self.settings.entity)
            seen = (entity_state(state), installed_version(state))
            return seen[0] != "unavailable" and seen[1] == tag, seen

        self._wait(self.settings.install_timeout, check, f"station did not report {tag} installed")

    def watch_stability(self, tag: str) -> None:
        deadline = self.clock() + self.settings.stability
        unavailable_since = None
        while True:
            now = self.clock()
            try:
                state = self.ha.state(self.settings.entity)
            except UpdateError:
                state = {"state": "unavailable"}
            if entity_state(state) == "unavailable":
                unavailable_since = now if unavailable_since is None else unavailable_since
            else:
                unavailable_since = None
                current = installed_version(state)
                if current is not None and current != tag:
                    raise UpdateError(f"station rolled back to {current} after installing {tag}")
            if unavailable_since is not None and now - unavailable_since > self.settings.unavailable_tolerance:
                raise UpdateError(f"station stayed unavailable after installing {tag}")
            if now >= deadline:
                return
            self.sleep(min(self.settings.poll / 6, max(0.0, deadline - now)))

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

    def install(self, tag: str, before: str | None) -> bool:
        log("install-start", tag=tag, installed=before)
        try:
            self.wait_offer(tag)
            self.start_install()
            self.wait_installed(tag)
            self.watch_stability(tag)
            self.apply_motion_allow()
        except UpdateError as error:
            self.failed.add(tag)
            try:
                after = installed_version(self.ha.state(self.settings.entity))
            except UpdateError:
                after = None
            log("install-failed", tag=tag, error=str(error), installed=after,
                rolled_back=after is not None and after != tag)
            return False
        log("install-done", tag=tag, previous=before)
        return True

    def check_button(self, now_iso: str) -> bool:
        if not self.settings.button:
            return False
        try:
            pressed = entity_state(self.ha.state(self.settings.button))
        except UpdateError as error:
            log("button-unreadable", error=str(error))
            return False
        if self.button_seen is None:
            self.button_seen = pressed
            return False
        if pressed == self.button_seen or pressed in ("unknown", "unavailable"):
            return False
        self.button_seen = pressed
        self.failed.clear()
        try:
            self.kube.request_scan(self.settings.policy, now_iso)
        except UpdateError as error:
            log("scan-request-failed", error=str(error))
        log("button-pressed", at=pressed)
        return True

    def tick(self, now_iso: str) -> str:
        self.check_button(now_iso)
        desired = self.kube.latest_tag(self.settings.policy)
        installed = installed_version(self.ha.state(self.settings.entity))
        action = decide(desired, installed, self.failed)
        if action == "install":
            return "installed" if self.install(desired, installed) else "failed"
        return action

    def run(self) -> None:
        last = None
        while True:
            try:
                outcome = self.tick(datetime.now(timezone.utc).isoformat(timespec="seconds"))
            except UpdateError as error:
                outcome = "error"
                log("tick-error", error=str(error))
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
    log("started", entity=settings.entity, policy=settings.policy, button=settings.button or None)
    updater.run()
    return 0


if __name__ == "__main__":
    sys.exit(main())
