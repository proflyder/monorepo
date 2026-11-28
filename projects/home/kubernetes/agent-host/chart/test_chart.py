import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

import yaml

CHART = Path(__file__).resolve().parent
ROOT = CHART.parent
WORK = ROOT / "work"
BASE = ROOT / "flux" / "base"
IMAGE = "ghcr.io/proflyder/agent-host@sha256:" + "a" * 64


def work_values():
    values = yaml.safe_load((WORK / "values.yaml").read_text())
    values["instanceConfigMap"] = "agent-host-work-instance"
    return values


def render(values, instance="work"):
    with tempfile.NamedTemporaryFile(mode="w", suffix=".yaml") as handle:
        yaml.safe_dump(values, handle)
        handle.flush()
        return subprocess.run(
            ["helm", "template", "agent-host", str(CHART), "-f", handle.name,
             "--set", f"instance={instance}", "--set", f"image={IMAGE}"],
            capture_output=True, text=True)


def documents(values, instance="work"):
    result = render(values, instance)
    if result.returncode:
        raise AssertionError(result.stderr)
    return [doc for doc in yaml.safe_load_all(result.stdout) if doc]


def one(docs, kind, name=None):
    found = [doc for doc in docs if doc["kind"] == kind
             and (name is None or doc["metadata"]["name"] == name)]
    if len(found) != 1:
        raise AssertionError(f"{kind}/{name}: {len(found)}")
    return found[0]


def load_all(path):
    return [doc for doc in yaml.safe_load_all(path.read_text()) if doc]


@unittest.skipUnless(shutil.which("helm"), "Helm is required for chart contracts")
class AgentHostChart(unittest.TestCase):
    def test_names_derive_from_the_instance(self):
        docs = documents(work_values())
        self.assertEqual(one(docs, "Deployment")["metadata"]["name"], "agent-host-work")
        self.assertEqual(one(docs, "Service")["metadata"]["name"], "agent-host-work")
        self.assertEqual(one(docs, "PersistentVolumeClaim")["metadata"]["name"], "agent-host-work-data")

    def test_instance_must_be_a_dns_label(self):
        result = render(work_values(), instance="Work_1")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("instance must be a DNS label", result.stderr)

    def test_pod_is_locked_down(self):
        deployment = one(documents(work_values()), "Deployment")
        pod = deployment["spec"]["template"]["spec"]
        self.assertFalse(pod.get("hostNetwork", False))
        self.assertFalse(pod["automountServiceAccountToken"])
        self.assertTrue(pod["securityContext"]["runAsNonRoot"])
        container = pod["containers"][0]
        self.assertEqual(container["image"], IMAGE)
        self.assertEqual(container["args"], ["serve", "--config", "/etc/agent-host/agent.yaml"])
        context = container["securityContext"]
        self.assertTrue(context["readOnlyRootFilesystem"])
        self.assertFalse(context["allowPrivilegeEscalation"])
        self.assertEqual(context["capabilities"]["drop"], ["ALL"])
        mounts = {mount["mountPath"]: mount for mount in container["volumeMounts"]}
        self.assertIn("/data", mounts)
        self.assertTrue(mounts["/etc/agent-host"]["readOnly"])
        self.assertTrue(mounts["/run/secrets/agent-cli"]["readOnly"])

    def test_cli_login_is_a_file_not_a_pod_variable(self):
        deployment = one(documents(work_values()), "Deployment")
        pod = deployment["spec"]["template"]["spec"]
        env = {item["name"] for item in pod["containers"][0]["env"]}
        self.assertEqual(env, {"TZ", "HOME", "TELEGRAM_BOT_TOKEN", "TELEGRAM_OWNER_ID", "AGENT_HOST_API_KEY"})
        volume = next(item for item in pod["volumes"] if item["name"] == "cli-login")
        self.assertEqual(volume["secret"]["secretName"], "agent-host-cli")
        self.assertEqual(volume["secret"]["defaultMode"], 0o400)

    def test_network_is_default_deny_with_dns_and_public_https_only(self):
        docs = documents(work_values())
        deny = one(docs, "NetworkPolicy", "agent-host-work-default-deny")
        self.assertEqual(deny["spec"]["podSelector"], {})
        self.assertEqual(deny["spec"]["policyTypes"], ["Ingress", "Egress"])
        dns = one(docs, "NetworkPolicy", "agent-host-work-dns")
        self.assertEqual({port["port"] for port in dns["spec"]["egress"][0]["ports"]}, {53})
        main = one(docs, "NetworkPolicy", "agent-host-work")
        egress = main["spec"]["egress"]
        self.assertEqual(len(egress), 1)
        block = egress[0]["to"][0]["ipBlock"]
        self.assertEqual(block["cidr"], "0.0.0.0/0")
        self.assertIn("10.0.0.0/8", block["except"])
        self.assertIn("192.168.0.0/16", block["except"])
        self.assertEqual(egress[0]["ports"], [{"protocol": "TCP", "port": 443}])
        ingress = main["spec"]["ingress"][0]["from"][0]["podSelector"]["matchLabels"]
        self.assertEqual(ingress["app.kubernetes.io/name"], "agent-host-smoke")

    def test_smoke_hook_calls_the_api_with_the_key(self):
        job = one(documents(work_values()), "Job")
        self.assertEqual(job["metadata"]["annotations"]["helm.sh/hook"], "post-install,post-upgrade")
        container = job["spec"]["template"]["spec"]["containers"][0]
        self.assertEqual(container["image"], IMAGE)
        self.assertEqual(container["args"][:5], ["smoke", "--url", "http://agent-host-work:8642", "--key-env", "SMOKE_API_KEY"])
        key = container["env"][0]["valueFrom"]["secretKeyRef"]
        self.assertEqual(key, {"name": "agent-host-api", "key": "AGENT_HOST_API_KEY"})

    def test_pvc_survives_uninstall(self):
        pvc = one(documents(work_values()), "PersistentVolumeClaim")
        self.assertEqual(pvc["metadata"]["annotations"]["helm.sh/resource-policy"], "keep")
        self.assertEqual(pvc["spec"]["storageClassName"], "local-retain")


class AgentHostFlux(unittest.TestCase):
    def test_base_isolates_the_namespace_and_secrets(self):
        namespace = load_all(BASE / "namespace.yaml")[0]
        self.assertEqual(namespace["metadata"]["name"], "agent-host-${AGENT_HOST_INSTANCE}")
        self.assertEqual(namespace["metadata"]["labels"]["pod-security.kubernetes.io/enforce"], "restricted")
        store = next(doc for doc in load_all(BASE / "secret-store.yaml") if doc["kind"] == "SecretStore")
        auth = store["spec"]["provider"]["vault"]["auth"]["kubernetes"]
        self.assertEqual(auth["role"], "agent-host-${AGENT_HOST_INSTANCE}-eso")
        keys = [item["remoteRef"]["key"] for doc in load_all(BASE / "external-secrets.yaml")
                for item in doc["spec"]["data"]]
        self.assertTrue(keys)
        self.assertTrue(all(key.startswith("k8s/agent-host-${AGENT_HOST_INSTANCE}/") for key in keys))
        for doc in load_all(BASE / "external-secrets.yaml"):
            self.assertEqual(doc["spec"]["secretStoreRef"], {"name": "openbao", "kind": "SecretStore"})

    def test_release_takes_image_and_instance_from_substitution(self):
        release = load_all(BASE / "helmrelease.yaml")[0]
        self.assertEqual(release["spec"]["values"]["image"], "${AGENT_HOST_IMAGE}")
        self.assertEqual(release["spec"]["chart"]["spec"]["chart"], "./projects/home/kubernetes/agent-host/chart")
        self.assertEqual(release["spec"]["upgrade"]["remediation"]["strategy"], "rollback")

    def test_work_overlay_ships_values_and_the_instance_config(self):
        kustomization = yaml.safe_load((WORK / "kustomization.yaml").read_text())
        generators = {item["name"]: item for item in kustomization["configMapGenerator"]}
        self.assertEqual(generators["agent-host-work-instance"]["namespace"], "agent-host-work")
        self.assertEqual(set(generators["agent-host-work-instance"]["files"]),
                         {"instance/agent.yaml", "instance/persona.md"})
        config = yaml.safe_load((WORK / "instance" / "agent.yaml").read_text())
        self.assertEqual(config["instance"], "work")
        self.assertEqual(config["state_dir"], "/data")
        self.assertNotIn("mcp_servers", config)
        self.assertEqual(config["telegram"]["owner_id_env"], "TELEGRAM_OWNER_ID")
        self.assertEqual(config["api"]["key_env"], "AGENT_HOST_API_KEY")
        process = config["runner"]["process"]
        self.assertEqual(list(process["env_files"].values()), ["/run/secrets/agent-cli/token"])
        self.assertEqual(process["env"]["HTTPS_PROXY"], "http://" + config["egress"]["listen"])
        self.assertIn("api.telegram.org", config["egress"]["allow_hosts"])


if __name__ == "__main__":
    unittest.main()
