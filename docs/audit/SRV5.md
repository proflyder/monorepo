# SRV5. Secrets, access, Windows logon, push

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

## SRV5-06. The secrets-gateway manifest still mounts a state directory

- P3, workaround, size S
- Where: `projects/home/kubernetes/secrets-gateway/manifests/secrets-gateway.yaml`
- Problem: the service keeps no state on disk, but images built before that change need a writable `/state`, and manifests reach the cluster before new images.
- Fix: Once the new image is pinned, remove the `state` volume and its mount. The volume claim `secrets-gateway-state` is no longer in Git; delete it in the cluster by hand. S.

## SRV5-16. Two services keep their own health check client

- P3, design, size S
- Where: `solutions/mcp-gateway/crates/mcp-gateway/src/health.rs`, `solutions/currency-bot/crates/currency-bot/src/health.rs`
- Problem: the shared client is `home_http::healthcheck`; these two still have a copy.
- Fix: Call the shared one. S.
