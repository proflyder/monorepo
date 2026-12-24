#!/usr/bin/env python3
from __future__ import annotations

import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

import yaml

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
CHART = HERE / "chart"
PROXY_CONFIG = (
    ROOT / "solutions" / "voice-proxy" / "crates" / "voice-proxy" / "src" / "config.rs"
)
CANCEL_PHRASES = PROXY_CONFIG.parent / "domain" / "cancel.rs"
HA_CONFIG = ROOT / "projects" / "home-assistant" / "ha-voice"
sys.path.insert(0, str(HA_CONFIG))

from hassil_sentences import Sentences

REPAIR_TABLE = CHART / "files" / "voice-repair.yaml"
REPAIR_FIXTURES = ROOT / "solutions" / "voice-proxy" / "testdata" / "repair"
NEVER_REPAIRED = {
    "StationCancel",
    "StationMusicPlayQuery",
    "StationNoteAdd",
    "StationNoteDelete",
    "StationNoteSearch",
    "StationTimeRouteAlarm",
    "StationTimeRouteRemind",
    "StationTimeRouteReminder",
    "StationTimeRouteTimer",
    "StationTimeRouteWake",
}
EXACT_WORDS_ONLY = {"KompOff", "KompUnlock", "StationGatewayOn"}
PROXY_README = ROOT / "solutions" / "voice-proxy" / "README.md"

REQUIRED_ENV = (
    "VOICE_PROXY_BIND",
    "VOICE_PROXY_PORT",
    "VOICE_HA_URL",
    "VOICE_HA_TOKEN_FILE",
    "VOICE_PROFILE_ENTITY",
    "VOICE_SATELLITE",
    "VOICE_MEDIA_PLAYER",
    "VOICE_ANNOUNCE_SCRIPT",
    "VOICE_GATEWAY_URL",
    "VOICE_GATEWAY_TOKEN_FILE",
    "VOICE_SCHEDULER_URL",
    "VOICE_SCHEDULER_TOKEN_FILE",
    "ASSISTANT_ROUTES_FILE",
    "VOICE_REPAIR_FILE",
)
EXPECTED_SECRETS = {
    "ha-token": ("ha-service-token", "token"),
    "voice-gateway": ("mcp-gateway-voice", "token"),
    "scheduler": ("scheduler-auth", "service_token"),
    "assistant-keys": ("assistant-keys", None),
}
VALUES = {
    "nodeName": "example-node",
    "storage": {},
    "workloads": {
        "piper": {"replicas": 1, "containers": [{"name": "piper", "image": "example.invalid/piper:1"}],
                  "volumes": []},
        "retired": {"replicas": 1, "containers": [{"name": "retired", "image": "example.invalid/retired:1"}],
                    "volumes": []},
    },
    "voiceProxy": {
        "enabled": True,
        "image": "ghcr.io/proflyder/voice-proxy@sha256:" + "0" * 64,
        "haUrl": "http://192.0.2.28:8123",
    },
}


def render(values: dict) -> list[dict]:
    with tempfile.NamedTemporaryFile(mode="w", suffix=".yaml") as handle:
        yaml.safe_dump(values, handle)
        handle.flush()
        output = subprocess.check_output(["helm", "template", "runtime", str(CHART), "-f", handle.name])
    return [document for document in yaml.safe_load_all(output) if document]


def deployments(values: dict) -> dict[str, dict]:
    return {doc["metadata"]["name"]: doc for doc in render(values) if doc["kind"] == "Deployment"}


@unittest.skipUnless(shutil.which("helm"), "Helm is required for chart contracts")
class VoiceProxyDeployment(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.pod = deployments(VALUES)["voice-proxy"]["spec"]["template"]["spec"]
        cls.container = cls.pod["containers"][0]
        cls.env = {item["name"]: item["value"] for item in cls.container["env"]}

    def test_only_known_private_workloads_and_the_proxy_are_rendered(self):
        self.assertEqual(set(deployments(VALUES)), {"piper", "voice-proxy"})

    def test_proxy_is_off_without_the_release_values(self):
        self.assertNotIn("voice-proxy", deployments(dict(VALUES, voiceProxy={"enabled": False})))

    def test_every_variable_is_set_and_read_by_the_proxy(self):
        self.assertEqual(set(REQUIRED_ENV) - set(self.env), set())
        source = PROXY_CONFIG.read_text(encoding="utf-8")
        readme = PROXY_README.read_text(encoding="utf-8")
        for name in REQUIRED_ENV:
            with self.subTest(name=name):
                self.assertIn(f'env = "{name}"', source)
                self.assertIn(name, readme)

    def test_the_repair_table_is_mounted_and_a_change_restarts_the_pod(self):
        documents = render(VALUES)
        config = next(doc for doc in documents if doc["kind"] == "ConfigMap" and doc["metadata"]["name"] == "voice-repair")
        self.assertEqual(
            yaml.safe_load(config["data"]["table.yaml"]), yaml.safe_load(REPAIR_TABLE.read_text(encoding="utf-8"))
        )
        volumes = {volume["name"]: volume for volume in self.pod["volumes"]}
        self.assertEqual(volumes["voice-repair"]["configMap"]["name"], "voice-repair")
        template = deployments(VALUES)["voice-proxy"]["spec"]["template"]
        self.assertRegex(template["metadata"]["annotations"]["checksum/voice-repair"], r"^[0-9a-f]{64}$")

    def test_tokens_come_from_mounted_secrets_never_inline(self):
        volumes = {volume["name"]: volume for volume in self.pod["volumes"]}
        for name, (secret, key) in EXPECTED_SECRETS.items():
            with self.subTest(volume=name):
                self.assertEqual(volumes[name]["secret"]["secretName"], secret)
                items = volumes[name]["secret"].get("items", [])
                self.assertEqual([item["key"] for item in items], [key] if key else [])
        for name, value in self.env.items():
            self.assertNotRegex(value, r"[0-9a-fA-F]{32,}", name)

    def test_the_pod_shares_the_host_network_and_runs_unprivileged(self):
        self.assertTrue(self.pod["hostNetwork"])
        self.assertFalse(self.pod["automountServiceAccountToken"])
        self.assertEqual(self.pod["securityContext"]["fsGroup"], self.pod["securityContext"]["runAsUser"])
        self.assertTrue(self.container["securityContext"]["readOnlyRootFilesystem"])
        self.assertEqual(self.container["readinessProbe"]["tcpSocket"]["port"], 8643)

    def test_routing_gate_stays_off_by_default_in_the_proxy(self):
        source = PROXY_CONFIG.read_text(encoding="utf-8")
        self.assertIn("pub fn routing_enabled(&self) -> bool", source)
        for name in ("VOICE_GATEWAY_URL", "VOICE_HA_URL"):
            self.assertRegex(source, rf'env = "{name}"[\s\S]{{0,80}}default_value = ""', name)
        readme = PROXY_README.read_text(encoding="utf-8")
        self.assertIn("Routing is enabled only when", readme)
        self.assertIn("partially configured", readme)


class HomeAssistantContract(unittest.TestCase):
    def test_a_follow_up_knows_every_cancel_phrase_of_home_assistant(self):
        source = CANCEL_PHRASES.read_text(encoding="utf-8")
        block = source.split("DEFAULT_CANCEL_PHRASES", 1)[1].split("];", 1)[0]
        control = yaml.safe_load(
            (HA_CONFIG / "custom_sentences/ru/station_control.yaml").read_text(encoding="utf-8")
        )
        sentences = [
            sentence
            for group in control["intents"]["StationCancel"]["data"]
            for sentence in group["sentences"]
        ]
        self.assertEqual(set(re.findall(r'"([^"]+)"', block)), set(sentences))

    def test_the_chart_names_entities_that_the_configuration_defines(self):
        entities = yaml.safe_load((CHART / "values.yaml").read_text())["voiceProxy"]["entities"]
        for key, name in (("profile", "input_select"), ("announceScript", "scripts")):
            defined = yaml.safe_load((HA_CONFIG / f"{name}.yaml").read_text(encoding="utf-8"))
            self.assertIn(entities[key].split(".", 1)[1], defined)


class CommandRepairContract(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.table = yaml.safe_load(REPAIR_TABLE.read_text(encoding="utf-8"))
        cls.sentences = Sentences()

    def test_the_proxy_tests_use_the_deployed_table(self):
        fixture = yaml.safe_load((REPAIR_FIXTURES / "table.yaml").read_text(encoding="utf-8"))
        self.assertEqual(fixture, self.table)

    def test_every_intent_is_listed_or_excluded_on_purpose(self):
        intents = set(self.sentences.intents.intents)
        self.assertEqual(set(self.table["intents"]) | NEVER_REPAIRED, intents)
        self.assertFalse(set(self.table["intents"]) & NEVER_REPAIRED)
        exact = {name for name, permission in self.table["intents"].items() if permission == "wake_word"}
        self.assertEqual(exact, EXACT_WORDS_ONLY)

    def test_repairable_intents_need_no_device(self):
        scripts = yaml.safe_load((HA_CONFIG / "intent_scripts.yaml").read_text(encoding="utf-8"))
        for name in self.table["intents"]:
            with self.subTest(intent=name):
                self.assertNotRegex(str(scripts[name]), r"device_id|satellite_id|preferred_area_id")

    def test_heard_texts_end_in_the_expected_intent(self):
        cases = yaml.safe_load((REPAIR_FIXTURES / "cases.yaml").read_text(encoding="utf-8"))
        for case in cases:
            with self.subTest(heard=case["heard"]):
                self.assertIsNone(self.sentences.match(case["heard"]), "matches without a repair")
                self.assertEqual(self.chosen(case["candidates"]), case["intent"])

    def chosen(self, candidates):
        found = [(item["kind"], match[0]) for item in candidates if (match := self.sentences.match(item["text"]))]
        if len({intent for _, intent in found}) != 1:
            return None
        intent = found[0][1]
        permission = "any" if intent == "StationCancel" else self.table["intents"].get(intent)
        allowed = permission == "any" or (permission and any(kind == permission for kind, _ in found))
        return intent if allowed else None


if __name__ == "__main__":
    unittest.main(verbosity=2)
