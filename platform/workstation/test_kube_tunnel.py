import os
import pathlib
import re
import subprocess
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
SCRIPT = ROOT / "platform/workstation/with-kube-tunnel.sh"
KUBECONFIG = (
    "apiVersion: v1\nkind: Config\nclusters:\n"
    "- cluster:\n    server: {server}\n  name: home\n"
    "contexts:\n- context:\n    cluster: home\n    user: home\n  name: home\n"
    "current-context: home\nusers:\n- name: home\n  user: {{}}\n"
)
PRINT_CONFIG = 'cat "$KUBECONFIG"; ls -l "$KUBECONFIG"; echo "path=$KUBECONFIG"'


class KubeTunnelTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = pathlib.Path(directory.name)
        self.ssh_log = self.root / "ssh.log"
        self.ssh_config = self.root / "ssh_config"
        self.ssh_config.write_text("")
        ssh = self.root / "bin/ssh"
        ssh.parent.mkdir()
        ssh.write_text('#!/bin/sh\necho "$@" >>"$SSH_LOG"\n')
        ssh.chmod(0o755)

    def start(self, command, server=None, kubeconfig=None):
        env = dict(os.environ)
        env.pop("KUBECONFIG", None)
        env["PATH"] = f"{self.root / 'bin'}:{env['PATH']}"
        env["SSH_LOG"] = str(self.ssh_log)
        env["SSH_CONFIG"] = str(self.ssh_config)
        if server is not None:
            path = self.root / "kubeconfig"
            path.write_text(KUBECONFIG.format(server=server))
            kubeconfig = str(path)
        if kubeconfig is not None:
            env["KUBECONFIG"] = kubeconfig
        return subprocess.run(
            [str(SCRIPT), "bash", "-c", command],
            env=env,
            text=True,
            capture_output=True,
            check=False,
        )

    def test_a_missing_kubeconfig_is_refused(self):
        result = self.start("true")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("KUBECONFIG", result.stderr)

    def test_a_missing_file_is_refused(self):
        result = self.start("true", kubeconfig="/does/not/exist")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("does not exist", result.stderr)

    def test_a_foreign_server_is_refused(self):
        result = self.start("true", server="https://10.0.0.1:6443")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("refusing kubeconfig server", result.stderr)
        self.assertFalse(self.ssh_log.exists())

    def test_every_call_owns_its_tunnel_and_kubeconfig(self):
        sockets = set()
        for _ in range(2):
            self.ssh_log.unlink(missing_ok=True)
            result = self.start(PRINT_CONFIG, server="https://127.0.0.1:16443")
            self.assertEqual(result.returncode, 0, result.stderr)
            port = re.search(r"server: https://127\.0\.0\.1:(\d+)", result.stdout).group(1)
            self.assertNotEqual(port, "16443")
            self.assertIn("-rw-------", result.stdout)
            opened, closed = self.ssh_log.read_text().splitlines()
            self.assertIn(f"-L 127.0.0.1:{port}:127.0.0.1:6443", opened)
            socket = re.search(r"-S (\S+)", opened).group(1)
            self.assertIn(f"-S {socket} -O exit", closed)
            sockets.add(socket)
            private = re.search(r"path=(\S+)", result.stdout).group(1)
            self.assertFalse(pathlib.Path(private).parent.exists())
        self.assertEqual(len(sockets), 2)

    def test_the_exit_code_of_the_command_is_kept(self):
        result = self.start("exit 7", server="https://127.0.0.1:16443")
        self.assertEqual(result.returncode, 7)


if __name__ == "__main__":
    unittest.main()
