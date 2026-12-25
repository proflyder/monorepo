import os
from pathlib import Path
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).with_name("node")
CREATE = ROOT / "create-lxc.sh"
HARDEN = ROOT / "harden.sh"
NETWORK = (
    "--ip", "192.0.2.31",
    "--gateway", "192.0.2.1",
    "--dns", "192.0.2.1",
    "--mac", "02:00:00:00:00:31",
)


class CreateLxcTest(unittest.TestCase):
    def run_create(self, *args):
        return subprocess.run(
            ["bash", str(CREATE), "--dry-run", *args],
            check=False,
            capture_output=True,
            text=True,
        )

    def test_dry_run_uses_node_defaults(self):
        result = self.run_create(*NETWORK)
        self.assertEqual(result.returncode, 0, result.stderr)
        plan = result.stdout.replace("\\,", ",")
        for part in (
            "pct create 104",
            "debian-13-standard",
            "--hostname node",
            "--cores 6",
            "--cpuunits 50",
            "--memory 8192",
            "--swap 2048",
            "local-lvm:64",
            "--onboot 1",
            "--startup order=4,",
            "--unprivileged 1",
            "--features nesting=1 ",
        ):
            self.assertIn(part, plan)

    def test_container_gets_nothing_from_the_host(self):
        plan = self.run_create(*NETWORK).stdout
        for part in ("keyctl", "fuse", "--mp0", "--dev0", "ssh", "ip6"):
            self.assertNotIn(part, plan)

    def test_requires_static_network_and_mac(self):
        for index in range(0, len(NETWORK), 2):
            partial = NETWORK[:index] + NETWORK[index + 2:]
            self.assertNotEqual(self.run_create(*partial).returncode, 0)

    def test_rejects_invalid_addresses(self):
        for flag in ("--ip", "--gateway", "--dns", "--mac"):
            result = self.run_create(*NETWORK, flag, "wrong")
            self.assertNotEqual(result.returncode, 0, flag)
            self.assertIn("invalid", result.stderr)


class HardenTest(unittest.TestCase):
    def run_harden(self, listeners="", uid="0"):
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            log = base / "log"
            stubs = {
                "id": f"echo {uid}",
                "ss": f"printf '%s' '{listeners}'",
                "rm": 'echo "rm $*" >> "$LOG"',
            }
            for name in ("apt-get", "systemctl", "passwd"):
                stubs[name] = f'echo "{name} $*" >> "$LOG"'
            for name, body in stubs.items():
                path = base / name
                path.write_text(f"#!/bin/sh\n{body}\n", encoding="utf-8")
                path.chmod(0o755)
            script = base / "harden.sh"
            text = HARDEN.read_text(encoding="utf-8")
            script.write_text(
                text.replace("export PATH=", f"export PATH={base}:"),
                encoding="utf-8",
            )
            result = subprocess.run(
                ["bash", str(script)],
                check=False,
                capture_output=True,
                text=True,
                env={**os.environ, "LOG": str(log)},
            )
            calls = log.read_text(encoding="utf-8") if log.exists() else ""
            return result, calls

    def test_removes_sshd_and_locks_root(self):
        result, calls = self.run_harden("LISTEN 0 128 127.0.0.1:25 0.0.0.0:*")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("purge -y -qq openssh-server", calls)
        self.assertIn("mask --now nftables.service ssh.service", calls)
        self.assertIn("passwd --lock root", calls)

    def test_fails_when_a_port_is_open(self):
        result, _ = self.run_harden("LISTEN 0 128 0.0.0.0:22 0.0.0.0:*")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("0.0.0.0:22", result.stderr)

    def test_needs_root(self):
        result, calls = self.run_harden(uid="1000")
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(calls, "")


if __name__ == "__main__":
    unittest.main()
