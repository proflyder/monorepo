import hashlib
import json
import os
import shutil
import stat
import subprocess
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
TOKEN = "one-time-relay-token"
RELAY_KEY = "ab" * 32

FAKES = {
    "uname": 'echo "Darwin arm64"',
    "id": "echo 501",
    "sudo": """
echo "sudo $*" >> "$LAB/calls"
[[ "$1" == -v ]] && exit 0
[[ "$1" == -n ]] && shift
[[ "$1" == /* ]] || { echo "root would search PATH for $1" >&2; exit 99; }
case "$1" in
  /usr/bin/mktemp) mkdir -p "$LAB/root" && exec mktemp -d "$LAB/root/XXXXXX" ;;
  /usr/bin/install) cp "$8" "$9"; [[ ! -e "$LAB/swap" ]] || echo "#" >> "$9"; exit 0 ;;
esac
AS_ROOT=1 exec "$@"
""",
    "oras": """
case "$1" in
  repo) printf '%s\\n' sha-abc 0.1.9 latest $(cat "$LAB/newest") ;;
  resolve) echo "sha256:$(printf 'c%.0s' {1..64})" ;;
  pull) cp "$LAB/release/"* "$6/" ;;
esac
""",
    "gh": """
echo "gh $*" >> "$LAB/calls"
[[ "$1 $2" != "attestation verify" || ! -e "$LAB/unsigned" ]] || exit 1
[[ "$1" != api ]] || echo '{}'
""",
    "curl": """
echo "curl $*" >> "$LAB/calls"
while [[ "$1" != -o ]]; do shift; done
echo archive > "$2"
""",
    "ssh": 'echo "ssh $*" >> "$LAB/calls"; cat "$LAB/settings.json"',
    "kubectl.sh": """
echo "kubectl $*" >> "$LAB/calls"
case "$*" in
  *"key show") echo "RELAY_KEY" ;;
  *"token create") [[ ! -e "$LAB/no-token" ]] || exit 1; echo "valid once" >&2; echo "TOKEN" ;;
esac
""".replace("RELAY_KEY", RELAY_KEY).replace("TOKEN", TOKEN),
}

ADMIN = """
echo "mac-node${AS_ROOT:+ as root} $*" >> "$LAB/calls"
place() {
  local version="${1##*bundle-}"
  version="${version%.tar.gz}"
  mkdir -p "$PREFIX/versions/$version/bin"
  cp "$LAB/release/mac-node" "$PREFIX/versions/$version/bin/mac-node"
  ln -sfn "versions/$version" "$PREFIX/current"
}
case "$1" in
  --version) [[ ! -e "$LAB/blocked" ]] || kill -9 $$ ;;
  draft) echo '{"node": "drafted"}' ;;
  plan) echo "PLAN $(cat "$3")" ;;
  downloads) echo "t3 https://example.com/t3.tar.gz" ;;
  install)
    [[ -f "$9/t3" || -e "$PREFIX/current" ]] || exit 1
    place "$5"
    [[ "$3" -ef "$PREFIX/node.json" ]] || cp "$3" "$PREFIX/node.json"
    [[ ! -e "$LAB/install-fails" ]] || exit 1
    ;;
  update) place "$3" ;;
  joined) [[ -e "$LAB/joined" ]] ;;
  join) read -r token && [[ "$token" == TOKEN ]] && touch "$LAB/joined" ;;
  self-check) [[ -e "$LAB/joined" && ! -e "$LAB/unhealthy" ]] ;;
  status) echo "clients   $(cat "$LAB/clients" 2>/dev/null || echo 0)" ;;
  enrol) echo 1 > "$LAB/clients"; echo "QR CODE" ;;
esac
""".replace("TOKEN", TOKEN)


def program(path: Path, text: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(f"#!/usr/bin/env bash\nset -euo pipefail\n{text}")
    path.chmod(0o755)


class MacInstallTests(unittest.TestCase):
    def setUp(self) -> None:
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.lab = Path(directory.name).resolve()
        self.prefix = self.lab / "Library/AgentNode"
        self.prefix.mkdir(parents=True)
        self.temporary = self.lab / "tmp"
        self.temporary.mkdir()
        self.script = self.lab / "repo/projects/home/node/mac-install.sh"
        self.script.parent.mkdir(parents=True)
        original = (HERE / "mac-install.sh").read_text()
        moved = original.replace('PREFIX="/Library/AgentNode"', f'PREFIX="{self.prefix}"')
        self.assertNotEqual(original, moved)
        self.script.write_text(moved)
        self.script.chmod(0o755)
        for name, text in FAKES.items():
            place = self.lab / "repo/platform/mise-tasks" if name == "kubectl.sh" else self.lab / "bin"
            program(place / name, text)
        settings = {
            "node": "linux",
            "relay_address": "192.0.2.10:7443",
            "relay_key": RELAY_KEY,
            "client_relay_address": "relay.example.com:7444",
            "android_app": {"package": "com.example.app", "signing_certificate_sha256": "cd" * 32},
        }
        (self.lab / "settings.json").write_text(json.dumps(settings))
        self.release("0.1.10")

    def release(self, version: str) -> None:
        release = self.lab / "release"
        shutil.rmtree(release, ignore_errors=True)
        program(release / "mac-node", ADMIN)
        (release / f"mac-node-bundle-{version}.tar.gz").write_text("bundle")
        sums = "".join(
            f"{hashlib.sha256(file.read_bytes()).hexdigest()}  {file.name}\n" for file in sorted(release.iterdir())
        )
        (release / "SHA256SUMS").write_text(sums)
        (self.lab / "newest").write_text(version)

    def flag(self, name: str, on: bool = True) -> None:
        path = self.lab / name
        if on:
            path.touch()
        else:
            path.unlink()

    def run_script(self, *arguments: str, answer: str = "y\n") -> tuple[int, str]:
        (self.lab / "calls").write_text("")
        done = subprocess.run(
            [str(self.script), *arguments],
            input=answer,
            env={
                "PATH": f"{self.lab / 'bin'}:{os.environ['PATH']}",
                "HOME": str(self.lab),
                "TMPDIR": str(self.temporary),
                "LAB": str(self.lab),
                "PREFIX": str(self.prefix),
            },
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(list(self.temporary.iterdir()), [], "a temporary folder stayed")
        root = self.lab / "root"
        self.assertEqual(list(root.iterdir()) if root.exists() else [], [], "a folder of root stayed")
        return done.returncode, done.stdout + done.stderr

    def calls(self) -> str:
        return (self.lab / "calls").read_text()

    def assert_untouched(self) -> None:
        self.assertNotIn("sudo", self.calls())
        self.assertEqual(list(self.prefix.iterdir()), [])

    def test_the_first_run_installs_joins_and_shows_the_code(self) -> None:
        code, output = self.run_script("--node", "mac-a", "--claude", "/opt/claude")
        self.assertEqual(code, 0, output)
        self.assertIn('PLAN {"node": "drafted"}', output)
        self.assertIn("QR CODE", output)
        calls = self.calls()
        self.assertEqual((self.prefix / "current").readlink(), Path("versions/0.1.10"))
        for part in (
            f"draft --node mac-a --relay-key {RELAY_KEY} --relay-address 192.0.2.10:7443",
            "--client-relay-address relay.example.com:7444 --claude /opt/claude",
            f"--android-package com.example.app --android-certificate {'cd' * 32}",
            "--signer-workflow proflyder/monorepo/.github/workflows/_native-publish.yml --source-ref refs/heads/develop",
            "enrol --name phone",
        ):
            self.assertIn(part, calls)
        order = [
            calls.index(part)
            for part in ("attestation verify", "--version", "draft", "plan", "sudo -v", "as root install", "as root join", "as root enrol")
        ]
        self.assertEqual(order, sorted(order))

    def test_the_token_only_goes_through_the_pipe(self) -> None:
        code, output = self.run_script()
        self.assertEqual(code, 0, output)
        self.assertNotIn(TOKEN, output + self.calls())
        fakes = {self.lab / "repo/platform/mise-tasks/kubectl.sh"}
        for file in self.lab.rglob("*"):
            if stat.S_ISREG(file.lstat().st_mode) and file not in fakes and file.name != "mac-node":
                self.assertNotIn(TOKEN, file.read_text(), file)

    def test_a_second_run_changes_nothing(self) -> None:
        self.assertEqual(self.run_script()[0], 0)
        code, output = self.run_script()
        self.assertEqual(code, 0, output)
        self.assertIn("installed and healthy", output)
        self.assertIn("1 devices are enrolled", output)
        for action in ("root install", "root update", "root join\n", "root enrol", "token create", "ssh", "curl"):
            self.assertNotIn(action, self.calls())

    def test_a_run_goes_on_where_the_last_one_stopped(self) -> None:
        self.flag("install-fails")
        self.assertNotEqual(self.run_script()[0], 0)
        self.flag("install-fails", on=False)
        self.flag("no-token")
        code, _ = self.run_script()
        self.assertNotEqual(code, 0)
        self.assertNotIn("enrol", self.calls())
        self.flag("no-token", on=False)
        code, output = self.run_script()
        self.assertEqual(code, 0, output)
        self.assertIn("QR CODE", output)
        self.assertNotIn("draft", self.calls())

    def test_a_stop_before_the_configuration_finishes_the_same_version(self) -> None:
        self.assertEqual(self.run_script()[0], 0)
        (self.prefix / "node.json").unlink()
        self.release("0.1.10")
        (self.lab / "newest").write_text("0.1.11")
        self.flag("unhealthy")
        self.run_script()
        self.assertIn("root install --config", self.calls())
        self.assertIn("mac-node-bundle-0.1.10.tar.gz", self.calls())

    def test_a_newer_release_updates_and_an_older_one_is_refused(self) -> None:
        self.assertEqual(self.run_script()[0], 0)
        self.release("0.2.0")
        code, output = self.run_script()
        self.assertEqual(code, 0, output)
        self.assertIn("root update", self.calls())
        self.assertNotIn("root install", self.calls())
        self.release("0.1.11")
        code, output = self.run_script()
        self.assertEqual(code, 1, output)
        self.assertIn("use rollback", output)
        self.assertNotIn("sudo", self.calls())

    def test_nothing_happens_without_a_yes_or_with_only_a_plan(self) -> None:
        for arguments, answer, expected in (((), "n\n", 1), ((), "", 1), (("--plan",), "y\n", 0)):
            with self.subTest(arguments=arguments, answer=answer):
                code, output = self.run_script(*arguments, answer=answer)
                self.assertEqual(code, expected, output)
                self.assertIn("PLAN", output)
                self.assert_untouched()

    def test_an_unsigned_or_damaged_release_never_starts(self) -> None:
        self.flag("unsigned")
        code, output = self.run_script()
        self.assertEqual(code, 1, output)
        self.assertIn("not signed", output)
        self.assertNotIn("mac-node --version", self.calls())
        self.flag("unsigned", on=False)
        (self.lab / "release/mac-node-bundle-0.1.10.tar.gz").write_text("other")
        code, output = self.run_script()
        self.assertEqual(code, 1, output)
        self.assertIn("does not match", output)
        self.assert_untouched()

    def test_a_program_that_is_not_allowed_to_start_ends_the_run(self) -> None:
        self.flag("blocked")
        code, output = self.run_script()
        self.assertEqual(code, 1, output)
        self.assertIn("exit code 137", output)
        self.assert_untouched()

    def test_root_does_not_start_an_installer_that_changed_after_the_check(self) -> None:
        self.flag("swap")
        code, output = self.run_script()
        self.assertEqual(code, 1, output)
        self.assertIn("changed while it was copied", output)
        self.assertNotIn("as root", self.calls())

    def test_settings_of_another_relay_are_refused(self) -> None:
        settings = json.loads((self.lab / "settings.json").read_text())
        settings["relay_key"] = "00" * 32
        given = self.lab / "given.json"
        given.write_text(json.dumps(settings))
        code, output = self.run_script("--settings", str(given))
        self.assertEqual(code, 1, output)
        self.assertIn("not the key of the relay", output)
        self.assertNotIn("ssh", self.calls())
        self.assert_untouched()

    def test_options_of_the_first_run_are_refused_later(self) -> None:
        self.assertEqual(self.run_script()[0], 0)
        code, output = self.run_script("--t3-port", "3790")
        self.assertEqual(code, 1, output)
        self.assertIn("--t3-port has no effect", output)


if __name__ == "__main__":
    unittest.main()
