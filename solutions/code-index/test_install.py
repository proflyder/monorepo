#!/usr/bin/env python3
from __future__ import annotations

import hashlib
import http.server
import json
import os
import platform
import stat
import subprocess
import tempfile
import threading
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
INSTALL = HERE / "install.sh"
PUBLISH = HERE / "publish-oci.sh"
PACKAGE = "ghcr.io/proflyder/code-index"
REPOSITORY = "/v2/" + PACKAGE.partition("/")[2]
TITLES = {
    ("Darwin", "arm64"): "code-index-darwin-arm64",
    ("Linux", "x86_64"): "code-index-linux-x86_64",
}
TITLE = TITLES.get((platform.system(), platform.machine()))
DIST = os.environ.get("CODE_INDEX_DIST")

FAKE_PROGRAM = """#!/bin/sh
case "$1" in
  --version) echo "code-index VERSION" ;;
  wait) echo started; read -r line; echo "VERSION $line" ;;
esac
"""


def digest(data: bytes) -> str:
    return "sha256:" + hashlib.sha256(data).hexdigest()


class Registry:
    def __init__(self) -> None:
        self.tags: dict[str, str] = {}
        self.manifests: dict[str, bytes] = {}
        self.blobs: dict[str, bytes] = {}
        self.requests: list[tuple[str, str]] = []
        registry = self

        class Handler(http.server.BaseHTTPRequestHandler):
            def log_message(self, *_: object) -> None:
                pass

            def do_HEAD(self) -> None:
                self.do_GET()

            def do_GET(self) -> None:
                path = self.path.split("?")[0]
                registry.requests.append((self.command, path))
                if path == "/token":
                    return self.answer(b'{"token":"anonymous"}')
                if self.headers.get("Authorization") != "Bearer anonymous":
                    return self.send_error(401)
                kind, _, name = path.removeprefix(REPOSITORY + "/").partition("/")
                if kind == "tags":
                    names = [*registry.tags, "sha-0123456789ab", "sha256-" + "9" * 64]
                    return self.answer(json.dumps({"name": "x", "tags": names}).encode())
                if kind == "manifests":
                    name = registry.tags.get(name, name)
                    if name in registry.manifests:
                        return self.answer(registry.manifests[name], name)
                if kind == "blobs" and name in registry.blobs:
                    return self.answer(registry.blobs[name])
                return self.send_error(404)

            def answer(self, body: bytes, name: str = "") -> None:
                self.send_response(200)
                self.send_header("Content-Length", str(len(body)))
                if name:
                    self.send_header("Docker-Content-Digest", name)
                self.end_headers()
                if self.command == "GET":
                    self.wfile.write(body)

        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.url = f"http://127.0.0.1:{self.server.server_port}"
        threading.Thread(target=self.server.serve_forever, args=(0.01,), daemon=True).start()

    def close(self) -> None:
        self.server.shutdown()
        self.server.server_close()

    def publish(self, version: str, program: bytes) -> str:
        layers = []
        for title in sorted(TITLES.values()):
            data = program if title == TITLE else b"for another machine"
            self.blobs[digest(data)] = data
            layers.append(
                {
                    "mediaType": "application/octet-stream",
                    "digest": digest(data),
                    "size": len(data),
                    "annotations": {"org.opencontainers.image.title": title},
                }
            )
        manifest = json.dumps(
            {
                "schemaVersion": 2,
                "mediaType": "application/vnd.oci.image.manifest.v1+json",
                "config": {"mediaType": "application/vnd.oci.empty.v1+json", "digest": digest(b"{}"), "size": 2},
                "layers": layers,
            }
        ).encode()
        self.manifests[digest(manifest)] = manifest
        self.tags[version] = digest(manifest)
        return digest(program)


@unittest.skipIf(TITLE is None, "no build for this machine")
class InstallTests(unittest.TestCase):
    def setUp(self) -> None:
        self.registry = Registry()
        self.addCleanup(self.registry.close)
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.home = Path(directory.name) / "home dir"
        self.home.mkdir()
        self.data = self.home / ".local/share/code-index"
        self.link = self.home / ".local/bin/code-index"
        self.environment = {
            "HOME": str(self.home),
            "PATH": os.environ["PATH"],
            "CODE_INDEX_REGISTRY": self.registry.url,
        }

    def script(self, *arguments: str, code: int = 0) -> str:
        done = subprocess.run(
            [str(INSTALL), *arguments], env=self.environment, capture_output=True, text=True, timeout=60
        )
        self.assertEqual(done.returncode, code, done.stdout + done.stderr)
        return done.stdout + done.stderr

    def publish(self, *versions: str) -> None:
        for version in versions:
            self.registry.publish(version, FAKE_PROGRAM.replace("VERSION", version).encode())

    def running(self) -> str:
        done = subprocess.run([str(self.link), "--version"], capture_output=True, text=True, check=True)
        return done.stdout.strip().removeprefix("code-index ")

    def installed(self) -> list[str]:
        return sorted(path.name for path in (self.data / "versions").iterdir() if path.is_dir())

    def add_index(self) -> None:
        (self.data / "projects/shop").mkdir(parents=True)
        (self.data / "projects/shop/a.seg").write_text("index")
        (self.data / "registry.json").write_text("{}")
        (self.data / "registry.lock").write_text("")

    def test_installs_the_highest_version_by_number(self) -> None:
        self.publish("0.2.9", "0.2.10", "0.1.99")
        output = self.script("install")
        self.assertEqual(self.running(), "0.2.10")
        self.assertIn(self.registry.tags["0.2.10"], output)
        self.assertIn("to PATH", output)
        self.assertEqual(stat.S_IMODE(self.data.stat().st_mode), 0o700)
        self.assertEqual(self.installed(), ["0.2.10"])
        self.assertFalse((self.data / "registry.json").exists())
        self.assertEqual([path.name for path in self.link.parent.iterdir()], ["code-index"])

    def test_downloads_content_only_by_digest(self) -> None:
        self.publish("0.2.1")
        self.script("install", "0.2.1")
        for method, path in self.registry.requests:
            if method == "GET" and path.startswith(REPOSITORY):
                self.assertIn("/sha256:", path)

    def test_same_version_again_downloads_no_program(self) -> None:
        self.publish("0.2.1")
        self.script("install")
        self.registry.blobs.clear()
        self.script("install")
        self.assertEqual(self.running(), "0.2.1")

    def test_update_keeps_one_earlier_version_and_rollback_swaps(self) -> None:
        self.publish("0.2.1", "0.2.2", "0.2.3")
        for version in ("0.2.1", "0.2.2", "0.2.3"):
            self.script("install", version)
        self.assertEqual(self.installed(), ["0.2.2", "0.2.3"])
        self.script("rollback")
        self.assertEqual(self.running(), "0.2.2")
        self.script("rollback")
        self.assertEqual(self.running(), "0.2.3")

    def test_reinstall_does_not_lose_the_version_for_rollback(self) -> None:
        self.publish("0.2.1", "0.2.2")
        self.script("install", "0.2.1")
        self.script("install", "0.2.2")
        self.script("install", "0.2.2")
        self.script("rollback")
        self.assertEqual(self.running(), "0.2.1")

    def test_rollback_without_an_earlier_version_changes_nothing(self) -> None:
        self.assertIn("not installed", self.script("rollback", code=1))
        self.publish("0.2.1")
        self.script("install")
        self.assertIn("no earlier version", self.script("rollback", code=1))
        self.assertEqual(self.running(), "0.2.1")

    def test_broken_download_leaves_the_installed_version(self) -> None:
        self.publish("0.2.1")
        self.script("install")
        program = self.registry.publish("0.2.2", b"#!/bin/sh\n")
        for damage in (b"#!/bin/sh\necho wrong bytes\n", b"", None):
            with self.subTest(damage=damage):
                if damage is None:
                    del self.registry.blobs[program]
                else:
                    self.registry.blobs[program] = damage
                self.assertIn("nothing was changed", self.script("install", code=1))
                self.assertEqual(self.running(), "0.2.1")
                self.assertEqual(self.installed(), ["0.2.1"])
                self.assertEqual(list((self.data / "versions").glob(".download*")), [])

    def test_changed_manifest_is_refused(self) -> None:
        self.publish("0.2.1")
        self.registry.manifests[self.registry.tags["0.2.1"]] += b" "
        self.assertIn("does not match", self.script("install", code=1))
        self.assertFalse(self.link.exists())

    def test_program_that_does_not_start_is_not_linked(self) -> None:
        self.registry.publish("0.2.1", b"#!/bin/sh\nexit 1\n")
        self.assertIn("does not start", self.script("install", code=1))
        self.assertFalse(self.link.is_symlink())

    def test_unknown_version_and_wrong_arguments(self) -> None:
        self.publish("0.2.1")
        self.assertIn("not published", self.script("install", "9.9.9", code=1))
        self.assertIn("must look like", self.script("install", "../x", code=1))
        for arguments in ((), ("install", "0.2.1", "x"), ("uninstall", "--all"), ("update",)):
            self.script(*arguments, code=2)

    def test_two_versions_run_at_the_same_time(self) -> None:
        self.publish("0.2.1", "0.2.2")
        self.script("install", "0.2.1")

        def start() -> subprocess.Popen[str]:
            process = subprocess.Popen(
                [str(self.link), "wait"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True
            )
            self.assertEqual(process.stdout.readline(), "started\n")
            return process

        old = start()
        self.script("install", "0.2.2")
        new = start()
        self.assertEqual(old.communicate("done", timeout=10)[0], "0.2.1 done\n")
        self.assertEqual(new.communicate("done", timeout=10)[0], "0.2.2 done\n")

    def test_uninstall_keeps_indexes_and_purge_removes_only_its_own_files(self) -> None:
        self.publish("0.2.1")
        self.script("install")
        self.add_index()
        self.script("uninstall")
        self.assertFalse(self.link.is_symlink())
        self.assertEqual(
            sorted(path.name for path in self.data.iterdir()), ["projects", "registry.json", "registry.lock"]
        )
        self.script("install")
        (self.data / "notes.txt").write_text("not ours")
        self.assertIn("left other files", self.script("uninstall", "--purge"))
        self.assertEqual([path.name for path in self.data.iterdir()], ["notes.txt"])
        (self.data / "notes.txt").unlink()
        self.script("uninstall", "--purge")
        self.assertFalse(self.data.exists())

    def test_foreign_program_is_never_replaced(self) -> None:
        self.publish("0.2.1")
        self.link.parent.mkdir(parents=True)
        self.link.write_text("mine")
        for arguments in (("install",), ("rollback",), ("uninstall", "--purge")):
            self.assertIn("not made by this script", self.script(*arguments, code=1))
        self.assertEqual(self.link.read_text(), "mine")

    def test_data_directory_variables_are_followed(self) -> None:
        self.publish("0.2.1")
        self.environment["XDG_DATA_HOME"] = str(self.home / "xdg")
        self.script("install")
        self.assertTrue((self.home / "xdg/code-index/versions/0.2.1/code-index").is_file())
        self.script("uninstall")
        self.environment["CODE_INDEX_HOME"] = str(self.home / "own")
        self.script("install")
        self.assertTrue((self.home / "own/versions/0.2.1/code-index").is_file())

    @unittest.skipUnless(DIST, "CODE_INDEX_DIST has the released files")
    def test_released_program_indexes_and_finds(self) -> None:
        self.registry.publish("0.2.1", (Path(DIST or "") / str(TITLE)).read_bytes())
        self.script("install")
        source = self.home / "shop"
        source.mkdir()
        (source / "queue.py").write_text("def return_expired_lease(queue):\n    queue.push()\n")
        for command in (["git", "init", "-q"], ["git", "add", "-A"]):
            subprocess.run(command, cwd=source, check=True)
        subprocess.run([str(self.link), "project", "add", str(source)], env=self.environment, check=True)
        for command in (["search", "expired", "lease"], ["context", "expired lease"]):
            found = subprocess.run(
                [str(self.link), *command], cwd=source, env=self.environment, capture_output=True, text=True
            )
            self.assertEqual(found.returncode, 0, found.stderr)
            self.assertIn("return_expired_lease", found.stdout)


ORAS = """#!/bin/sh
echo "$@" >> "$ORAS_LOG"
case "$1 $2" in
  "manifest fetch") [ -n "$PUBLISHED" ] || { echo "not found" >&2; exit 1; } ;;
  "pull "*) mkdir -p "$4" && cp "$PUBLISHED" "$4/SHA256SUMS" ;;
  "resolve "*) echo sha256:abc ;;
esac
"""


@unittest.skipUnless(platform.system() == "Linux", "publishing runs on Linux only")
class PublishTests(unittest.TestCase):
    def setUp(self) -> None:
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.source = self.root / "source"
        self.source.mkdir()
        sums = ""
        for title in sorted(TITLES.values()):
            (self.source / title).write_text(title)
            sums += f"{hashlib.sha256(title.encode()).hexdigest()}  {title}\n"
        (self.source / "SHA256SUMS").write_text(sums)
        (self.root / "bin").mkdir()
        (self.root / "bin/oras").write_text(ORAS)
        (self.root / "bin/oras").chmod(0o755)

    def publish(self, *arguments: str, published: Path | str = "") -> tuple[int, str, str]:
        log = self.root / "log"
        log.write_text("")
        done = subprocess.run(
            [str(PUBLISH), "--source-dir", str(self.source), "--version", "0.2.7", *arguments],
            env={
                "PATH": f"{self.root / 'bin'}:{os.environ['PATH']}",
                "GITHUB_SHA": "a" * 40,
                "GITHUB_OUTPUT": str(self.root / "output"),
                "ORAS_LOG": str(log),
                "PUBLISHED": str(published),
            },
            capture_output=True,
            text=True,
        )
        return done.returncode, done.stdout + done.stderr, log.read_text()

    def test_new_version_is_pushed_and_its_digest_reported(self) -> None:
        code, output, log = self.publish()
        self.assertEqual(code, 0, output)
        self.assertIn("push ghcr.io/proflyder/code-index:0.2.7", log)
        self.assertIn("sha-aaaaaaaaaaaa", log)
        self.assertIn("digest=sha256:abc", (self.root / "output").read_text())

    def test_published_version_is_immutable(self) -> None:
        code, output, log = self.publish(published=self.source / "SHA256SUMS")
        self.assertEqual((code, "push " in log), (0, False), output)
        other = self.root / "other"
        other.write_text("different")
        code, output, log = self.publish(published=other)
        self.assertEqual((code, "push " in log), (1, False), output)
        self.assertIn("different content", output)
        code, output, log = self.publish("--replace", published=other)
        self.assertEqual((code, "push " in log), (0, True), output)

    def test_damaged_file_is_not_published(self) -> None:
        (self.source / "code-index-linux-x86_64").write_text("damaged")
        code, _, log = self.publish()
        self.assertEqual((code, log), (1, ""))


if __name__ == "__main__":
    unittest.main()
