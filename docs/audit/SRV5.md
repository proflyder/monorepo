# SRV5. Secrets, access, Windows logon, push

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

## SRV5-06. The secrets-gateway manifest still mounts a state directory

- P3, workaround, size S
- Where: `projects/home/kubernetes/secrets-gateway/manifests/secrets-gateway.yaml`
- Problem: the service keeps no state on disk, but images built before that change need a writable `/state`, and manifests reach the cluster before new images.
- Fix: Once the new image is pinned, remove the `state` volume and its mount. The volume claim `secrets-gateway-state` is no longer in Git; delete it in the cluster by hand. S.
