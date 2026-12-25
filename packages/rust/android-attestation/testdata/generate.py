#!/usr/bin/env python3
from __future__ import annotations

import pathlib
import subprocess
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
CHALLENGE = b"test-attestation-nonce"
BINARY_CHALLENGE = b"\x42" * 32
ATTESTATION_OID = "1.3.6.1.4.1.11129.2.1.17"
VALID = ("20260101000000Z", "20360101000000Z")
PAST = ("20100101000000Z", "20200101000000Z")

BOOT_VERIFIED, BOOT_UNVERIFIED = 0, 2
TEE = 1
NO_AUTH_REQUIRED, USER_AUTH_TYPE, AUTH_TIMEOUT = 503, 504, 505
ORIGIN, ROOT_OF_TRUST, APPLICATION_ID = 702, 704, 709
PACKAGE, SIGNING_CERTIFICATE = b"org.example.app", b"\x07" * 32
GENERATED, IMPORTED = 0, 2
BIOMETRIC, BIOMETRIC_OR_PASSWORD = 2, 3


def der(tag: bytes, body: bytes) -> bytes:
    size = len(body)
    if size < 128:
        return tag + bytes([size]) + body
    length = size.to_bytes((size.bit_length() + 7) // 8, "big")
    return tag + bytes([0x80 | len(length)]) + length + body


def integer(value: int) -> bytes:
    return der(b"\x02", bytes([value]))


def enumerated(value: int) -> bytes:
    return der(b"\x0a", bytes([value]))


def octets(value: bytes) -> bytes:
    return der(b"\x04", value)


def sequence(*items: bytes) -> bytes:
    return der(b"\x30", b"".join(items))


def tagged(number: int, body: bytes) -> bytes:
    return der(bytes([0xBF, 0x80 | number >> 7, number & 0x7F]), body)


def root_of_trust(state: int = BOOT_VERIFIED, locked: bool = True) -> bytes:
    return tagged(ROOT_OF_TRUST, sequence(
        octets(b"B" * 32), der(b"\x01", b"\xff" if locked else b"\x00"),
        enumerated(state), octets(bytes(range(32)))))


def application(package: bytes = PACKAGE, certificate: bytes = SIGNING_CERTIFICATE) -> bytes:
    packages = der(b"\x31", sequence(octets(package), integer(1)))
    return tagged(APPLICATION_ID, octets(sequence(packages, der(b"\x31", octets(certificate)))))


def key_description(*, level: int = TEE, keymint: int = TEE, user_auth: int | None = BIOMETRIC_OR_PASSWORD,
                    timeout: int | None = None, no_auth: bool = False, origin: int = GENERATED,
                    trust: bytes | None = None, challenge: bytes = CHALLENGE,
                    software: bytes = b"") -> bytes:
    enforced = []
    if no_auth:
        enforced.append(tagged(NO_AUTH_REQUIRED, b"\x05\x00"))
    if user_auth is not None:
        enforced.append(tagged(USER_AUTH_TYPE, integer(user_auth)))
    if timeout is not None:
        enforced.append(tagged(AUTH_TIMEOUT, integer(timeout)))
    enforced.append(tagged(ORIGIN, integer(origin)))
    enforced.append(root_of_trust() if trust is None else trust)
    return sequence(integer(3), enumerated(level), integer(4), enumerated(keymint),
                    octets(challenge), octets(b""), sequence(software), sequence(*enforced))


class Authority:
    def __init__(self, work: pathlib.Path) -> None:
        self.work = work

    def openssl(self, *args: str) -> None:
        subprocess.run(["openssl", *args], check=True, capture_output=True, cwd=self.work)

    def key(self, name: str) -> pathlib.Path:
        path = self.work / f"{name}.key"
        committed = HERE / f"{name}-key.der"
        if committed.exists():
            self.openssl("pkey", "-inform", "DER", "-in", str(committed), "-out", str(path))
        elif not path.exists():
            self.openssl("genpkey", "-algorithm", "EC", "-pkeyopt",
                         "ec_paramgen_curve:P-256", "-out", str(path))
        return path

    def issue(self, name: str, issuer: str, subject: str, *, ca: bool = False,
              key: str | None = None, dates: tuple[str, str] = VALID,
              attestation: bytes | None = None) -> None:
        extensions = [f"basicConstraints=critical,{'CA:TRUE' if ca else 'CA:FALSE'}",
                      f"keyUsage=critical,{'keyCertSign,cRLSign' if ca else 'digitalSignature'}"]
        if attestation is not None:
            extensions.append(f"{ATTESTATION_OID}=DER:{attestation.hex(':')}")
        config = self.work / f"{name}.cnf"
        config.write_text("[ext]\n" + "\n".join(extensions) + "\n")
        request = self.work / f"{name}.csr"
        self.openssl("req", "-new", "-key", str(self.key(key or name)),
                     "-subj", f"/CN={subject}", "-out", str(request))
        signer = (["-key", str(self.key(name))] if issuer == name else
                  ["-CA", str(HERE / f"{issuer}.pem"), "-CAkey", str(self.key(issuer))])
        self.openssl("x509", "-req", "-in", str(request), *signer, "-sha256",
                     "-not_before", dates[0], "-not_after", dates[1],
                     "-extfile", str(config), "-extensions", "ext",
                     "-out", str(HERE / f"{name}.pem"))


def generate(ca: Authority) -> None:
    ca.issue("root", "root", "Test Attestation Root", ca=True)
    ca.issue("inter", "root", "Test Attestation CA", ca=True)
    ca.issue("inter-no-ca", "root", "No CA Intermediate")
    good = key_description()
    leaves = {
        "leaf1": good,
        "leaf2": good,
        "leaf-software": key_description(level=0, keymint=0),
        "leaf-software-keymint": key_description(keymint=0),
        "leaf-level9": key_description(level=9),
        "leaf-unverified": key_description(trust=root_of_trust(state=BOOT_UNVERIFIED)),
        "leaf-unlocked": key_description(trust=root_of_trust(locked=False)),
        "leaf-no-rot": key_description(trust=b""),
        "leaf-no-user-auth": key_description(user_auth=None),
        "leaf-biometric": key_description(user_auth=BIOMETRIC),
        "leaf-biometric-timeout": key_description(user_auth=BIOMETRIC, timeout=30),
        "leaf-binary-channel": key_description(user_auth=None, no_auth=True,
                                            challenge=BINARY_CHALLENGE, software=application()),
        "leaf-binary-approval": key_description(user_auth=BIOMETRIC, challenge=BINARY_CHALLENGE,
                                             software=application()),
        "leaf-binary-other-app": key_description(user_auth=None, no_auth=True,
                                              challenge=BINARY_CHALLENGE,
                                              software=application(package=b"org.example.other")),
        "leaf-binary-other-signer": key_description(user_auth=None, no_auth=True,
                                                 challenge=BINARY_CHALLENGE,
                                                 software=application(certificate=b"\x08" * 32)),
        "leaf-binary-no-app": key_description(user_auth=None, no_auth=True,
                                           challenge=BINARY_CHALLENGE),
        "leaf-binary-software": key_description(level=0, keymint=0, user_auth=None,
                                             challenge=BINARY_CHALLENGE, software=application()),
        "leaf-auth-not-required": key_description(no_auth=True),
        "leaf-imported": key_description(origin=IMPORTED),
        "leaf-malformed": b"\x00",
    }
    for name, attestation in leaves.items():
        ca.issue(name, "inter", name, attestation=attestation)
    ca.issue("leaf-expired", "inter", "leaf-expired", dates=PAST, attestation=good)
    ca.issue("leaf-no-ca", "inter-no-ca", "leaf-no-ca", attestation=good)

    ca.issue("long-root", "long-root", "Long Attestation Root", ca=True)
    issuer = "long-root"
    for number in range(1, 5):
        name = f"long-inter-{number}"
        ca.issue(name, issuer, f"Long Attestation CA {number}", ca=True)
        issuer = name
    ca.issue("long-inter-2-expired", "long-inter-1", "Long Attestation CA 2", ca=True,
             key="long-inter-2", dates=PAST)
    ca.issue("long-leaf", "long-inter-4", "long-leaf", attestation=good)

    ca.issue("stale-root", "stale-root", "Stale Attestation Root", ca=True, dates=PAST)
    ca.issue("stale-inter", "stale-root", "Stale Attestation CA", ca=True)
    ca.issue("stale-leaf", "stale-inter", "stale-leaf", attestation=good)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as directory:
        generate(Authority(pathlib.Path(directory)))
