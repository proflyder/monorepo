# STA3. Station UI, updates, deploy, tools

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

Paths starting with `P/` are under `projects/station/pulsar/`, paths starting with `G/` are under `projects/station/ble-gateway/crates/ble-gateway/src/`.

## STA3-12. Release documentation describes a pipeline that no longer exists

- P3, docs, size M
- Where: `P/RICARDO.md:214`, `P/AGENTS.md:109`, `P/README.md:604`, `P/README.md:656`, `P/docs/development.md:87`, `P/.agents/skills/release/SKILL.md:39`, `P/.agents/skills/crash-decode/SKILL.md:21`
- Problem: These files say a PR publishes `tree-<hash>`, a merge promotes that digest without building, and a `Station` approval deploys it. Under decisions 77 and 79 the merge builds and publishes, and `station-updater` installs without approval. `_station-deploy.yml` does not exist. `crash-decode` sends the reader to a release asset, but `.debug` files are workflow artifacts.
- Fix: Keep one description in `docs/OPERATIONS.md` and link to it from the others. M

## STA3-16. The HA update logic exists twice

- P3, dead-code, size M
- Where: `P/tools/ha_firmware_deploy.py`, `projects/home/kubernetes/station-updater/station_updater.py`
- Problem: `ha_firmware_deploy.py` (about 490 lines) implements the same HA install, wait and allow-list logic as `station_updater.py`. It is documented as the manual fallback, so every change to the update contract has to be made twice.
- Fix: Give `station_updater.py` a one-shot mode and delete the second implementation. M
- Open because: the one-shot mode belongs to the home cluster unit, and the fallback cannot be deleted before it exists.
