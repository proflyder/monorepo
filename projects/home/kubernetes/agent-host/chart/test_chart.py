import hashlib
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

import yaml

CHART = Path(__file__).resolve().parent
ROOT = CHART.parent
WORK = ROOT / "work"
PERSONAL = ROOT / "personal"
BASE = ROOT / "flux" / "base"
RELAY_SERVICES = ROOT.parent / "agent-hub" / "manifests" / "services.yaml"
IMAGE = "ghcr.io/proflyder/agent-host@sha256:" + "a" * 64


def work_values():
    values = yaml.safe_load((WORK / "values.yaml").read_text())
    values["instanceConfigMap"] = "agent-host-work-instance"
    return values


def personal_values():
    values = yaml.safe_load((PERSONAL / "values.yaml").read_text())
    values["instanceConfigMap"] = "agent-host-personal-instance"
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


def chart_digest():
    digest = hashlib.sha256()
    for path in [CHART / "values.yaml", *sorted((CHART / "templates").iterdir())]:
        digest.update(path.name.encode() + b"\0" + path.read_bytes() + b"\0")
    return digest.hexdigest()


def load_all(path):
    return [doc for doc in yaml.safe_load_all(path.read_text()) if doc]


HUB_EGRESS = {
    "to": [{"namespaceSelector": {"matchLabels": {"kubernetes.io/metadata.name": "agent-hub"}},
            "podSelector": {"matchLabels": {"app.kubernetes.io/name": "hub-relay"}}}],
    "ports": [{"protocol": "TCP", "port": 7444}],
}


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

    def test_no_cli_credentials_come_from_secrets(self):
        deployment = one(documents(work_values()), "Deployment")
        pod = deployment["spec"]["template"]["spec"]
        container = pod["containers"][0]
        env = {item["name"]: item for item in container["env"]}
        self.assertEqual(set(env), {"TZ", "HOME", "TELEGRAM_BOT_TOKEN", "TELEGRAM_OWNER_ID",
                                    "AGENT_HOST_API_KEY", "AGENT_HOST_WORKSPACE_URL",
                                    "AGENT_HOST_WORKSPACE_TOKEN", "AGENT_HOST_WORKSPACE_BRANCH",
                                    "BB_SSH_ADDR"})
        self.assertEqual(env["BB_SSH_ADDR"]["value"], "${BB_CT_IP}:22")
        self.assertEqual(env["AGENT_HOST_WORKSPACE_TOKEN"]["valueFrom"]["secretKeyRef"]["name"],
                         "agent-host-workspace")
        self.assertEqual(env["AGENT_HOST_WORKSPACE_BRANCH"]["valueFrom"]["secretKeyRef"],
                         {"name": "agent-host-workspace", "key": "AGENT_HOST_WORKSPACE_BRANCH"})
        volumes = {volume["name"]: volume for volume in pod["volumes"]}
        self.assertEqual(set(volumes), {"data", "tmp", "config", "mcp-env", "bb-ssh"})
        self.assertEqual(volumes["mcp-env"]["secret"], {"secretName": "agent-host-mcp-env", "defaultMode": 0o440})
        mounts = {mount["name"]: mount for mount in container["volumeMounts"]}
        self.assertEqual(mounts["mcp-env"]["mountPath"], "/run/secrets/agent-host/mcp-env")
        self.assertTrue(mounts["mcp-env"]["readOnly"])
        self.assertTrue(mounts["bb-ssh"]["readOnly"])

    def test_network_is_default_deny_with_dns_and_public_https_only(self):
        docs = documents(work_values())
        deny = one(docs, "NetworkPolicy", "agent-host-work-default-deny")
        self.assertEqual(deny["spec"]["podSelector"], {})
        self.assertEqual(deny["spec"]["policyTypes"], ["Ingress", "Egress"])
        dns = one(docs, "NetworkPolicy", "agent-host-work-dns")
        self.assertEqual({port["port"] for port in dns["spec"]["egress"][0]["ports"]}, {53})
        main = one(docs, "NetworkPolicy", "agent-host-work")
        egress = main["spec"]["egress"]
        self.assertEqual(len(egress), 4)
        self.assertEqual(egress[0], {"to": [{"ipBlock": {"cidr": "${BB_CT_IP}/32"}}],
                                     "ports": [{"protocol": "TCP", "port": 22}]})
        self.assertEqual(egress[1], {"to": [{"ipBlock": {"cidr": "${NODE_LAN_IP}/32"}}],
                                     "ports": [{"protocol": "TCP", "port": 10300},
                                               {"protocol": "TCP", "port": 10305}]})
        self.assertEqual(egress[2], HUB_EGRESS)
        block = egress[3]["to"][0]["ipBlock"]
        self.assertEqual(block["cidr"], "0.0.0.0/0")
        self.assertIn("10.0.0.0/8", block["except"])
        self.assertIn("192.168.0.0/16", block["except"])
        self.assertEqual(egress[3]["ports"], [{"protocol": "TCP", "port": 443}])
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
        self.assertIn("k8s/agent-host-${AGENT_HOST_INSTANCE}/bb-ssh", keys)
        self.assertTrue(keys)
        self.assertFalse(any(key.endswith("/cli") for key in keys))
        self.assertTrue(all(key.startswith("k8s/agent-host-${AGENT_HOST_INSTANCE}/") for key in keys))
        for doc in load_all(BASE / "external-secrets.yaml"):
            self.assertEqual(doc["spec"]["secretStoreRef"], {"name": "openbao", "kind": "SecretStore"})

    def test_release_takes_image_and_instance_from_substitution(self):
        release = load_all(BASE / "helmrelease.yaml")[0]
        self.assertEqual(release["spec"]["values"]["image"], "${AGENT_HOST_IMAGE}")
        self.assertEqual(release["spec"]["chart"]["spec"]["chart"], "./projects/home/kubernetes/agent-host/chart")
        self.assertEqual(release["spec"]["upgrade"]["remediation"]["strategy"], "rollback")

    def test_release_upgrades_only_when_the_chart_or_values_change(self):
        release = load_all(BASE / "helmrelease.yaml")[0]
        self.assertEqual(release["spec"]["chart"]["spec"]["reconcileStrategy"], "ChartVersion")
        chart = yaml.safe_load((CHART / "Chart.yaml").read_text())
        self.assertEqual(chart["annotations"]["proflyder.dev/content-sha256"], chart_digest(),
                         "the chart changed: raise version in Chart.yaml and update the hash")
        for overlay in (WORK, PERSONAL):
            generators = yaml.safe_load((overlay / "kustomization.yaml").read_text())["configMapGenerator"]
            values = [item for item in generators if item["name"].endswith("-values")]
            self.assertEqual([item["options"]["labels"] for item in values],
                             [{"reconcile.fluxcd.io/watch": "Enabled"}])

    def test_work_overlay_reads_workspace_and_mcp_secrets_from_instance_paths(self):
        kustomization = yaml.safe_load((WORK / "kustomization.yaml").read_text())
        self.assertIn("external-secrets.yaml", kustomization["resources"])
        docs = {doc["metadata"]["name"]: doc for doc in load_all(WORK / "external-secrets.yaml")}
        self.assertEqual(set(docs), {"agent-host-workspace", "agent-host-mcp-env"})
        workspace = {item["secretKey"]: item["remoteRef"] for item in docs["agent-host-workspace"]["spec"]["data"]}
        self.assertEqual(workspace["AGENT_HOST_WORKSPACE_URL"], {"key": "k8s/agent-host-work/workspace", "property": "url"})
        self.assertEqual(workspace["AGENT_HOST_WORKSPACE_TOKEN"], {"key": "k8s/agent-host-work/workspace", "property": "token"})
        self.assertEqual(workspace["AGENT_HOST_WORKSPACE_BRANCH"], {"key": "k8s/agent-host-work/workspace", "property": "branch"})
        self.assertEqual(docs["agent-host-mcp-env"]["spec"]["dataFrom"], [{"extract": {"key": "k8s/agent-host-work/mcp-env"}}])
        config = yaml.safe_load((WORK / "instance" / "agent.yaml").read_text())
        self.assertEqual(config["workspace"]["url_env"], "AGENT_HOST_WORKSPACE_URL")
        self.assertEqual(config["workspace"]["token_env"], "AGENT_HOST_WORKSPACE_TOKEN")
        self.assertEqual(config["workspace"]["branch_env"], "AGENT_HOST_WORKSPACE_BRANCH")
        self.assertNotIn("branch", config["workspace"])
        self.assertNotIn("AGENT_HOST_WORKSPACE_TOKEN", config["runner"]["process"].get("env_passthrough", []))
        self.assertEqual(config["mcp_env_dir"], "/run/secrets/agent-host/mcp-env")
        self.assertEqual(config["bb"]["key_file"], "/run/secrets/agent-host/bb-ssh/id_ed25519")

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
        self.assertNotIn("env_files", process)
        login = config["runner"]["login"]
        self.assertEqual(login["credentials_file"], process["env"]["CLAUDE_CONFIG_DIR"] + "/.credentials.json")
        self.assertEqual(process["env"]["HTTPS_PROXY"], "http://" + config["egress"]["listen"])
        self.assertIn("api.telegram.org", config["egress"]["allow_hosts"])


@unittest.skipUnless(shutil.which("helm"), "Helm is required for chart contracts")
class PersonalInstance(unittest.TestCase):
    def docs(self):
        return documents(personal_values(), "personal")

    def test_config_files_are_projected_into_directories(self):
        pod = one(self.docs(), "Deployment")["spec"]["template"]["spec"]
        config = next(volume for volume in pod["volumes"] if volume["name"] == "config")
        paths = {item["key"]: item["path"] for item in config["configMap"]["items"]}
        self.assertEqual(paths["skill-report.md"], "skills/report/SKILL.md")
        self.assertEqual(paths["prompt-voice.md"], "prompts/voice.md")
        self.assertEqual(paths["agent.yaml"], "agent.yaml")
        config = yaml.safe_load((PERSONAL / "instance" / "agent.yaml").read_text())
        self.assertEqual(paths["bb-targets.yaml"], config["bb_spawn"]["targets_file"])

    def test_mcp_tokens_api_key_and_telegram_come_from_secrets(self):
        pod = one(self.docs(), "Deployment")["spec"]["template"]["spec"]
        env = {item["name"]: item for item in pod["containers"][0]["env"]}
        self.assertEqual(set(env), {"TZ", "HOME", "AGENT_HOST_API_KEY", "HOME_MCP_TOKEN",
                                    "MUSIC_MCP_TOKEN", "INFRA_MCP_TOKEN", "BB_SSH_ADDR",
                                    "TELEGRAM_BOT_TOKEN", "TELEGRAM_OWNER_ID"})
        for name in ("TELEGRAM_BOT_TOKEN", "TELEGRAM_OWNER_ID"):
            self.assertEqual(env[name]["valueFrom"]["secretKeyRef"]["name"], "agent-host-telegram")

    def test_network_admits_callers_and_reaches_only_home_services(self):
        main = one(self.docs(), "NetworkPolicy", "agent-host-personal")
        sources = main["spec"]["ingress"][0]["from"]
        self.assertIn({"ipBlock": {"cidr": "${NODE_LAN_IP}/32"}}, sources)
        gateway = [peer for peer in sources if "namespaceSelector" in peer]
        self.assertEqual(gateway[0]["podSelector"]["matchLabels"]["app.kubernetes.io/name"], "mcp-gateway")
        egress = main["spec"]["egress"]
        ports = {(rule["to"][0].get("ipBlock", {}).get("cidr"), port["port"])
                 for rule in egress for port in rule["ports"]}
        self.assertIn(("${HAOS_IP}/32", 8123), ports)
        self.assertIn(("${HAOS_IP}/32", 8095), ports)
        self.assertIn((None, 8080), ports)
        self.assertIn(("0.0.0.0/0", 443), ports)
        self.assertIn(("${BB_CT_IP}/32", 22), ports)
        self.assertIn(HUB_EGRESS, egress)

    def test_assistants_reach_the_relay_by_its_service_and_not_by_the_node_port(self):
        service = next(doc for doc in load_all(RELAY_SERVICES) if doc["metadata"]["name"] == "hub-relay")
        clients = next(port for port in service["spec"]["ports"] if port["targetPort"] == "clients")
        address = f"hub-relay.{service['metadata']['namespace']}.svc.cluster.local:{clients['port']}"
        for overlay in (PERSONAL, WORK):
            config = yaml.safe_load((overlay / "instance" / "agent.yaml").read_text())
            self.assertEqual(config["agents"]["relay"], address)
            self.assertNotIn("HUB_CLIENT_NODE_PORT", (overlay / "values.yaml").read_text())

    def test_an_image_of_either_version_finds_its_agent_tools(self):
        for overlay, toolset in ((PERSONAL, "agent-threads"), (WORK, "bb-threads")):
            config = yaml.safe_load((overlay / "instance" / "agent.yaml").read_text())
            self.assertEqual(config["toolsets"][toolset], ["mcp__agents__*", "mcp__bb__*"])
        cards = yaml.safe_load((PERSONAL / "instance" / "agent.yaml").read_text())["toolsets"]["agent-cards"]
        for prefix in ("agent", "bb"):
            self.assertLessEqual({f"mcp__infra__{prefix}_{name}" for name in
                                  ("status", "prepare_spawn", "confirm", "cancel")}, set(cards))

    def test_personal_starts_agents_on_the_hub_and_work_in_bb(self):
        for overlay, backend in ((PERSONAL, "hub"), (WORK, "bb")):
            config = yaml.safe_load((overlay / "instance" / "agent.yaml").read_text())
            self.assertEqual(config["agents"]["backend"], backend)
            self.assertEqual(config["agents"]["hub_state_dir"], "/data/hub")

    def test_overlay_ships_every_projected_file(self):
        kustomization = yaml.safe_load((PERSONAL / "kustomization.yaml").read_text())
        generator = next(item for item in kustomization["configMapGenerator"]
                         if item["name"] == "agent-host-personal-instance")
        keys = {entry.split("=", 1)[0].split("/")[-1] for entry in generator["files"]}
        projected = {item["key"] for item in personal_values()["configItems"]}
        self.assertEqual(keys, projected)
        for entry in generator["files"]:
            self.assertTrue((PERSONAL / entry.split("=", 1)[-1]).is_file(), entry)

    def test_instance_config_runs_the_rpc_cli_with_the_personal_bot(self):
        config = yaml.safe_load((PERSONAL / "instance" / "agent.yaml").read_text())
        self.assertEqual(config["instance"], "personal")
        self.assertEqual(config["runner"]["kind"], "cli-rpc")
        self.assertEqual(config["telegram"], {
            "token_env": "TELEGRAM_BOT_TOKEN",
            "owner_id_env": "TELEGRAM_OWNER_ID",
            "channel": "telegram",
        })
        self.assertIn("api.telegram.org", config["egress"]["allow_hosts"])
        self.assertTrue(config["channels"]["telegram"]["quote_context"])
        self.assertIn("alert", config["channels"]["telegram"]["skills"])
        self.assertEqual(config["runner"]["login"]["args"], [["login", "--device-auth"]])
        process = config["runner"]["process"]
        self.assertEqual(config["runner"]["login"]["credentials_file"],
                         process["env"]["CODEX_HOME"] + "/auth.json")
        self.assertEqual(set(process["env_passthrough"]) - {"TZ"},
                         {"HOME_MCP_TOKEN", "MUSIC_MCP_TOKEN", "INFRA_MCP_TOKEN"})
        self.assertEqual(config["api"]["sessions_channel"], "app")
        self.assertEqual(config["api"]["completions_channel"], "voice")


class InstanceSkills(unittest.TestCase):
    def test_every_enabled_skill_and_skill_directory_is_shipped(self):
        for overlay in (WORK, PERSONAL):
            with self.subTest(overlay=overlay.name):
                config = yaml.safe_load((overlay / "instance" / "agent.yaml").read_text())
                skills = config.get("skills") or {}
                needed = set(skills.get("enabled") or [])
                for channel in config["channels"].values():
                    needed.update(channel.get("skills") or [])
                needed.update(path.name for path in (overlay / "instance" / "skills").glob("*/"))
                expected = {f"{skills.get('dir')}/{name}/SKILL.md" for name in needed}
                self.assertEqual(expected - shipped_paths(overlay), set())


def shipped_paths(overlay):
    kustomization = yaml.safe_load((overlay / "kustomization.yaml").read_text())
    generator = next(item for item in kustomization["configMapGenerator"]
                     if item["name"] == f"agent-host-{overlay.name}-instance")
    sources = {}
    for entry in generator["files"]:
        key, _, source = entry.rpartition("=")
        sources[key or Path(source).name] = source
    items = yaml.safe_load((overlay / "values.yaml").read_text()).get("configItems") or []
    return {item["path"] for item in items
            if sources.get(item["key"]) == f"instance/{item['path']}"
            and (overlay / sources[item["key"]]).is_file()}


if __name__ == "__main__":
    unittest.main()
