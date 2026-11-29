import json
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest
import yaml

HERE = Path(__file__).resolve().parent
OBS = HERE.parent / "observability/chart"


@unittest.skipUnless(shutil.which("helm"), "Helm is required for chart contracts")
class ChartContracts(unittest.TestCase):
    def test_public_version_manifest_is_tracked_and_not_ignored(self):
        root = HERE.parents[2]
        manifest = root / "projects/home/kubernetes/versions.sh"
        self.assertTrue(manifest.is_file())
        result = subprocess.run(["git", "check-ignore", str(manifest)], cwd=root, capture_output=True)
        self.assertEqual(result.returncode, 1, "Public versions must not match private env ignore rules")
        tracked = subprocess.check_output(["git", "ls-files", "--error-unmatch", "projects/home/kubernetes/versions.sh"], cwd=root)
        self.assertTrue(tracked)

    def test_runtime_is_single_writer_and_retains_data(self):
        values = {"nodeName": "example-node", "storage": {
            "data": {"size": "1Gi", "path": "/srv/example/data"}},
            "workloads": {"example": {"replicas": 1, "containers": [{
                "name": "example", "image": "example.invalid/runtime:1"}],
                "volumes": []}}}
        with tempfile.NamedTemporaryFile(mode="w", suffix=".yaml") as f:
            yaml.safe_dump(values, f)
            f.flush()
            rendered = subprocess.check_output(["helm", "template", "test", str(HERE / "chart"), "-f", f.name])
        docs = list(yaml.safe_load_all(rendered))
        deployment = next(x for x in docs if x["kind"] == "Deployment")
        self.assertEqual(deployment["spec"]["replicas"], 1)
        self.assertEqual(deployment["spec"]["strategy"]["type"], "Recreate")
        pod = deployment["spec"]["template"]["spec"]
        self.assertTrue(pod["hostNetwork"])
        self.assertEqual(pod["dnsPolicy"], "ClusterFirstWithHostNet")
        self.assertFalse(pod["automountServiceAccountToken"])
        volume = next(x for x in docs if x["kind"] == "PersistentVolume")
        self.assertEqual(volume["spec"]["persistentVolumeReclaimPolicy"], "Retain")
        self.assertEqual(volume["spec"]["local"]["path"], "/srv/example/data")

    def test_runtime_health_exporter_is_a_pinned_distroless_image(self):
        values = {"nodeName": "example-node", "storage": {}, "workloads": {
            "runtime-health-exporter": {"replicas": 1, "containers": [{
                "name": "health-exporter",
                "image": "ghcr.io/proflyder/health-exporter@sha256:" + "0" * 64,
                "command": ["/usr/local/bin/health-exporter"],
            }], "volumes": []}}}
        with tempfile.NamedTemporaryFile(mode="w", suffix=".yaml") as f:
            yaml.safe_dump(values, f)
            f.flush()
            rendered = subprocess.check_output(["helm", "template", "test", str(HERE / "chart"), "-f", f.name])
        docs = [x for x in yaml.safe_load_all(rendered) if x]
        self.assertEqual({x["kind"] for x in docs}, {"Deployment", "Service"})
        service = next(x for x in docs if x["kind"] == "Service")
        self.assertEqual(service["spec"]["ports"][0]["port"], 9116)
        deployment = next(x for x in docs if x["kind"] == "Deployment")
        container = deployment["spec"]["template"]["spec"]["containers"][0]
        self.assertEqual(container["name"], "health-exporter")
        self.assertEqual(container["command"], ["/usr/local/bin/health-exporter"])
        self.assertNotIn("checksum/source",
                         deployment["spec"]["template"]["metadata"].get("annotations", {}))
        self.assertFalse((HERE / "chart/files/health_exporter.py").exists())

    def test_hermes_gateway_runs_in_the_home_timezone(self):
        text = (HERE / "flux/helmrelease.yaml").read_text(encoding="utf-8")
        self.assertIn("name: TZ", text)
        self.assertIn("value: Asia/Almaty", text)
        dockerfile = (HERE / "images/hermes/Dockerfile").read_text(encoding="utf-8")
        self.assertIn("tzdata", dockerfile)

    def test_hermes_config_drift_service_is_opt_in(self):
        base = {"nodeName": "example-node", "storage": {}, "workloads": {}}
        with tempfile.NamedTemporaryFile(mode="w", suffix=".yaml") as f:
            yaml.safe_dump(base, f)
            f.flush()
            default = [x for x in yaml.safe_load_all(subprocess.check_output(
                ["helm", "template", "test", str(HERE / "chart"), "-f", f.name])) if x]
        self.assertNotIn("hermes-config-drift",
                         {x["metadata"]["name"] for x in default if x["kind"] == "Service"})

        enabled = dict(base, hermesConfigDrift={"enabled": True})
        with tempfile.NamedTemporaryFile(mode="w", suffix=".yaml") as f:
            yaml.safe_dump(enabled, f)
            f.flush()
            rendered = [x for x in yaml.safe_load_all(subprocess.check_output(
                ["helm", "template", "test", str(HERE / "chart"), "-f", f.name])) if x]
        services = [x for x in rendered if x["kind"] == "Service"
                    and x["metadata"]["name"] == "hermes-config-drift"]
        self.assertEqual(len(services), 1)
        service = services[0]
        self.assertEqual(service["metadata"]["name"], "hermes-config-drift")
        self.assertEqual(service["metadata"]["labels"],
                         {"app.kubernetes.io/name": "hermes-config-drift"})
        self.assertEqual(service["spec"]["selector"],
                         {"app.kubernetes.io/name": "hermes"})
        self.assertEqual(service["spec"]["ports"],
                         [{"name": "metrics", "port": 9118, "targetPort": 9118}])

    def test_every_dashboard_is_packaged_once_with_stable_uid(self):
        rendered = subprocess.check_output(["helm", "template", "dashboards", str(OBS), "-n", "monitoring"])
        maps = [x for x in yaml.safe_load_all(rendered) if x and x["kind"] == "ConfigMap"]
        files = list((OBS / "dashboards").glob("*.json"))
        self.assertEqual(len(maps), len(files))
        uids = set()
        for config in maps:
            self.assertEqual(config["metadata"]["labels"]["grafana_dashboard"], "1")
            self.assertIn("grafana_folder", config["metadata"]["annotations"])
            for data in config["data"].values():
                dashboard = json.loads(data)
                self.assertNotIn(dashboard["uid"], uids)
                uids.add(dashboard["uid"])
                self.assertTrue(dashboard["panels"])


def _hcl_unescape(value):
    return re.sub(
        r"\\(.)",
        lambda m: {"n": "\n", "t": "\t", "r": "\r"}.get(m.group(1), m.group(1)),
        value,
    )


class AssistantRoutes(unittest.TestCase):
    ROUTES = HERE / "flux/assistant-routes.yaml"
    RELEASE = HERE / "flux/helmrelease.yaml"

    def test_every_profile_points_to_a_known_instance(self):
        routes = yaml.safe_load(self.ROUTES.read_text())
        self.assertEqual(set(routes["profiles"]), {"work", "personal"})
        for profile, route in routes["profiles"].items():
            with self.subTest(profile=profile):
                self.assertIn(route["instance"], routes["instances"])
                self.assertIn(route["on_gateway_down"], {"forward", "refuse"})
        self.assertEqual(routes["profiles"]["work"]["instance"], "work")

    def test_cluster_instances_are_reached_with_their_own_keys(self):
        routes = yaml.safe_load(self.ROUTES.read_text())
        for name, instance in routes["instances"].items():
            if instance["upstream"].startswith("http://127.0.0.1"):
                continue
            with self.subTest(instance=name):
                self.assertEqual(instance["key_file"], f"/run/assistant-keys/{name}")
                self.assertIn(f"agent-host-{name}.agent-host-{name}.svc", instance["upstream"])

    def test_voice_proxy_mounts_routes_and_optional_keys(self):
        text = self.RELEASE.read_text()
        self.assertIn("ASSISTANT_ROUTES_FILE", text)
        self.assertIn("value: /etc/assistant-routes/routes.yaml", text)
        keys = text[text.index("- name: assistant-keys\n                        secret:"):]
        self.assertIn("optional: true", keys.split("- name:", 2)[1])


class AlloyPrivacy(unittest.TestCase):

    @classmethod
    def setUpClass(cls):
        root = HERE.parents[2]
        values = yaml.safe_load(
            (root / "projects/home/kubernetes/observability/values/alloy.yaml").read_text()
        )
        cls.content = values["alloy"]["configMap"]["content"]
        cls.rules = []
        for block in re.findall(r"stage\.replace\s*\{\n(.*?)\n\s*\}", cls.content, re.S):
            expression = re.search(r'expression\s*=\s*"((?:[^"\\]|\\.)*)"', block)
            replacement = re.search(r'replace\s*=\s*"((?:[^"\\]|\\.)*)"', block)
            cls.rules.append(
                (_hcl_unescape(expression.group(1)), _hcl_unescape(replacement.group(1)))
            )

    def redact(self, line):
        for expression, replacement in self.rules:
            pattern = re.compile(expression)
            self.assertGreater(pattern.groups, 0, expression)

            def sub(match, replacement=replacement):
                text, start = match.group(0), match.start(0)
                out, pos = [], 0
                for g in range(1, pattern.groups + 1):
                    if match.start(g) < 0:
                        continue
                    a, b = match.start(g) - start, match.end(g) - start
                    out.append(text[pos:a] + replacement)
                    pos = b
                return "".join(out) + text[pos:]

            line = pattern.sub(sub, line)
        return line

    def test_replacement_stages_are_configured(self):
        self.assertGreaterEqual(len(self.rules), 2)

    def test_currency_bot_namespace_is_collected(self):
        keep = re.search(
            r'source_labels = \["__meta_kubernetes_namespace"\]\s*'
            r'regex = "([^"]+)"',
            self.content,
        )
        self.assertIn("currency-bot", keep.group(1).split("|"))

    def test_openbao_audit_namespace_is_collected(self):
        keep = re.search(
            r'source_labels = \["__meta_kubernetes_namespace"\]\s*'
            r'regex = "([^"]+)"',
            self.content,
        )
        self.assertIn("openbao", keep.group(1).split("|"))

    def test_telegram_bot_token_is_redacted(self):
        secret = "TESTTESTTESTTESTTESTTESTTESTTESTTES"
        self.assertEqual(len(secret), 35)
        token = f"000000000:{secret}"
        output = self.redact(
            "level=ERROR msg=send_failed "
            f"url=https://api.telegram.org/bot{token}/sendMessage"
        )
        self.assertNotIn(token, output)
        self.assertNotIn(secret, output)
        self.assertIn("[REDACTED]", output)

    def test_bearer_token_is_redacted(self):
        output = self.redact(
            'level=WARN msg="request" header="Authorization: Bearer test-bearer-value"'
        )
        self.assertNotIn("test-bearer-value", output)

    def test_key_value_secret_is_redacted(self):
        output = self.redact(
            'level=INFO msg=config token="test-api-token" password=test-password'
        )
        self.assertNotIn("test-api-token", output)
        self.assertNotIn("test-password", output)

    def test_ordinary_logs_are_unchanged(self):
        line = (
            'level=INFO msg="rate updated" event=currency_rate_updated '
            "currency_from=USD currency_to=KZT"
        )
        self.assertEqual(self.redact(line), line)


if __name__ == "__main__":
    unittest.main()
