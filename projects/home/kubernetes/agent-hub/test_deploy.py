import json
import os
import shutil
import subprocess
import tempfile
import textwrap
import unittest
from pathlib import Path

import yaml

HERE = Path(__file__).resolve().parent
MANIFESTS = HERE / "manifests"
FLUX_APPS = HERE.parent / "flux/cluster/apps.yaml"
PHONE_PUSH = HERE.parent / "phone-push/manifests/phone-push.yaml"
RELAY = {"app.kubernetes.io/name": "hub-relay"}
OWNER_KEY = "B" * 42 + "A="
GUEST_KEY = "C" * 42 + "A="


def load(path):
    return [doc for doc in yaml.safe_load_all(path.read_text()) if doc]


def manifests():
    resources = yaml.safe_load((MANIFESTS / "kustomization.yaml").read_text())["resources"]
    return {(doc["kind"], doc["metadata"]["name"]): doc
            for name in resources for doc in load(MANIFESTS / name)}


class Switch(unittest.TestCase):
    def test_every_manifest_is_behind_the_one_suspended_kustomization(self):
        listed = set(yaml.safe_load((MANIFESTS / "kustomization.yaml").read_text())["resources"])
        present = {path.name for path in MANIFESTS.glob("*.yaml")} - {"kustomization.yaml"}
        self.assertEqual(listed, present)
        users = [doc for doc in load(FLUX_APPS)
                 if "kubernetes/agent-hub" in doc["spec"].get("path", "")]
        self.assertEqual([doc["metadata"]["name"] for doc in users], ["app-agent-hub"])
        self.assertIsInstance(users[0]["spec"]["suspend"], bool)

    def test_the_documented_image_objects_follow_the_deployed_ones(self):
        text = (HERE / "README.md").read_text().split("```yaml\n", 1)[1].split("```", 1)[0]
        documented = list(yaml.safe_load_all(textwrap.dedent(text)))
        images = HERE.parent / "flux/image-automation/policies/images.yaml"
        expected = [json.loads(json.dumps(doc).replace("wakegrant", "hub-relay"))
                    for doc in load(images) if doc["metadata"]["name"] == "wakegrant"]
        self.assertEqual([doc for doc in documented if doc], expected)


class Workload(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.docs = manifests()
        cls.deployment = cls.docs["Deployment", "hub-relay"]["spec"]
        cls.pod = cls.deployment["template"]["spec"]
        cls.container, = cls.pod["containers"]

    def test_one_replica_owns_the_registry(self):
        self.assertEqual(self.deployment["replicas"], 1)
        self.assertEqual(self.deployment["strategy"], {"type": "Recreate"})
        for kind, name in (("PersistentVolumeClaim", "hub-relay-data"), ("Namespace", "agent-hub")):
            self.assertEqual(self.docs[kind, name]["metadata"]["annotations"],
                             {"kustomize.toolkit.fluxcd.io/prune": "disabled"})

    def test_the_pod_has_no_privileges(self):
        self.assertIs(self.pod["automountServiceAccountToken"], False)
        self.assertIs(self.pod["securityContext"]["runAsNonRoot"], True)
        self.assertEqual(self.container["securityContext"], {
            "allowPrivilegeEscalation": False,
            "readOnlyRootFilesystem": True,
            "capabilities": {"drop": ["ALL"]},
        })
        self.assertEqual(self.container["resources"]["limits"], {"memory": "128Mi"})
        for field in ("hostNetwork", "hostPID", "hostIPC"):
            self.assertNotIn(field, self.pod)

    def test_secrets_are_files_from_two_openbao_paths(self):
        for item in self.container["env"]:
            self.assertEqual(set(item), {"name", "value"})
        spec = self.docs["ExternalSecret", "hub-relay"]["spec"]
        refs = {item["secretKey"]: (item["remoteRef"]["key"], item["remoteRef"]["property"])
                for item in spec["data"]}
        self.assertEqual(refs, {
            "relay_key.pem": ("k8s/agent-hub/relay-key", "private_key_pem"),
            "push_token": ("k8s/agent-hub/relay-push", "token"),
        })
        mounted = {item["value"].rsplit("/", 1)[1] for item in self.container["env"]
                   if item["value"].startswith("/run/secrets/hub-relay/")}
        self.assertEqual(mounted, set(refs))

    def test_only_the_tunnel_ports_leave_the_cluster(self):
        ports = self.docs["Service", "hub-relay"]["spec"]
        self.assertEqual(ports["type"], "NodePort")
        self.assertEqual(ports["externalTrafficPolicy"], "Local")
        self.assertEqual({port["targetPort"]: port["nodePort"] for port in ports["ports"]},
                         {"guards": "${HUB_GUARD_NODE_PORT}", "clients": "${HUB_CLIENT_NODE_PORT}"})
        self.assertEqual(self.docs["Service", "hub-relay-http"]["spec"]["type"], "ClusterIP")

    def test_prometheus_finds_the_http_service(self):
        monitor = self.docs["ServiceMonitor", "hub-relay"]["spec"]
        labels = self.docs["Service", "hub-relay-http"]["metadata"]["labels"]
        self.assertLessEqual(monitor["selector"]["matchLabels"].items(), labels.items())
        self.assertEqual(labels[monitor["jobLabel"]], "hub-relay")
        self.assertIn('job="hub-relay"', self.docs["PrometheusRule", "hub-relay"]
                      ["spec"]["groups"][0]["rules"][0]["expr"])


class Network(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.docs = manifests()

    def policy(self, name):
        return self.docs["NetworkPolicy", name]["spec"]

    def test_everything_else_in_the_namespace_is_denied(self):
        self.assertEqual(self.policy("default-deny"),
                         {"podSelector": {}, "policyTypes": ["Ingress", "Egress"]})

    def test_the_relay_reaches_only_the_push_service_and_dns(self):
        policy = self.policy("hub-relay")
        self.assertEqual(policy["podSelector"], {"matchLabels": RELAY})
        reached = {}
        for rule in policy["egress"]:
            peer, = rule["to"]
            self.assertEqual(set(peer), {"namespaceSelector", "podSelector"})
            namespace, = peer["namespaceSelector"]["matchLabels"].values()
            pod, = peer["podSelector"]["matchLabels"].values()
            reached[namespace, pod] = {(port["protocol"], port["port"]) for port in rule["ports"]}
        self.assertEqual(reached, {
            ("home-assistant", "phone-push"): {("TCP", 8095)},
            ("kube-system", "kube-dns"): {("TCP", 53), ("UDP", 53)},
        })

    def test_the_lan_reaches_the_tunnel_ports_and_not_http(self):
        lan, internal = self.policy("hub-relay")["ingress"]
        self.assertEqual(lan["from"], [{"ipBlock": {"cidr": "${LAN_CIDR}"}}])
        self.assertEqual({port["port"] for port in lan["ports"]}, {7443, 7444})
        self.assertEqual({port["port"] for port in internal["ports"]}, {8080})
        self.assertNotIn("${LAN_CIDR}", json.dumps(internal))

    def test_the_push_service_admits_the_relay(self):
        policy = self.docs["NetworkPolicy", "phone-push-from-hub-relay"]
        self.assertEqual(policy["metadata"]["namespace"], "home-assistant")
        deployment = next(doc for doc in load(PHONE_PUSH) if doc["kind"] == "Deployment")
        self.assertEqual(policy["spec"]["podSelector"], deployment["spec"]["selector"])
        peer, = policy["spec"]["ingress"][0]["from"]
        self.assertEqual(peer["podSelector"], {"matchLabels": RELAY})


class Alerts(unittest.TestCase):
    def test_only_an_offline_node_stays_out_of_the_chat(self):
        rules = manifests()["PrometheusRule", "hub-relay"]["spec"]["groups"][0]["rules"]
        self.assertEqual({rule["alert"]: rule["labels"]["severity"] for rule in rules}, {
            "HubRelayDown": "warning",
            "HubRelayTunnelsReplaced": "warning",
            "HubRelayVersionMismatch": "warning",
            "HubNodeOffline": "info",
        })


class Firewall(unittest.TestCase):
    VALUES = {"--lan-cidr": "192.0.2.0/24", "--guard-port": "30143", "--client-port": "30144"}

    def run_script(self, values, broken=False):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            log = root / "log"
            for name, body in {
                "id": "echo 0",
                "nft": f'echo "nft $1" >> "{log}"; {"exit 1" if broken else "exit 0"}',
                "install": f'echo "install $4" >> "{log}"; case "$4" in *.nft) cat "$3" >> "{log}";; esac',
                "systemctl": f'echo "systemctl $*" >> "{log}"',
            }.items():
                tool = root / name
                tool.write_text(f"#!/bin/sh\n{body}\n")
                tool.chmod(0o755)
            result = subprocess.run(
                ["bash", str(HERE / "firewall/apply.sh"), *(part for item in values.items() for part in item)],
                env={"PATH": f"{root}:{os.environ['PATH']}", "NFT_BIN": str(root / "nft")},
                capture_output=True, text=True)
            return result, log.read_text() if log.exists() else ""

    def test_the_rules_are_checked_loaded_and_enabled_at_boot(self):
        result, log = self.run_script(self.VALUES)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("define lan_cidr = 192.0.2.0/24", log)
        self.assertIn("define hub_ports = { 30143, 30144 }", log)
        self.assertLess(log.index("nft -c"), log.index("install /etc/home-agent-hub.nft"))
        self.assertIn("systemctl enable home-agent-hub-firewall.service", log)

    def test_rejected_rules_are_not_installed(self):
        result, log = self.run_script(self.VALUES, broken=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertNotIn("install", log)

    def test_wrong_values_change_nothing(self):
        for option, value in (("--lan-cidr", "0.0.0.0/0"), ("--lan-cidr", "192.0.2.0/24 }"),
                              ("--guard-port", "443"), ("--client-port", "30143")):
            with self.subTest(option=option, value=value):
                result, log = self.run_script({**self.VALUES, option: value})
                self.assertNotEqual(result.returncode, 0)
                self.assertEqual(log, "")

    def test_the_last_rule_drops_every_address_family(self):
        rules = [line.strip() for line in (HERE / "firewall/rules.nft").read_text().splitlines()
                 if line.strip().endswith((" accept", " drop"))]
        self.assertEqual(rules, [
            'iifname "lo" accept',
            "tcp dport != $hub_ports accept",
            "fib daddr type != local accept",
            "ip saddr $lan_cidr accept",
            "meta l4proto tcp counter drop",
        ])


@unittest.skipUnless(shutil.which("jq"), "jq is required")
class VpnPeers(unittest.TestCase):
    def setUp(self):
        self.dir = Path(tempfile.mkdtemp(prefix="hub-peers-"))
        self.addCleanup(shutil.rmtree, self.dir)
        self.write_peers("10.77.2.2/32")
        (self.dir / "full-access.keys").write_text(OWNER_KEY + "\n")
        self.loaded = self.dir / "loaded"
        nft = self.dir / "nft"
        nft.write_text(f'#!/bin/sh\ncat > "{self.loaded}"\n')
        nft.chmod(0o755)

    def write_peers(self, owner_address):
        (self.dir / "peers.json").write_text(json.dumps({"peers": [
            {"publicKey": OWNER_KEY, "allowedIp": owner_address},
            {"publicKey": GUEST_KEY, "allowedIp": "10.77.2.3/32"},
        ]}))

    def run_script(self, *args):
        return subprocess.run(
            ["bash", str(HERE / "vpn/hub-peers.sh"),
             "--relay", "192.0.2.27", "--ports", "30143,30144", *args],
            env=dict(os.environ, WG_DIR=str(self.dir), NFT_BIN=str(self.dir / "nft")),
            capture_output=True, text=True)

    def test_only_listed_keys_keep_the_lan(self):
        result = self.run_script()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("elements = { 10.77.2.2 }", result.stdout)
        self.assertNotIn("10.77.2.3", result.stdout)
        self.assertIn("ip daddr 192.0.2.27 tcp dport { 30143, 30144 } accept", result.stdout)
        self.assertEqual(result.stdout.count("counter drop"), 2)
        self.assertFalse(self.loaded.exists())

    def test_rules_are_loaded_only_on_request(self):
        self.assertEqual(self.run_script("--apply").returncode, 0)
        self.assertIn("table inet vpn_hub", self.loaded.read_text())

    def test_bad_input_loads_nothing(self):
        keys = self.dir / "full-access.keys"
        for text in ("", "not a key\n", "D" * 42 + "A=\n"):
            with self.subTest(keys=text):
                keys.write_text(text)
                self.assertNotEqual(self.run_script("--apply").returncode, 0)
        keys.write_text(OWNER_KEY + "\n")
        self.write_peers("0.0.0.0/0")
        self.assertNotEqual(self.run_script("--apply").returncode, 0)
        self.assertFalse(self.loaded.exists())


if __name__ == "__main__":
    unittest.main()
