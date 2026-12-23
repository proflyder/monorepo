import json
import os
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent


class RootTokenRevocation(unittest.TestCase):
    def setUp(self):
        self.root = Path(tempfile.mkdtemp(prefix="openbao-bootstrap-"))
        self.addCleanup(shutil.rmtree, self.root)
        module = self.root / "projects/home/kubernetes/openbao"
        module.mkdir(parents=True)
        shutil.copy(HERE / "bootstrap.sh", module)
        shutil.copy(HERE.parent / "versions.sh", module.parent)
        (module / "configure.py").write_text("")
        secrets = self.root / "secrets/openbao"
        secrets.mkdir(parents=True)
        self.init = secrets / "init.json"
        self.init.write_text(json.dumps({"root_token": "test-root"}))
        self.bin = self.root / "bin"
        self.bin.mkdir()
        self.tool("kubectl", """echo '{"initialized": true, "sealed": false}'""")

    def tool(self, name, body):
        path = self.bin / name
        path.write_text("#!/bin/sh\n" + body + "\n")
        path.chmod(0o755)

    def run_bootstrap(self):
        return subprocess.run(
            ["bash", str(self.root / "projects/home/kubernetes/openbao/bootstrap.sh")],
            env={"PATH": f"{self.bin}:{os.environ['PATH']}", "HOME": str(self.root),
                 "KUBECONFIG": "/dev/null", "HOME_DOMAIN": "home.example.com",
                 "OPENBAO_USER": "operator"},
            capture_output=True, text=True)

    def test_confirmed_revocation_removes_the_token(self):
        self.tool("curl", f'echo "$*" > "{self.root}/argv"; '
                          f'cat > "{self.root}/stdin"; printf 204')
        result = self.run_bootstrap()
        self.assertNotIn("test-root", (self.root / "argv").read_text())
        self.assertIn('header = "X-Vault-Token: test-root"', (self.root / "stdin").read_text())
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(json.loads(self.init.read_text()), {"root_token_revoked": True})

    def test_failed_revocation_keeps_the_token_and_fails(self):
        for body in ("printf 503", "printf 000; exit 7"):
            with self.subTest(curl=body):
                self.tool("curl", body)
                result = self.run_bootstrap()
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("was not revoked", result.stderr)
                self.assertEqual(json.loads(self.init.read_text()), {"root_token": "test-root"})


if __name__ == "__main__":
    unittest.main()
