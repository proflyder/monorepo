# DOC1. Documentation and shared packages

Status and order: [`AUDIT.md`](../AUDIT.md). Found on 2026-12-23 at `ec2d00fc` or `db64ffd4`; line numbers move, check them first.

## DOC1-04. The wake word guide builds Pulsar with the version `v0.6`, which the updater treats as unknown

- P2, docs, size S
- Where: `docs/WAKE-WORD.md:212`, `projects/station/pulsar/installer/src/deploy.rs:104`
- Problem: Since decision 60 `VERSION` holds only `major.minor`, but the guide passes that file as `pulsar_version`. The binary reports `v0.6`, `station-updater` cannot parse it and decides `install`, so a hand-installed test build is replaced by the latest release. The local build path of `pulsar-install` reads the same file and has the same result.
- Fix: Use `version.mjs` in the guide (or link to `RICARDO.md`) and in the installer build. S.
- Also reported as: STA3-07

## DOC1-13. The wake word guide refers to a section that does not exist

- P3, docs, size S
- Where: `docs/WAKE-WORD.md:12`
- Problem: "One model instead of the ensemble" is not a section of the guide. The other facts of this finding are corrected.
- Fix: Point to "What works and why", or add the section. S.
- Left open: `docs/WAKE-WORD.md` is edited in a separate change.
