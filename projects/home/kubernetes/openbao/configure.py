#!/usr/bin/env python3
from __future__ import annotations

import argparse
import json
import os
import secrets
import string
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[4]
SECRETS = ROOT / "secrets" / "openbao"
SECRETS_GATEWAY_DENY = (
    ROOT / "projects" / "home" / "kubernetes" / "secrets-gateway"
    / "manifests" / "deny.json"
)
SECRETS_GATEWAY_ALLOW = """\
path "secret/data/*" {
  capabilities = ["read", "update", "delete"]
}

path "secret/metadata/*" {
  capabilities = ["read", "list"]
}

path "secret/metadata" {
  capabilities = ["list"]
}"""
SECRETS_GATEWAY_STATIC_DENY = """\
path "secret/destroy/*" {
  capabilities = ["deny"]
}

path "secret/delete/*" {
  capabilities = ["deny"]
}

path "secret/undelete/*" {
  capabilities = ["deny"]
}

path "secret/subkeys/*" {
  capabilities = ["deny"]
}

path "secret/config" {
  capabilities = ["deny"]
}

path "sys/*" {
  capabilities = ["deny"]
}

path "auth/*" {
  capabilities = ["deny"]
}

path "identity/*" {
  capabilities = ["deny"]
}"""


def secrets_gateway_deny_block(path: str) -> str:
    return 'path "%s" {\n  capabilities = ["deny"]\n}' % path


def secrets_gateway_policy() -> str:
    prefixes = json.loads(
        SECRETS_GATEWAY_DENY.read_text(encoding="utf-8"))["prefixes"]
    blocks = []
    for prefix in prefixes:
        for kind in ("data", "metadata"):
            blocks.append(secrets_gateway_deny_block(f"secret/{kind}/{prefix}"))
            blocks.append(secrets_gateway_deny_block(f"secret/{kind}/{prefix}/*"))
    return "\n\n".join(
        [SECRETS_GATEWAY_ALLOW, SECRETS_GATEWAY_STATIC_DENY, *blocks]) + "\n"


SECRETS_GATEWAY_POLICY = secrets_gateway_policy()

ISOLATED_AGENT_HOST_INSTANCES = ("work", "personal")


def agent_host_instance_policy(instance: str) -> str:
    return (
        f'path "secret/data/k8s/agent-host-{instance}/*" {{\n'
        '  capabilities = ["read"]\n'
        '}\n'
        f'path "secret/metadata/k8s/agent-host-{instance}/*" {{\n'
        '  capabilities = ["read"]\n'
        '}\n'
    )


def agent_host_instance_roles() -> dict:
    return {
        f"agent-host-{instance}-eso": (
            ["agent-host-secrets"], [f"agent-host-{instance}"], [f"agent-host-{instance}-eso"])
        for instance in ISOLATED_AGENT_HOST_INSTANCES
    }


GITHUB_ISSUER = "https://token.actions.githubusercontent.com"
GITHUB_STATION_ENVIRONMENT = "Station"
GITHUB_ANDROID_ENVIRONMENT = "Android"
GITHUB_ANDROID_REF = "refs/pull/*/merge"
GITHUB_ANDROID_WORKFLOW = ".github/workflows/_android-release.yml"
GITHUB_ANDROID_EVENT = "pull_request"
GITHUB_ANDROID_RELEASE_REF = "refs/heads/develop"
GITHUB_ANDROID_RELEASE_WORKFLOW = ".github/workflows/_android-release.yml"
GITHUB_ANDROID_RELEASE_EVENT = "workflow_dispatch"
GITHUB_ANDROID_CLEANUP_REF = "refs/heads/develop"
GITHUB_ANDROID_CLEANUP_WORKFLOW = ".github/workflows/_cleanup.yml"
GITHUB_ANDROID_CLEANUP_EVENTS = ["schedule", "workflow_dispatch"]

ADMIN_POLICY = """\
# Full administration, minus operations that can destroy availability or
# bypass the audit trail. Those stay with recovery keys / the node admin.
path "*" {
  capabilities = ["create", "read", "update", "delete", "list", "sudo"]
}

path "sys/seal" {
  capabilities = ["deny"]
}
path "sys/step-down" {
  capabilities = ["deny"]
}
path "sys/raw/*" {
  capabilities = ["deny"]
}
path "sys/replication/*" {
  capabilities = ["deny"]
}
path "sys/rotate" {
  capabilities = ["deny"]
}
path "sys/rekey/*" {
  capabilities = ["deny"]
}
path "sys/rekey-recovery-key/*" {
  capabilities = ["deny"]
}
"""

CI_ANDROID_POLICY = """\
# The Android App Distribution job reads exactly its own CI entry.
path "secret/data/ci/android-distribute" {
  capabilities = ["read"]
}
path "secret/metadata/ci/android-distribute" {
  capabilities = ["read"]
}
"""

STATION_POLICY = """\
# The station (firmware) deploy reads exactly its own CI entry.
path "secret/data/ci/deploy-station" {
  capabilities = ["read"]
}
path "secret/metadata/ci/deploy-station" {
  capabilities = ["read"]
}
"""

K8S_POLICY = """\
# Workloads and External Secrets Operator read only secret/k8s/*.
path "secret/data/k8s/*" {
  capabilities = ["read"]
}
path "secret/metadata/k8s/*" {
  capabilities = ["read", "list"]
}
path "secret/metadata/k8s" {
  capabilities = ["list"]
}
""" + "".join(
    'path "secret/%s/k8s/agent-host-%s/*" {\n  capabilities = ["deny"]\n}\n' % (kind, instance)
    for instance in ISOLATED_AGENT_HOST_INSTANCES
    for kind in ("data", "metadata")
)

OPERATOR_KV_POLICY = """\
# Operator automation (a periodic orphan token kept only on the owner's Mac):
# create/update application, CI and infra secrets, never delete them, and nothing
# outside KV (no sys/*, auth, policies, unseal, users). Token self-renew,
# lookup and revoke come from the default policy.
path "secret/data/ci/*" {
  capabilities = ["create", "read", "update", "patch"]
}
path "secret/data/k8s/*" {
  capabilities = ["create", "read", "update", "patch"]
}
path "secret/metadata/ci/*" {
  capabilities = ["read", "list"]
}
path "secret/metadata/k8s/*" {
  capabilities = ["read", "list"]
}
path "secret/metadata/ci" {
  capabilities = ["list"]
}
path "secret/metadata/k8s" {
  capabilities = ["list"]
}
# Owner workstation and infrastructure credentials (SSH keys, CAs, backup
# passwords, admin kubeconfigs); catalogue — platform/workstation/catalog.json.
path "secret/data/infra/*" {
  capabilities = ["create", "read", "update", "patch"]
}
path "secret/metadata/infra/*" {
  capabilities = ["read", "list"]
}
path "secret/metadata/infra" {
  capabilities = ["list"]
}
"""

BACKUP_POLICY = """\
# Only raft snapshots for the nightly CronJob.
path "sys/storage/raft/snapshot" {
  capabilities = ["read"]
}
"""


def curl_quote(value: str) -> str:
    return '"' + value.replace("\\", "\\\\").replace('"', '\\"') + '"'


class Bao:
    def __init__(self, addr: str, token: str, resolve_ip: str | None) -> None:
        self.addr = addr.rstrip("/")
        self.token = token
        self.resolve_ip = resolve_ip

    def call(self, method: str, path: str, data: dict | None = None) -> tuple[int, object]:
        host = self.addr.split("://", 1)[1].split("/", 1)[0]
        command = ["curl", "-sS", "--max-time", "20", "-X", method, "--config", "-"]
        if self.resolve_ip:
            command += ["--resolve", f"{host}:443:{self.resolve_ip}"]
        config = []
        if self.token:
            config.append("header = " + curl_quote("X-Vault-Token: " + self.token))
        if data is not None:
            config.append('header = "Content-Type: application/json"')
            config.append("data-binary = " + curl_quote(json.dumps(data)))
        command += ["-w", "\n%{http_code}", self.addr + path]
        result = subprocess.run(command, input="\n".join(config) + "\n",
                                capture_output=True, text=True)
        if result.returncode != 0:
            sys.exit(f"curl failed for {method} {path}: {result.stderr.strip()}")
        body, _, code = result.stdout.rpartition("\n")
        parsed: object = None
        if body.strip():
            try:
                parsed = json.loads(body)
            except json.JSONDecodeError:
                parsed = body
        return int(code), parsed

    def expect(self, method: str, path: str, data: dict | None = None) -> object:
        code, body = self.call(method, path, data)
        if not 200 <= code < 300:
            sys.exit(f"{method} {path} failed with {code}: {body}")
        return body


def password(length: int = 28) -> str:
    alphabet = string.ascii_letters + string.digits + "-_"
    return "".join(secrets.choice(alphabet) for _ in range(length))


def keys_of(bao: Bao, path: str) -> dict:
    code, body = bao.call("GET", path)
    if code == 404:
        return {}
    if code != 200 or not isinstance(body, dict):
        sys.exit(f"GET {path} failed with {code}: {body}")
    return body.get("data") or {}


def ensure_kv(bao: Bao) -> None:
    mounts = keys_of(bao, "/v1/sys/mounts")
    if "secret/" not in mounts:
        bao.expect("POST", "/v1/sys/mounts/secret",
                   {"type": "kv", "options": {"version": "2"},
                    "description": "home secrets (KV v2)"})
        print("kv: mounted secret/ (v2)")
        return
    version = (mounts["secret/"].get("options") or {}).get("version")
    if version != "2":
        sys.exit(f"secret/ exists but is not KV v2 (version={version})")
    print("kv: secret/ already present")


def ensure_audit(bao: Bao) -> None:
    devices = keys_of(bao, "/v1/sys/audit")
    if "stdout/" in devices:
        print("audit: stdout device active")
    else:
        print("warning: stdout audit device is not active yet "
              "(declarative config applies on the next server start)",
              file=sys.stderr)


def ensure_auth(bao: Bao, path: str, body: dict) -> bool:
    methods = keys_of(bao, "/v1/sys/auth")
    if path + "/" in methods:
        return False
    bao.expect("POST", f"/v1/sys/auth/{path}", body)
    return True


def policies(station_repository: str | None) -> dict[str, str]:
    station = {"ci-station": STATION_POLICY} if station_repository else {}
    return {
        "admin": ADMIN_POLICY,
        "ci-android": CI_ANDROID_POLICY,
        **station,
        "k8s-read": K8S_POLICY,
        "backup": BACKUP_POLICY,
        "secrets-gateway": SECRETS_GATEWAY_POLICY,
        "operator-kv": OPERATOR_KV_POLICY,
        **{f"agent-host-{instance}-eso": agent_host_instance_policy(instance)
           for instance in ISOLATED_AGENT_HOST_INSTANCES},
    }


def check_policies(bao: Bao, expected: dict[str, str]) -> bool:
    matches = True
    for name, policy in expected.items():
        code, body = bao.call("GET", f"/v1/sys/policies/acl/{name}")
        data = body.get("data") if isinstance(body, dict) else None
        live = (data or {}).get("policy")
        if code != 200 or not isinstance(live, str):
            result = f"not readable (HTTP {code})"
        elif live.strip() != policy.strip():
            result = "differs from configure.py"
        else:
            print(f"OK   policy {name}")
            continue
        print(f"FAIL policy {name}: {result}")
        matches = False
    return matches


def ensure_policy(bao: Bao, name: str, policy: str) -> None:
    bao.expect("PUT", f"/v1/sys/policies/acl/{name}", {"policy": policy})
    print(f"policy: {name}")


def ensure_userpass(bao: Bao, user: str) -> None:
    created = ensure_auth(bao, "userpass", {"type": "userpass"})
    print("auth: userpass " + ("enabled" if created else "already enabled"))

    password_file = SECRETS / "human.pass"
    code, _ = bao.call("GET", f"/v1/auth/userpass/users/{user}")
    if code == 200:
        print(f"user: {user} already exists (password unchanged)")
        if not password_file.exists():
            print(f"note: {password_file} is missing; rotate the password in the UI",
                  file=sys.stderr)
        return
    if code != 404:
        sys.exit(f"GET userpass user failed with {code}")

    SECRETS.mkdir(mode=0o700, parents=True, exist_ok=True)
    if password_file.exists():
        secret = password_file.read_text(encoding="utf-8").strip()
    else:
        secret = password()
    bao.expect("POST", f"/v1/auth/userpass/users/{user}",
               {"password": secret, "token_policies": "admin",
                "token_ttl": "8h", "token_max_ttl": "24h"})
    password_file.write_text(secret + "\n", encoding="utf-8")
    password_file.chmod(0o600)
    print(f"user: {user} created (password in {password_file})")


def ensure_github(bao: Bao, audience: str, repository: str,
                  station_repository: str | None = None) -> None:
    created = ensure_auth(bao, "github", {"type": "jwt"})
    print("auth: jwt (github) " + ("enabled" if created else "already enabled"))
    bao.expect("POST", "/v1/auth/github/config",
               {"oidc_discovery_url": GITHUB_ISSUER, "bound_issuer": GITHUB_ISSUER})
    android_roles = {
        "android-distribute": GITHUB_ANDROID_WORKFLOW,
    }
    for role, workflow in android_roles.items():
        bao.expect("POST", f"/v1/auth/github/role/{role}", {
            "role_type": "jwt",
            "user_claim": "job_workflow_ref",
            "bound_audiences": [audience],
            "bound_claims_type": "glob",
            "bound_claims": {
                "repository": repository,
                "environment": GITHUB_ANDROID_ENVIRONMENT,
                "ref": GITHUB_ANDROID_REF,
                "job_workflow_ref": f"{repository}/{workflow}@{GITHUB_ANDROID_REF}",
                "event_name": GITHUB_ANDROID_EVENT,
            },
            "token_policies": ["ci-android"],
            "token_ttl": "10m",
            "token_max_ttl": "15m",
            "clock_skew": 60,
        })
        print(f"role: auth/github/role/{role} (audience %s)" % audience)
    bao.expect("POST", "/v1/auth/github/role/android-release", {
        "role_type": "jwt",
        "user_claim": "job_workflow_ref",
        "bound_audiences": [audience],
        "bound_claims_type": "glob",
        "bound_claims": {
            "repository": repository,
            "environment": GITHUB_ANDROID_ENVIRONMENT,
            "ref": GITHUB_ANDROID_RELEASE_REF,
            "job_workflow_ref": (
                f"{repository}/{GITHUB_ANDROID_RELEASE_WORKFLOW}"
                f"@{GITHUB_ANDROID_RELEASE_REF}"
            ),
            "event_name": GITHUB_ANDROID_RELEASE_EVENT,
        },
        "token_policies": ["ci-android"],
        "token_ttl": "10m",
        "token_max_ttl": "15m",
        "clock_skew": 60,
    })
    print(f"role: auth/github/role/android-release (audience %s)" % audience)
    bao.expect("POST", "/v1/auth/github/role/android-cleanup", {
        "role_type": "jwt",
        "user_claim": "job_workflow_ref",
        "bound_audiences": [audience],
        "bound_claims_type": "glob",
        "bound_claims": {
            "repository": repository,
            "environment": GITHUB_ANDROID_ENVIRONMENT,
            "ref": GITHUB_ANDROID_CLEANUP_REF,
            "job_workflow_ref": (
                f"{repository}/{GITHUB_ANDROID_CLEANUP_WORKFLOW}"
                f"@{GITHUB_ANDROID_CLEANUP_REF}"
            ),
            "event_name": GITHUB_ANDROID_CLEANUP_EVENTS,
        },
        "token_policies": ["ci-android"],
        "token_ttl": "10m",
        "token_max_ttl": "15m",
        "clock_skew": 60,
    })
    print(f"role: auth/github/role/android-cleanup (audience %s)" % audience)
    if not station_repository:
        return
    bao.expect("POST", "/v1/auth/github/role/deploy-station", {
        "role_type": "jwt",
        "user_claim": "job_workflow_ref",
        "bound_audiences": [audience],
        "bound_claims": {
            "repository": station_repository,
            "environment": GITHUB_STATION_ENVIRONMENT,
        },
        "token_policies": ["ci-station"],
        "token_ttl": "10m",
        "token_max_ttl": "15m",
        "clock_skew": 60,
    })
    print("role: auth/github/role/deploy-station (audience %s)" % audience)


def ensure_kubernetes(bao: Bao) -> None:
    created = ensure_auth(bao, "kubernetes", {"type": "kubernetes"})
    print("auth: kubernetes " + ("enabled" if created else "already enabled"))
    bao.expect("POST", "/v1/auth/kubernetes/config",
               {"kubernetes_host": "https://kubernetes.default.svc:443"})
    roles = {
        "external-secrets": (["external-secrets"], ["external-secrets"], ["k8s-read"]),
        "k8s-smoke": (["openbao-smoke"], ["openbao-smoke"], ["k8s-read"]),
        "backup": (["openbao-backup"], ["openbao"], ["backup"]),
        "secrets-gateway": (["secrets-gateway"], ["home-assistant"], ["secrets-gateway"]),
        **agent_host_instance_roles(),
    }
    for name, (accounts, namespaces, policies) in roles.items():
        audience = "secrets-gateway" if name == "secrets-gateway" else ""
        bao.expect("POST", f"/v1/auth/kubernetes/role/{name}", {
            "bound_service_account_names": accounts,
            "bound_service_account_namespaces": namespaces,
            "token_policies": policies,
            "token_ttl": "20m",
            "token_max_ttl": "1h",
            "audience": audience,
        })
        print(f"role: auth/kubernetes/role/{name}")


def ensure_secret(bao: Bao, path: str, data: dict) -> None:
    code, _ = bao.call("GET", f"/v1/secret/data/{path}")
    if code == 200:
        print(f"kv: secret/{path} exists")
        return
    if code != 404:
        sys.exit(f"GET secret/{path} failed with {code}")
    bao.expect("POST", f"/v1/secret/data/{path}", {"data": data})
    print(f"kv: secret/{path} seeded")


def ensure_totp(bao: Bao, enforce: bool) -> None:
    code, body = bao.call("LIST", "/v1/identity/mfa/method")
    if code not in (200, 404):
        sys.exit(f"LIST identity/mfa/method failed with {code}: {body}")
    methods = ((body or {}).get("data") or {}).get("keys", []) if code == 200 else []
    method_id = None
    for entry in methods:
        code, body = bao.call("GET", f"/v1/identity/mfa/method/{entry}")
        data = (body or {}).get("data", {}) if isinstance(body, dict) else {}
        if (data.get("name") or data.get("method_name")) == "human-totp":
            method_id = data.get("id", entry)
            break
    if method_id is None:
        body = bao.expect("POST", "/v1/identity/mfa/method/totp", {
            "method_name": "human-totp",
            "issuer": "OpenBao home",
            "period": 30,
            "digits": 6,
            "algorithm": "SHA1",
            "generate": False,
        })
        method_id = (body or {}).get("data", {}).get("method_id")
        print("mfa: method human-totp created (per-entity TOTP)")
    else:
        print("mfa: method human-totp already exists")
    if method_id:
        (SECRETS / "totp-method-id").write_text(method_id + "\n", encoding="utf-8")

    if not enforce:
        code, _ = bao.call("GET", "/v1/identity/mfa/login-enforcement/userpass-totp")
        if code == 200:
            print("mfa: TOTP already enforced on auth/userpass")
        else:
            print("mfa: enforcement not enabled (enroll a device, then run --enforce-totp)")
        return
    methods_list = keys_of(bao, "/v1/sys/auth")
    accessor = (methods_list.get("userpass/") or {}).get("accessor")
    if not accessor:
        sys.exit("userpass mount accessor is missing")
    bao.expect("POST", "/v1/identity/mfa/login-enforcement/userpass-totp", {
        "mfa_method_ids": [method_id],
        "auth_method_accessors": [accessor],
    })
    print("mfa: TOTP enforced on auth/userpass")


def default_repository() -> str:
    explicit = os.environ.get("OPENBAO_GITHUB_REPOSITORY")
    if explicit:
        return explicit.strip()
    try:
        url = subprocess.run(
            ["git", "config", "--get", "remote.origin.url"],
            capture_output=True, text=True, check=True,
            cwd=ROOT).stdout.strip()
    except (subprocess.CalledProcessError, FileNotFoundError):
        return ""
    if url.endswith(".git"):
        url = url[:-4]
    if url.startswith("git@"):
        _, _, path = url.partition(":")
        return path
    if "://" in url:
        return "/".join(url.split("://", 1)[1].split("/")[1:])
    return url


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--addr", default=os.environ.get("BAO_ADDR"))
    parser.add_argument("--resolve-ip", default=os.environ.get("OPENBAO_NODE_IP"))
    parser.add_argument("--token", default=os.environ.get("BAO_TOKEN"))
    parser.add_argument("--user", default=os.environ.get("OPENBAO_USER"),
                        help="human userpass login (also OPENBAO_USER)")
    parser.add_argument("--repository",
                        default=default_repository(),
                        help="GitHub owner/name for the OIDC role claim")
    parser.add_argument("--audience", default=os.environ.get("OPENBAO_AUDIENCE"),
                        help="GitHub OIDC audience; defaults to --addr")
    parser.add_argument("--station-repository",
                        default=os.environ.get("OPENBAO_STATION_REPOSITORY"),
                        help="GitHub owner/name of the station repository; "
                             "enables the deploy-station role and ci-station "
                             "policy (also OPENBAO_STATION_REPOSITORY)")
    parser.add_argument("--enforce-totp", action="store_true",
                        help="enforce TOTP for userpass (only after enrolment)")
    parser.add_argument("--check-policies", action="store_true",
                        help="only compare the live policies with this file; "
                             "exit 1 on a difference")
    args = parser.parse_args()
    if not args.addr or not args.token:
        sys.exit("--addr and BAO_TOKEN (or --token) are required")
    station_repository = (args.station_repository or "").strip() or None
    if args.check_policies:
        bao = Bao(args.addr, args.token, args.resolve_ip)
        sys.exit(0 if check_policies(bao, policies(station_repository)) else 1)
    if not args.user:
        sys.exit("--user (or OPENBAO_USER) is required for the human login")
    if not args.repository:
        sys.exit("cannot determine the GitHub repository; set "
                 "OPENBAO_GITHUB_REPOSITORY")

    audience = (args.audience or args.addr).rstrip("/")
    host = audience.split("://", 1)[-1].split("/", 1)[0].split(":", 1)[0]
    if not audience.startswith("https://") or host in ("127.0.0.1", "localhost"):
        sys.exit("--audience must be the public https URL of OpenBao "
                 "(set OPENBAO_AUDIENCE when --addr is a local forward)")
    bao = Bao(args.addr, args.token, args.resolve_ip)

    ensure_kv(bao)
    ensure_audit(bao)
    for name, policy in policies(station_repository).items():
        ensure_policy(bao, name, policy)
    ensure_userpass(bao, args.user)
    ensure_github(bao, audience, args.repository, station_repository)
    if not station_repository:
        print("station: no --station-repository, deploy-station role skipped")
    ensure_kubernetes(bao)
    ensure_secret(bao, "ci/test", {"probe": "ok-ci",
                                   "purpose": "policy probe, non-secret"})
    ensure_secret(bao, "k8s/test", {"probe": "ok-k8s",
                                    "purpose": "Kubernetes auth smoke test; non-secret"})
    ensure_totp(bao, args.enforce_totp)
    print("configuration complete")


if __name__ == "__main__":
    main()
