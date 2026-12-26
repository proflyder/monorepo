import base64
import hashlib
import json
import os
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
TOKEN = "one-time-relay-token"
RELAY_KEY = "ab" * 32
SETTINGS = {
    "node": "linux",
    "relay_address": "192.0.2.10:7443",
    "relay_key": RELAY_KEY,
    "client_relay_address": "relay.example.com:7444",
    "android_app": {"package": "com.example.app", "signing_certificate_sha256": "cd" * 32},
}
FAKES = {
    "oras": """
case "$1" in
  repo) printf '%s\\n' sha-abc 0.1.9 0.1.10 latest ;;
  resolve) [[ "$4" == ghcr.io/proflyder/windows-node-bundle:0.1.10 ]] && echo "sha256:$(printf 'c%.0s' {1..64})" ;;
  pull) cp "$LAB/release/"* "$6/" ;;
esac
""",
    "gh": '[[ "$1" != attestation || ! -e "$LAB/unsigned" ]]',
    "ssh": 'cat "$LAB/settings.json"',
    "kubectl.sh": f"""
case "$*" in
  *"key show") echo "{RELAY_KEY}" ;;
  *"token create") [[ ! -e "$LAB/no-token" ]] || exit 1; echo "valid once" >&2; echo "{TOKEN}" ;;
esac
""",
}


class WindowsScriptTests(unittest.TestCase):
    def setUp(self) -> None:
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.lab = Path(directory.name).resolve()
        self.temporary = self.lab / "tmp"
        self.temporary.mkdir()
        self.scripts = self.lab / "repo/projects/home/node"
        (self.scripts / "windows").mkdir(parents=True)
        for name in (
            "workstation.sh",
            "windows-command.sh",
            "windows-invite.sh",
            "windows/setup-line.sh",
            "windows/setup-line.ps1",
        ):
            shutil.copy(HERE / name, self.scripts / name)
        for name, text in FAKES.items():
            place = self.lab / ("repo/platform/mise-tasks" if name == "kubectl.sh" else "bin") / name
            place.parent.mkdir(parents=True, exist_ok=True)
            place.write_text(f"#!/usr/bin/env bash\nset -euo pipefail\n{text}")
            place.chmod(0o755)
        (self.lab / "settings.json").write_text(json.dumps(SETTINGS))
        release = self.lab / "release"
        release.mkdir()
        self.digests = []
        for name in ("windows-node.exe", "windows-node-bundle-0.1.10.tar.gz"):
            (release / name).write_text(name)
            self.digests.append(hashlib.sha256(name.encode()).hexdigest())
        (release / "SHA256SUMS").write_text(
            f"{self.digests[0]}  windows-node.exe\n{self.digests[1]}  windows-node-bundle-0.1.10.tar.gz\n"
        )

    def run_script(self, name: str, *arguments: str) -> tuple[int, str, str]:
        done = subprocess.run(
            [str(self.scripts / name), *arguments],
            env={
                "PATH": f"{self.lab / 'bin'}:{os.environ['PATH']}",
                "HOME": str(self.lab),
                "TMPDIR": str(self.temporary),
                "LAB": str(self.lab),
            },
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(list(self.temporary.iterdir()), [], "a temporary folder stayed")
        return done.returncode, done.stdout, done.stderr

    def test_the_command_is_one_line_with_the_digests_of_the_release(self) -> None:
        code, line, errors = self.run_script("windows-command.sh", "--node", "pc-a")
        self.assertEqual(code, 0, errors)
        self.assertEqual(line.count("\n"), 1)
        self.assertEqual(line.count(self.digests[0]), 2)
        self.assertIn(f"setup --version 0.1.10 --bundle {self.digests[1]} --node pc-a", line)
        self.assertNotIn("@", line)
        self.assertNotIn("192.0.2.10", line)

    def test_no_command_for_an_unsigned_or_damaged_release_or_a_strange_name(self) -> None:
        self.assertEqual(self.run_script("windows-command.sh", "--node", "pc'; calc")[:2], (2, ""))
        (self.lab / "unsigned").touch()
        code, line, errors = self.run_script("windows-command.sh")
        self.assertEqual((code, line), (1, ""))
        self.assertIn("not signed", errors)
        (self.lab / "unsigned").unlink()
        (self.lab / "release/windows-node.exe").write_text("other")
        code, line, errors = self.run_script("windows-command.sh")
        self.assertEqual((code, line), (1, ""))
        self.assertIn("does not match", errors)

    def test_the_invitation_holds_the_relay_and_the_token_only(self) -> None:
        code, line, errors = self.run_script("windows-invite.sh")
        self.assertEqual(code, 0, errors)
        self.assertNotIn(TOKEN, errors)
        prefix, body = line.strip().split(".", 1)
        self.assertEqual(prefix, "hub-invitation-1")
        value = json.loads(base64.urlsafe_b64decode(body + "=" * (-len(body) % 4)))
        relay = {key: value for key, value in SETTINGS.items() if key != "node"}
        self.assertEqual(value, {"relay": relay, "token": TOKEN})

    def test_no_invitation_without_a_token_or_for_another_relay(self) -> None:
        (self.lab / "no-token").touch()
        code, line, _ = self.run_script("windows-invite.sh")
        self.assertEqual((code, line), (1, ""))
        (self.lab / "no-token").unlink()
        given = self.lab / "given.json"
        given.write_text(json.dumps({**SETTINGS, "relay_key": "00" * 32}))
        code, line, errors = self.run_script("windows-invite.sh", "--settings", str(given))
        self.assertEqual((code, line), (1, ""))
        self.assertIn("not the key of the relay", errors)


if __name__ == "__main__":
    unittest.main()
