from __future__ import annotations

import json
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

import yaml

ROOT = Path(__file__).resolve().parents[4]
RULE_DIR = Path(__file__).with_name("rules")
RULE_FILE = RULE_DIR / "prometheusrule-backups.yaml"
ALERTMANAGER_RULE_FILE = RULE_DIR / "prometheusrule-alertmanager.yaml"
FLUX_RULE_FILE = RULE_DIR / "prometheusrule-flux.yaml"
STATION_RULE_FILE = RULE_DIR / "prometheusrule-station.yaml"
PODS_RULE_FILE = RULE_DIR / "prometheusrule-pods.yaml"
STATION_DASHBOARDS = ROOT / "projects/station/observability/chart/dashboards"
T3_BACKUP_KEEPER = ROOT / "projects/home/backup/t3/keep.py"
HA_RUNTIME_MONITORS = (
    ROOT / "projects/home-assistant/observability/chart/templates/monitors.yaml"
)
PULSAR_METRICS_CATALOG = (
    ROOT
    / "projects/station/pulsar/satellite/crates/pulsar-metrics/src/catalog.rs"
)
VALUES_FILE = Path(__file__).with_name("values") / "prometheus.yaml"
REQUIRED_ALERTS = {
    "VzdumpBackupStale",
    "OffsiteBackupFailed",
    "OffsiteBackupStale",
    "HaBackupStale",
    "PveNodeExporterDown",
    "T3BackupStale",
    "T3BackupFailed",
    "T3BackupShrunk",
    "T3BackupSecondUpload",
}
REQUIRED_ALERTMANAGER_ALERTS = {
    "AlertmanagerFailedToSendAlerts",
    "AlertmanagerClusterFailedToSendAlerts",
    "HeartbeatPingFailing",
}
REQUIRED_FLUX_ALERTS = {
    "FluxKustomizationNotReady",
    "HelmReleaseNotReady",
    "PinsStale",
}
REQUIRED_STATION_ALERTS = {
    "StationDown",
    "StationCpuHot",
    "StationMemoryHigh",
    "StationDiskFilling",
}
REMOVED_FLUX_METRIC = "gotk_reconcile_condition"


def normalize(expr: str) -> str:
    return " ".join(expr.split())


def rules_of(path: Path) -> list[dict]:
    document = yaml.safe_load(path.read_text(encoding="utf-8"))
    return [rule for group in document["spec"]["groups"] for rule in group["rules"]]


class BackupRuleTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.document = yaml.safe_load(RULE_FILE.read_text(encoding="utf-8"))
        cls.rules = [
            rule
            for group in cls.document["spec"]["groups"]
            for rule in group["rules"]
        ]

    def test_manifest_contract(self) -> None:
        self.assertEqual(self.document["apiVersion"], "monitoring.coreos.com/v1")
        self.assertEqual(self.document["kind"], "PrometheusRule")
        self.assertEqual(self.document["metadata"]["namespace"], "monitoring")

    def test_all_required_alerts_are_present(self) -> None:
        names = {rule["alert"] for rule in self.rules}
        self.assertEqual(names, REQUIRED_ALERTS)

    def test_alerts_are_warning_with_telegram_annotations(self) -> None:
        for rule in self.rules:
            with self.subTest(alert=rule["alert"]):
                self.assertEqual(rule["labels"]["severity"], "warning")
                self.assertTrue(rule["annotations"]["summary"].strip())
                self.assertTrue(rule["annotations"]["description"].strip())
                self.assertTrue(rule["expr"].strip())
                self.assertNotIn("\t", rule["expr"])

    def test_the_t3_rules_use_only_metrics_the_keeper_writes(self) -> None:
        keeper = T3_BACKUP_KEEPER.read_text(encoding="utf-8")
        self.assertIn('PREFIX = "home_t3_backup"', keeper)
        expressions = " ".join(rule["expr"] for rule in self.rules)
        used = set(re.findall(r"home_t3_backup_(\w+)", expressions))
        self.assertEqual(len(used), 5)
        for name in used:
            self.assertIn(f'"{name}"', keeper)

    def test_vzdump_absent_covers_every_expected_guest(self) -> None:
        absent = [
            rule["expr"]
            for rule in self.rules
            if rule["alert"] == "VzdumpBackupStale" and "absent(" in rule["expr"]
        ]
        self.assertEqual(len(absent), 1)
        for vmid in ("100", "101", "102"):
            self.assertIn(f'vmid="{vmid}"', absent[0])

    def test_vzdump_stale_watches_only_the_guests_of_the_nightly_job(self) -> None:
        by_kind = {
            "absent" if "absent(" in rule["expr"] else "stale": rule["expr"]
            for rule in self.rules
            if rule["alert"] == "VzdumpBackupStale"
        }
        watched = re.search(r'vmid=~"([\d|]+)"', by_kind["stale"])
        self.assertIsNotNone(watched)
        self.assertEqual(
            set(watched.group(1).split("|")),
            set(re.findall(r'vmid="(\d+)"', by_kind["absent"])),
        )

    def test_external_scrape_targets_are_substituted_from_secrets(self) -> None:
        values = yaml.safe_load(
            (Path(__file__).with_name("values") / "prometheus.yaml").read_text(encoding="utf-8")
        )
        configs = {
            config["job_name"]: config
            for config in values["prometheus"]["prometheusSpec"]["additionalScrapeConfigs"]
        }
        self.assertEqual(set(configs), {"pve-node", "pve-guests", "station"})
        self.assertEqual(
            configs["pve-guests"]["static_configs"][0]["targets"], ["${PVE_NODE_TARGET}"]
        )
        self.assertEqual(configs["pve-guests"]["metrics_path"], "/pve")
        self.assertEqual(
            configs["pve-guests"]["relabel_configs"][1]["replacement"],
            "pve-exporter.monitoring.svc:9221",
        )
        self.assertEqual(
            configs["pve-node"]["static_configs"][0]["targets"], ["${PVE_NODE_TARGET}"]
        )
        self.assertEqual(
            configs["station"]["static_configs"][0]["targets"], ["${STATION_IP}:9101"]
        )
        self.assertEqual(configs["station"]["metrics_path"], "/metrics")

    def test_grafana_root_url_uses_the_home_suffix(self) -> None:
        values = yaml.safe_load(
            (Path(__file__).with_name("values") / "prometheus.yaml").read_text(encoding="utf-8")
        )
        server = values["grafana"]["grafana.ini"]["server"]
        self.assertEqual(server["root_url"], "https://grafana.${HOME_DOMAIN}/")


class LogRedactionTests(unittest.TestCase):
    def redact(self, line: str) -> str:
        values = yaml.safe_load(
            Path(__file__).with_name("values").joinpath("alloy.yaml").read_text())
        content = values["alloy"]["configMap"]["content"]
        expressions = re.findall(r'expression = ("(?:[^"\\]|\\.)*")\s+replace', content)
        self.assertEqual(len(expressions), 2)
        for literal in expressions:
            line = re.sub(
                json.loads(literal, strict=False),
                lambda match: match.group(0).replace(match.group(1), "[REDACTED]"), line)
        return line

    def test_values_are_redacted_at_every_json_nesting_level(self) -> None:
        line = json.dumps({"token": "abc123", "user": "alice"})
        for _ in range(3):
            redacted = self.redact(line)
            self.assertNotIn("abc123", redacted)
            self.assertIn("alice", redacted)
            line = json.dumps({"message": line})

    def test_plain_text_forms_are_redacted(self) -> None:
        for line in ("Authorization: Bearer abc123", "password=abc123 user=alice",
                     "api_key: 'abc123'"):
            self.assertNotIn("abc123", self.redact(line))


class AlertmanagerRuleTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.document = yaml.safe_load(ALERTMANAGER_RULE_FILE.read_text(encoding="utf-8"))
        cls.rules = [
            rule
            for group in cls.document["spec"]["groups"]
            for rule in group["rules"]
        ]

    def test_manifest_contract(self) -> None:
        self.assertEqual(self.document["apiVersion"], "monitoring.coreos.com/v1")
        self.assertEqual(self.document["kind"], "PrometheusRule")
        self.assertEqual(self.document["metadata"]["namespace"], "monitoring")
        self.assertEqual(self.document["metadata"]["name"], "home-alertmanager-alerts")

    def test_rules_kustomization_includes_the_manifest(self) -> None:
        kustomization = yaml.safe_load((RULE_DIR / "kustomization.yaml").read_text(encoding="utf-8"))
        self.assertIn(ALERTMANAGER_RULE_FILE.name, kustomization["resources"])

    def test_all_required_alerts_are_present(self) -> None:
        names = {rule["alert"] for rule in self.rules}
        self.assertEqual(names, REQUIRED_ALERTMANAGER_ALERTS)

    def test_default_alerts_keep_severity_and_runbook_but_exclude_heartbeat(self) -> None:
        by_name = {rule["alert"]: rule for rule in self.rules}
        expected = {
            "AlertmanagerFailedToSendAlerts": (
                "warning",
                "https://runbooks.prometheus-operator.dev/runbooks/alertmanager/alertmanagerfailedtosendalerts",
            ),
            "AlertmanagerClusterFailedToSendAlerts": (
                "critical",
                "https://runbooks.prometheus-operator.dev/runbooks/alertmanager/alertmanagerclusterfailedtosendalerts",
            ),
        }
        for name, (severity, runbook) in expected.items():
            with self.subTest(alert=name):
                rule = by_name[name]
                self.assertEqual(rule["labels"]["severity"], severity)
                self.assertEqual(rule["annotations"]["runbook_url"], runbook)
                self.assertEqual(rule["for"], "5m")
                self.assertEqual(rule["expr"].count('receiver_name!="heartbeat"'), 2)
                self.assertNotIn("integration", rule["expr"])
                self.assertIn("alertmanager_notifications_failed_total", rule["expr"])
                self.assertIn("alertmanager_notifications_total", rule["expr"])

    def test_heartbeat_ping_failing_is_a_bounded_warning(self) -> None:
        rule = next(r for r in self.rules if r["alert"] == "HeartbeatPingFailing")
        self.assertEqual(rule["labels"]["severity"], "warning")
        self.assertEqual(rule["for"], "10m")
        self.assertIn('receiver_name="heartbeat"', rule["expr"])
        self.assertIn("increase(", rule["expr"])
        self.assertIn("[30m]", rule["expr"])
        self.assertIn(">= 4", rule["expr"])
        self.assertTrue(rule["annotations"]["summary"].strip())
        self.assertTrue(rule["annotations"]["description"].strip())

    def test_a_failed_chat_delivery_withholds_the_heartbeat(self) -> None:
        values = yaml.safe_load(VALUES_FILE.read_text(encoding="utf-8"))
        self.assertIn("receiver-name-in-metrics", values["alertmanager"]["enableFeatures"])
        secret = yaml.safe_load(
            (Path(__file__).with_name("manifests") / "external-secret-alertmanager-telegram.yaml")
            .read_text(encoding="utf-8"))
        config = yaml.safe_load(secret["spec"]["target"]["template"]["data"]["alertmanager.yaml"])
        receivers = {r["name"] for r in config["receivers"]}
        self.assertIn("heartbeat", receivers)
        inhibited = [r for r in config["inhibit_rules"]
                     if r["target_matchers"] == ['alertname = "Watchdog"']]
        self.assertEqual(len(inhibited), 1)
        for name in ("AlertmanagerFailedToSendAlerts", "AlertmanagerClusterFailedToSendAlerts"):
            self.assertIn(name, inhibited[0]["source_matchers"][0])

    def test_default_chart_rules_are_disabled(self) -> None:
        values = yaml.safe_load(
            (Path(__file__).with_name("values") / "prometheus.yaml").read_text(encoding="utf-8")
        )
        disabled = values["defaultRules"]["disabled"]
        self.assertEqual(disabled, {
            "AlertmanagerFailedToSendAlerts": True,
            "AlertmanagerClusterFailedToSendAlerts": True,
        })


class FluxRuleTests(unittest.TestCase):

    @classmethod
    def setUpClass(cls) -> None:
        cls.document = yaml.safe_load(FLUX_RULE_FILE.read_text(encoding="utf-8"))
        cls.rules = {
            rule["alert"]: rule
            for group in cls.document["spec"]["groups"]
            for rule in group["rules"]
        }
        values = yaml.safe_load(VALUES_FILE.read_text(encoding="utf-8"))
        cls.ksm = values["kube-state-metrics"]
        cls.resources = {
            resource["groupVersionKind"]["kind"]: resource
            for resource in cls.ksm["customResourceState"]["config"]["spec"]["resources"]
        }

    def test_manifest_contract(self) -> None:
        self.assertEqual(self.document["apiVersion"], "monitoring.coreos.com/v1")
        self.assertEqual(self.document["kind"], "PrometheusRule")
        self.assertEqual(self.document["metadata"]["namespace"], "monitoring")
        self.assertEqual(self.document["metadata"]["name"], "home-flux-alerts")

    def test_all_required_alerts_are_present(self) -> None:
        self.assertEqual(set(self.rules), REQUIRED_FLUX_ALERTS)

    def test_alerts_are_warning_with_telegram_annotations(self) -> None:
        for name, rule in self.rules.items():
            with self.subTest(alert=name):
                self.assertEqual(rule["labels"]["severity"], "warning")
                self.assertEqual(rule["labels"]["component"], "flux")
                self.assertEqual(rule["for"], "15m")
                self.assertTrue(rule["annotations"]["summary"].strip())
                self.assertTrue(rule["annotations"]["description"].strip())
                self.assertNotIn("\t", rule["expr"])

    def test_no_rule_references_the_removed_flux_metric(self) -> None:
        for path in sorted(RULE_DIR.glob("prometheusrule-*.yaml")):
            for rule in rules_of(path):
                with self.subTest(rules=path.name, name=rule.get("alert") or rule.get("record")):
                    self.assertNotIn(REMOVED_FLUX_METRIC, rule["expr"])

    def test_readiness_alerts_select_the_flux_custom_resource_metric(self) -> None:
        for alert, kind in (
            ("FluxKustomizationNotReady", "Kustomization"),
            ("HelmReleaseNotReady", "HelmRelease"),
        ):
            with self.subTest(alert=alert):
                self.assertEqual(
                    normalize(self.rules[alert]["expr"]),
                    f'gotk_resource_info{{ customresource_kind="{kind}", '
                    'exported_namespace="flux-system", ready!="True", '
                    'suspended!="true" } == 1',
                )

    def test_pins_stale_covers_configmap_source_and_missing_metrics(self) -> None:
        branches = [
            branch.strip()
            for branch in re.split(r"\bor\b", normalize(self.rules["PinsStale"]["expr"]))
        ]
        self.assertEqual(branches, [
            'absent(kube_configmap_info{ namespace="flux-system", '
            'configmap="home-app-images" })',
            'gotk_resource_info{ customresource_kind="GitRepository", '
            'name="flux-pins", exported_namespace="flux-system", ready!="True" }',
            'absent(gotk_resource_info{ customresource_kind="GitRepository", '
            'name="flux-pins", exported_namespace="flux-system" })',
        ])

    def test_selected_labels_are_emitted_by_kube_state_metrics(self) -> None:
        selectors = re.findall(
            r"gotk_resource_info\{([^}]*)\}", FLUX_RULE_FILE.read_text(encoding="utf-8")
        )
        self.assertTrue(selectors)
        for selector in selectors:
            matchers = dict(re.findall(r'(\w+)\s*!?=\s*"([^"]*)"', selector))
            kind = matchers["customresource_kind"]
            with self.subTest(selector=normalize(selector)):
                self.assertIn(kind, self.resources)
                resource = self.resources[kind]
                self.assertEqual(resource["metricNamePrefix"], "gotk")
                self.assertEqual(resource["metrics"][0]["name"], "resource_info")
                labels = {
                    "customresource_group",
                    "customresource_kind",
                    "customresource_version",
                }
                for metric in resource["metrics"]:
                    labels |= set(metric.get("labelsFromPath", {}))
                    labels |= set(
                        metric.get("each", {}).get("info", {}).get("labelsFromPath", {})
                    )
                self.assertLessEqual(set(matchers), labels)

    def test_custom_resource_state_covers_every_flux_resource(self) -> None:
        self.assertTrue(self.ksm["customResourceState"]["enabled"])
        expected = {
            "Kustomization": ("kustomize.toolkit.fluxcd.io", "v1"),
            "HelmRelease": ("helm.toolkit.fluxcd.io", "v2"),
            "GitRepository": ("source.toolkit.fluxcd.io", "v1"),
            "HelmRepository": ("source.toolkit.fluxcd.io", "v1"),
            "OCIRepository": ("source.toolkit.fluxcd.io", "v1"),
        }
        self.assertEqual(set(self.resources), set(expected))
        for kind, (group, version) in expected.items():
            with self.subTest(kind=kind):
                gvk = self.resources[kind]["groupVersionKind"]
                self.assertEqual((gvk["group"], gvk["version"]), (group, version))

    def test_default_collectors_stay_enabled_for_kube_configmap_info(self) -> None:
        self.assertNotIn("collectors", self.ksm)
        self.assertNotIn(
            "--custom-resource-state-only=true", self.ksm.get("extraArgs", [])
        )

    def test_rbac_allows_every_configured_flux_resource(self) -> None:
        rules = self.ksm["rbac"]["extraRules"]
        plurals = {
            "Kustomization": "kustomizations",
            "HelmRelease": "helmreleases",
            "GitRepository": "gitrepositories",
            "HelmRepository": "helmrepositories",
            "OCIRepository": "ocirepositories",
        }
        for kind, resource in self.resources.items():
            group = resource["groupVersionKind"]["group"]
            with self.subTest(kind=kind):
                matching = [rule for rule in rules if group in rule["apiGroups"]]
                self.assertTrue(matching, f"no RBAC rule for {group}")
                allowed = {
                    (api_group, plural)
                    for rule in matching
                    for api_group in rule["apiGroups"]
                    for plural in rule["resources"]
                }
                self.assertIn((group, plurals[kind]), allowed)
                self.assertTrue(
                    all(rule["verbs"] == ["list", "watch"] for rule in matching)
                )


class StationRuleTests(unittest.TestCase):

    @classmethod
    def setUpClass(cls) -> None:
        cls.document = yaml.safe_load(STATION_RULE_FILE.read_text(encoding="utf-8"))
        cls.rules = [
            rule
            for group in cls.document["spec"]["groups"]
            for rule in group["rules"]
        ]

    def test_manifest_contract(self) -> None:
        self.assertEqual(self.document["apiVersion"], "monitoring.coreos.com/v1")
        self.assertEqual(self.document["kind"], "PrometheusRule")
        self.assertEqual(self.document["metadata"]["namespace"], "monitoring")
        self.assertEqual(self.document["metadata"]["name"], "home-station-alerts")
        kustomization = yaml.safe_load((RULE_DIR / "kustomization.yaml").read_text(encoding="utf-8"))
        self.assertIn(STATION_RULE_FILE.name, kustomization["resources"])

    def test_all_required_alerts_are_present(self) -> None:
        self.assertEqual({rule["alert"] for rule in self.rules}, REQUIRED_STATION_ALERTS)

    def test_alerts_are_warning_with_russian_telegram_annotations(self) -> None:
        for rule in self.rules:
            with self.subTest(alert=rule["alert"]):
                self.assertEqual(rule["labels"]["severity"], "warning")
                self.assertEqual(rule["labels"]["component"], "station")
                self.assertTrue(rule["annotations"]["summary"].strip())
                self.assertTrue(rule["annotations"]["description"].strip())
                self.assertNotIn("\t", rule["expr"])

    def test_thresholds_and_timers_match_the_documented_contract(self) -> None:
        by_name = {rule["alert"]: rule for rule in self.rules}
        self.assertEqual(by_name["StationDown"]["for"], "5m")
        self.assertIn('job="station"', by_name["StationDown"]["expr"])
        self.assertIn("absent(", by_name["StationDown"]["expr"])
        self.assertEqual(by_name["StationCpuHot"]["for"], "10m")
        self.assertEqual(normalize(by_name["StationCpuHot"]["expr"]),
                         "pulsar_cpu_temperature_celsius > 85")
        self.assertEqual(by_name["StationMemoryHigh"]["for"], "10m")
        self.assertEqual(
            normalize(by_name["StationMemoryHigh"]["expr"]),
            "pulsar_memory_available_bytes / pulsar_memory_total_bytes < 0.10",
        )
        disk = normalize(by_name["StationDiskFilling"]["expr"])
        self.assertIn('pulsar_filesystem_free_bytes{mount="/data"}', disk)
        self.assertIn("0.15", disk)
        self.assertIn("predict_linear(", disk)
        self.assertIn("86400", disk)


class StationMetricsContractTests(unittest.TestCase):

    @classmethod
    def setUpClass(cls) -> None:
        text = PULSAR_METRICS_CATALOG.read_text(encoding="utf-8")
        cls.catalog = set(re.findall(r'"(pulsar_[a-z0-9_]+)"', text))
        cls.referenced = set()
        sources = [STATION_RULE_FILE] + sorted(STATION_DASHBOARDS.glob("*.json"))
        for path in sources:
            cls.referenced |= set(re.findall(r"\b(pulsar_[a-z0-9_]+)\b", path.read_text(encoding="utf-8")))

    def test_catalog_is_not_empty(self) -> None:
        self.assertGreater(len(self.catalog), 30)

    def test_every_referenced_metric_is_exported(self) -> None:
        def base(name: str) -> str:
            for suffix in ("_bucket", "_sum", "_count"):
                if name.endswith(suffix):
                    return name[: -len(suffix)]
            return name

        missing = sorted(name for name in self.referenced if base(name) not in self.catalog)
        self.assertEqual(missing, [])

    def test_dashboards_are_provisioned_into_the_station_folder(self) -> None:
        chart = ROOT / "projects/station/observability/chart"
        template = (chart / "templates/dashboards.yaml").read_text(encoding="utf-8")
        self.assertIn("grafana_folder", template)
        self.assertIn("grafana_dashboard", template)
        values = yaml.safe_load((chart / "values.yaml").read_text(encoding="utf-8"))
        self.assertEqual(values["folder"], "Колонка")

    def test_dashboards_use_the_station_folder_and_prometheus(self) -> None:
        paths = sorted(STATION_DASHBOARDS.glob("*.json"))
        self.assertEqual({p.stem for p in paths}, {"station-hardware", "station-pulsar"})
        for path in paths:
            document = json.loads(path.read_text(encoding="utf-8"))
            with self.subTest(dashboard=path.name):
                self.assertTrue(document["uid"].startswith("station-"))
                self.assertIn('"uid": "prometheus"', json.dumps(document))
                self.assertTrue(document["panels"])


class RuntimeMonitorTests(unittest.TestCase):

    def test_only_the_health_exporter_is_scraped(self) -> None:
        docs = [doc for doc in yaml.safe_load_all(
            HA_RUNTIME_MONITORS.read_text(encoding="utf-8")) if doc]
        monitors = [doc["metadata"]["name"] for doc in docs if doc["kind"] == "ServiceMonitor"]
        self.assertEqual(monitors, ["home-runtime"])


class RuleFileSyntaxTests(unittest.TestCase):

    @unittest.skipUnless(shutil.which("promtool"), "promtool is not installed")
    def test_every_rule_file_is_valid_promql(self) -> None:
        promtool = shutil.which("promtool")
        for path in sorted(RULE_DIR.glob("prometheusrule-*.yaml")):
            with self.subTest(rules=path.name), tempfile.TemporaryDirectory() as directory:
                rendered = Path(directory) / path.name
                rendered.write_text(
                    yaml.safe_dump(
                        yaml.safe_load(path.read_text(encoding="utf-8"))["spec"],
                        sort_keys=False,
                    ),
                    encoding="utf-8",
                )
                result = subprocess.run(
                    [promtool, "check", "rules", str(rendered)],
                    capture_output=True,
                    text=True,
                )
                self.assertEqual(result.returncode, 0, result.stderr)



class PodRestartRuleTests(unittest.TestCase):
    def test_frequent_restarts_alert_exists_and_counts_all_restarts(self) -> None:
        rules = rules_of(PODS_RULE_FILE)
        self.assertEqual([rule["alert"] for rule in rules], ["PodRestartingFrequently"])
        rule = rules[0]
        self.assertEqual(rule["labels"]["severity"], "warning")
        self.assertIn("kube_pod_container_status_restarts_total", rule["expr"])
        self.assertNotIn("waiting_reason", rule["expr"])
        self.assertIn(
            "prometheusrule-pods.yaml",
            (RULE_DIR / "kustomization.yaml").read_text(encoding="utf-8"),
        )


if __name__ == "__main__":
    unittest.main()
