import pathlib
import re
import subprocess
import unittest

import yaml

HERE = pathlib.Path(__file__).resolve().parent
VERSIONS = (HERE.parent / "versions.sh").read_text()


def render():
    out = subprocess.run(["kubectl", "kustomize", str(HERE)], check=True, capture_output=True, text=True).stdout
    return [doc for doc in yaml.safe_load_all(out) if doc]


class Manifests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.docs = render()
        cls.by_kind = {}
        for doc in cls.docs:
            cls.by_kind.setdefault(doc["kind"], {})[doc["metadata"]["name"]] = doc

    def test_role_is_limited_to_the_firmware_policy(self):
        role = self.by_kind["Role"]["station-updater"]
        self.assertEqual(role["metadata"]["namespace"], "flux-system")
        for rule in role["rules"]:
            self.assertEqual(rule["resourceNames"], ["pulsar-firmware"])
            self.assertNotIn("delete", rule["verbs"])
        binding = self.by_kind["RoleBinding"]["station-updater"]
        self.assertEqual(binding["subjects"],
                         [{"kind": "ServiceAccount", "name": "station-updater", "namespace": "home-assistant"}])

    def test_base_image_is_pinned_from_versions(self):
        pinned = re.search(r"(?m)^STATION_UPDATER_BASE_IMAGE=(\S+)$", VERSIONS).group(1)
        container = self.by_kind["Deployment"]["station-updater"]["spec"]["template"]["spec"]["containers"][0]
        self.assertEqual(container["image"], pinned)
        self.assertRegex(pinned, r"@sha256:[0-9a-f]{64}$")

    def test_code_comes_from_the_hashed_config_map(self):
        spec = self.by_kind["Deployment"]["station-updater"]["spec"]["template"]["spec"]
        code = next(v for v in spec["volumes"] if v["name"] == "code")["configMap"]["name"]
        self.assertRegex(code, r"^station-updater-code-[a-z0-9]{10}$")
        self.assertIn(code, self.by_kind["ConfigMap"])
        self.assertEqual(self.by_kind["ConfigMap"][code]["metadata"]["namespace"], "home-assistant")

    def test_secrets_come_from_openbao(self):
        secret = self.by_kind["ExternalSecret"]["station-updater"]["spec"]
        self.assertEqual(secret["dataFrom"], [{"extract": {"key": "k8s/home-assistant/station-updater"}}])
        catalog = (HERE.parents[3] / "platform/workstation/catalog.json").read_text()
        self.assertIn("k8s/home-assistant/station-updater", catalog)

    def test_only_monitoring_reaches_the_metrics_port(self):
        policy = self.by_kind["NetworkPolicy"]["station-updater"]["spec"]
        self.assertEqual(policy["ingress"], [{
            "from": [{"namespaceSelector": {"matchLabels": {"kubernetes.io/metadata.name": "monitoring"}}}],
            "ports": [{"protocol": "TCP", "port": 9120}],
        }])

    def test_failed_set_lives_in_a_config_map_flux_creates_once(self):
        state = self.by_kind["ConfigMap"]["station-updater-state"]
        self.assertEqual(state["metadata"]["annotations"]["kustomize.toolkit.fluxcd.io/ssa"], "IfNotPresent")
        role = self.by_kind["Role"]["station-updater-state"]
        self.assertEqual(role["metadata"]["namespace"], "home-assistant")
        self.assertEqual(role["rules"], [{"apiGroups": [""], "resources": ["configmaps"],
                                          "resourceNames": ["station-updater-state"], "verbs": ["get", "patch"]}])
        env = {e["name"]: e.get("value") for e in
               self.by_kind["Deployment"]["station-updater"]["spec"]["template"]["spec"]["containers"][0]["env"]}
        self.assertEqual(env["STATE_CONFIGMAP"], "station-updater-state")
        self.assertEqual(env["METRICS_PORT"], "9120")


if __name__ == "__main__":
    unittest.main()
