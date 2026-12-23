#!/usr/bin/env python3

from __future__ import annotations

import hashlib
import os
import subprocess
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parent.parent / "publish-oci.sh"
REPOSITORY = "registry.example/pulsar"
VERSION = "v0.6.7"
LAYERS = ("pulsar-aarch64.bin", "pulsar-armhf.bin", "zigbee-coordinator.ybl", "zigbee-router.ybl")

FAKE_ORAS = """#!/usr/bin/env bash
set -euo pipefail
echo "$*" >> "$FAKE_REGISTRY/calls"
[[ -z "${FAKE_ORAS_ERROR:-}" ]] || { echo "$FAKE_ORAS_ERROR" >&2; exit 1; }
tag_dir() { echo "$FAKE_REGISTRY/tags/${1##*:}"; }
case "$1" in
  manifest)
    [[ -d "$(tag_dir "$3")" ]] || { echo "Error: $3: not found" >&2; exit 1; }
    ;;
  pull)
    cp "$(tag_dir "$2")"/* "$4"/
    ;;
  push)
    dir="$(tag_dir "$2")"
    rm -rf "$dir"
    mkdir -p "$dir"
    cp ./* "$dir"/
    ;;
  resolve)
    echo "sha256:$(cksum < "$(tag_dir "$2")/SHA256SUMS" | tr -d ' ')"
    ;;
  tag)
    [[ -z "${FAKE_TAG_ERROR:-}" ]] || { echo "$FAKE_TAG_ERROR" >&2; exit 1; }
    rm -rf "$FAKE_REGISTRY/tags/$3"
    cp -R "$(tag_dir "$2")" "$FAKE_REGISTRY/tags/$3"
    ;;
esac
"""


class PublishTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.registry = self.root / "registry"
        (self.registry / "tags").mkdir(parents=True)
        self.output = self.root / "github-output"
        oras = self.root / "bin" / "oras"
        oras.parent.mkdir()
        oras.write_text(FAKE_ORAS)
        oras.chmod(0o755)

    def build(self, content: str) -> Path:
        out = self.root / content
        out.mkdir(exist_ok=True)
        sums = []
        for name in LAYERS:
            data = f"{content} {name}".encode()
            (out / name).write_bytes(data)
            sums.append(f"{hashlib.sha256(data).hexdigest()}  {name}\n")
        (out / "SHA256SUMS").write_text("".join(sums))
        return out

    def publish(self, content: str, *args: str, **env: str) -> subprocess.CompletedProcess:
        return subprocess.run(
            ["bash", str(SCRIPT), "--source-dir", str(self.build(content)), "--version", VERSION, *args],
            env={
                **os.environ,
                "PATH": f"{self.root / 'bin'}:{os.environ['PATH']}",
                "FAKE_REGISTRY": str(self.registry),
                "OCI_REPOSITORY": REPOSITORY,
                "GITHUB_OUTPUT": str(self.output),
                "GITHUB_STEP_SUMMARY": "",
                **env,
            },
            capture_output=True,
            text=True,
            check=False,
        )

    def published(self, tag: str) -> str:
        return (self.registry / "tags" / tag / "pulsar-armhf.bin").read_text().split()[0]

    def pushes(self) -> int:
        return sum(line.startswith("push ") for line in (self.registry / "calls").read_text().splitlines())

    def test_a_new_version_is_published_and_becomes_latest(self):
        result = self.publish("first")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual((self.published(VERSION), self.published("latest")), ("first", "first"))
        self.assertIn("digest=sha256:", self.output.read_text())

    def test_a_rerun_after_a_failed_latest_tag_finishes_the_publication(self):
        self.assertNotEqual(self.publish("first", FAKE_TAG_ERROR="registry is down").returncode, 0)
        self.assertFalse((self.registry / "tags" / "latest").exists())
        result = self.publish("first")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.published("latest"), "first")
        self.assertEqual(self.pushes(), 1)
        self.assertIn("digest=sha256:", self.output.read_text())

    def test_other_content_under_a_published_version_is_refused(self):
        self.assertEqual(self.publish("first").returncode, 0)
        result = self.publish("second")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("already exists with different content", result.stderr)
        self.assertEqual((self.published(VERSION), self.published("latest")), ("first", "first"))

    def test_replace_overwrites_the_published_version(self):
        self.assertEqual(self.publish("first").returncode, 0)
        result = self.publish("second", "--replace")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual((self.published(VERSION), self.published("latest")), ("second", "second"))

    def test_a_registry_error_is_not_taken_for_a_free_version(self):
        result = self.publish("first", FAKE_ORAS_ERROR="unauthorized")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("cannot check", result.stderr)
        self.assertEqual(self.pushes(), 0)


if __name__ == "__main__":
    unittest.main()
