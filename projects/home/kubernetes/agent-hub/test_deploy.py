import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path

import yaml

HERE = Path(__file__).resolve().parent
MANIFESTS = HERE / "manifests"
FLUX_APPS = HERE.parent / "flux/cluster/apps.yaml"
PHONE_PUSH = HERE.parent / "phone-push/manifests/phone-push.yaml"
RELAY = {"app.kubernetes.io/name": "hub-relay"}


def load(path):
    return [doc for doc in yaml.safe_load_all(path.read_text()) if doc]


def manifests():
    resources = yaml.safe_load((MANIFESTS / "kustomization.yaml").read_text())["resources"]
    return {(doc["kind"], doc["metadata"]["name"]): doc
            for name in resources for doc in load(MANIFESTS / name)}


class Switch(unittest.TestCase):
    def test_every_manifest_is_behind_one_kustomization(self):
        listed = set(yaml.safe_load((MANIFESTS / "kustomization.yaml").read_text())["resources"])
        present = {path.name for path in MANIFESTS.glob("*.yaml")} - {"kustomization.yaml"}
        self.assertEqual(listed, present)
        users = [doc for doc in load(FLUX_APPS)
                 if "kubernetes/agent-hub" in doc["spec"].get("path", "")]
        self.assertEqual([doc["metadata"]["name"] for doc in users], ["app-agent-hub"])
        self.assertIs(users[0]["spec"]["suspend"], False)

    def test_the_image_objects_follow_the_other_services(self):
        images = HERE.parent / "flux/image-automation/policies/images.yaml"
        expected = [json.loads(json.dumps(doc).replace("wakegrant", "hub-relay"))
                    for doc in load(images) if doc["metadata"]["name"] == "wakegrant"]
        self.assertEqual(
            [doc for doc in load(images) if doc["metadata"]["name"] == "hub-relay"], expected)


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
        lan, _, internal = self.policy("hub-relay")["ingress"]
        self.assertEqual(lan["from"], [{"ipBlock": {"cidr": "${LAN_CIDR}"}}])
        self.assertEqual({port["port"] for port in lan["ports"]}, {7443, 7444})
        self.assertEqual({port["port"] for port in internal["ports"]}, {8080})
        self.assertNotIn("${LAN_CIDR}", json.dumps(internal))

    def test_only_the_two_assistants_reach_the_client_port_from_the_cluster(self):
        _, assistants, internal = self.policy("hub-relay")["ingress"]
        self.assertEqual(assistants["ports"], [{"protocol": "TCP", "port": 7444}])
        self.assertEqual(assistants["from"], [
            {"namespaceSelector": {"matchLabels": {"proflyder.dev/agent-host-instance": name}},
             "podSelector": {"matchLabels": {
                 "app.kubernetes.io/name": "agent-host",
                 "app.kubernetes.io/instance": f"agent-host-{name}"}}}
            for name in ("personal", "work")
        ])
        self.assertEqual({port["port"] for port in internal["ports"]}, {8080})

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


if __name__ == "__main__":
    unittest.main()
