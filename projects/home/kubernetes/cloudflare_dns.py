#!/usr/bin/env python3
from __future__ import annotations

import argparse
import json
import sys
import urllib.error
import urllib.request

BASE = "https://api.cloudflare.com/client/v4"


def read_token(path: str) -> str:
    with open(path, encoding="utf-8") as handle:
        for line in handle:
            line = line.strip()
            if line.startswith("CLOUDFLARE_API_TOKEN="):
                token = line.split("=", 1)[1].strip().strip('"').strip("'")
                if token:
                    return token
    raise SystemExit(f"CLOUDFLARE_API_TOKEN is missing in {path}")


class Cloudflare:
    def __init__(self, token: str):
        self.token = token

    def call(self, method: str, path: str, body: dict | None = None) -> dict:
        data = json.dumps(body).encode() if body is not None else None
        request = urllib.request.Request(
            BASE + path, data=data, method=method,
            headers={"Authorization": "Bearer " + self.token,
                     "Content-Type": "application/json"})
        try:
            with urllib.request.urlopen(request, timeout=20) as response:
                return json.load(response)
        except urllib.error.HTTPError as error:
            raise SystemExit("Cloudflare API %s %s failed: %s" % (
                method, path, error.read().decode(errors="replace")))


def ensure_a_record(api: Cloudflare, name: str, address: str) -> str:
    zones = api.call("GET", "/zones?per_page=50")["result"]
    matches = [zone for zone in zones
               if name == zone["name"] or name.endswith("." + zone["name"])]
    if not matches:
        raise SystemExit(f"no Cloudflare zone contains {name}")
    zone = max(matches, key=lambda entry: len(entry["name"]))
    records = api.call(
        "GET", "/zones/%s/dns_records?type=A&name=%s" % (zone["id"], name))["result"]
    body = {"type": "A", "name": name, "content": address, "ttl": 1, "proxied": False}
    if records:
        record = records[0]
        if record["content"] == address and record.get("proxied") is False:
            return "DNS A %s -> %s already set (DNS only)" % (name, address)
        api.call("PUT", "/zones/%s/dns_records/%s" % (zone["id"], record["id"]), body)
        return "DNS A %s -> %s updated (DNS only)" % (name, address)
    api.call("POST", "/zones/%s/dns_records" % zone["id"], body)
    return "DNS A %s -> %s created (DNS only)" % (name, address)


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(
        description="Create or update a DNS-only A record in Cloudflare.")
    parser.add_argument("token_file", help="file with a CLOUDFLARE_API_TOKEN= line")
    parser.add_argument("name", help="full host name of the record")
    parser.add_argument("address", help="IPv4 address")
    args = parser.parse_args(argv)
    print(ensure_a_record(Cloudflare(read_token(args.token_file)), args.name, args.address))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
