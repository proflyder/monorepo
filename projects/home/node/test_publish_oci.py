import hashlib
import os
import subprocess
import tempfile
import unittest
from pathlib import Path

PUBLISH = Path(__file__).resolve().parent / "publish-oci.sh"
VERSION = "0.1.7"
BUNDLE = f"node-bundle-{VERSION}.tar.gz"

ORAS = """#!/usr/bin/env bash
set -euo pipefail
echo "$*" >> "$REGISTRY/calls"
tag="$REGISTRY/${2##*:}"
case "$1" in
  manifest) [[ -d "$REGISTRY/${3##*:}" ]] || { echo "${ORAS_ERROR:-$3: not found}" >&2; exit 1; } ;;
  pull) cp -R "$tag" "$4" ;;
  push) rm -rf "$tag"; mkdir "$tag"; cp ./* "$tag/" ;;
  resolve) echo "sha256:abc" ;;
esac
"""

SHA256SUM = """#!/usr/bin/env bash
exec shasum -a 256 "$@"
"""


class PublishTests(unittest.TestCase):
    def setUp(self) -> None:
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.registry = self.root / "registry"
        self.registry.mkdir()
        (self.registry / "calls").touch()
        tools = self.root / "bin"
        tools.mkdir()
        for name, text in {"oras": ORAS, "sha256sum": SHA256SUM}.items():
            (tools / name).write_text(text)
            (tools / name).chmod(0o755)

    def publish(self, content: str, *arguments: str, damaged: bool = False, **env: str) -> tuple[int, str]:
        source = Path(tempfile.mkdtemp(dir=self.root))
        sums = ""
        for name in ("node-bundle.tar.gz", "node-admin"):
            (source / name).write_text(content)
            sums += f"{hashlib.sha256(content.encode()).hexdigest()}  {name}\n"
        (source / "SHA256SUMS").write_text(sums)
        if damaged:
            (source / "node-admin").write_text("damaged")
        done = subprocess.run(
            [str(PUBLISH), "--source-dir", str(source), "--version", VERSION, *arguments],
            env={
                "PATH": f"{self.root / 'bin'}:{os.environ['PATH']}",
                "GITHUB_SHA": "a" * 40,
                "GITHUB_OUTPUT": str(self.root / "output"),
                "REGISTRY": str(self.registry),
                **env,
            },
            capture_output=True,
            text=True,
            check=False,
        )
        return done.returncode, done.stdout + done.stderr

    def pushes(self) -> int:
        return (self.registry / "calls").read_text().count("push ")

    def test_the_bundle_is_published_under_its_versioned_name(self) -> None:
        code, output = self.publish("first")
        self.assertEqual(code, 0, output)
        published = self.registry / VERSION
        self.assertEqual((published / BUNDLE).read_text(), "first")
        self.assertIn(BUNDLE, (published / "SHA256SUMS").read_text())
        self.assertIn("digest=sha256:abc", (self.root / "output").read_text())

    def test_a_published_version_changes_only_on_request(self) -> None:
        self.assertEqual(self.publish("first")[0], 0)
        self.assertEqual(self.publish("first")[0], 0)
        self.assertEqual(self.pushes(), 1)
        code, output = self.publish("second")
        self.assertEqual((code, self.pushes()), (1, 1), output)
        self.assertIn("different content", output)
        self.assertEqual(self.publish("second", "--replace")[0], 0)
        self.assertEqual(self.pushes(), 2)

    def test_damaged_files_and_registry_errors_publish_nothing(self) -> None:
        self.assertNotEqual(self.publish("first", damaged=True)[0], 0)
        code, output = self.publish("first", ORAS_ERROR="unauthorized")
        self.assertEqual((code, self.pushes()), (1, 0), output)
        self.assertIn("cannot check", output)


if __name__ == "__main__":
    unittest.main()
