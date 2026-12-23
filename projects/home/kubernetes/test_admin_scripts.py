import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
SHELL_SCRIPTS = (
    "apply-runtime.sh",
    "currency-bot/nft/apply.sh",
    "external-secrets/deploy.sh",
    "ha-config-sync/bootstrap.sh",
    "openbao/deploy.sh",
    "openbao/verify.sh",
    "../cloudflare/heartbeat/deploy.sh",
)
BARE_ENV = {"PATH": "/usr/bin:/bin", "HOME": "/nonexistent"}


def run(command, env=BARE_ENV):
    return subprocess.run(command, env=env, stdin=subprocess.DEVNULL,
                          capture_output=True, text=True)


class Usage(unittest.TestCase):
    def test_help_needs_no_environment(self):
        for script in SHELL_SCRIPTS:
            with self.subTest(script=script):
                result = run(["bash", str(HERE / script), "--help"])
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertTrue(result.stdout.lower().startswith("usage: "), result.stdout)
                self.assertNotIn("set -euo", result.stdout)

    def test_unknown_argument_is_a_usage_error(self):
        for script in SHELL_SCRIPTS:
            with self.subTest(script=script):
                result = run(["bash", str(HERE / script), "--no-such-option"])
                self.assertEqual(result.returncode, 2, result.stderr)
                self.assertIn("unknown argument: --no-such-option", result.stderr)

    def test_dns_script_reports_missing_arguments(self):
        result = run([sys.executable, str(HERE / "cloudflare_dns.py")])
        self.assertEqual(result.returncode, 2)
        self.assertIn("usage: cloudflare_dns.py", result.stderr)


class RuntimeStorage(unittest.TestCase):
    def apply(self, *arguments):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            log = root / "log"
            for name, body in {
                "helm": f'echo "helm $1 $2" >> "{log}"',
                "kubectl": f'echo "kubectl $3" >> "{log}"',
                "home-deploy": 'while [ $# -gt 0 ]; do case "$1" in '
                               '--storage-out|--values-out) echo x > "$2" ;; esac; shift; done',
            }.items():
                tool = root / name
                tool.write_text("#!/bin/sh\n" + body + "\n")
                tool.chmod(0o755)
            result = run(["bash", str(HERE / "apply-runtime.sh"), *arguments], {
                "PATH": f"{root}:{os.environ['PATH']}",
                "HOME_DEPLOY": str(root / "home-deploy"),
                "KUBECONFIG": "/dev/null",
                "RUNTIME_PRIVATE_VALUES": "/dev/null",
                "HEALTH_EXPORTER_IMAGE": "example.invalid/exporter@sha256:0",
            })
            self.assertEqual(result.returncode, 0, result.stderr)
            return log.read_text().splitlines()

    def test_storage_is_applied_without_touching_the_release(self):
        self.assertEqual(self.apply(), ["helm template runtime", "kubectl apply"])

    def test_bootstrap_also_installs_the_release(self):
        self.assertEqual(self.apply("--bootstrap"),
                         ["helm template runtime", "kubectl apply", "helm upgrade --install"])


if __name__ == "__main__":
    unittest.main()
