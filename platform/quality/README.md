# Repository checks

Shared syntax and security checks, the publication audit, the no-comments rule
(`no_comments.mjs`) and the `mise run test` / `mise run coverage` aggregators.
Component tests live next to their code, E2E inside projects. Commands and
rules: [TESTING.md](../../docs/TESTING.md).

- `run-tests.sh` orchestrates the hermetic suites; live E2E is not included.
- `audit_repository.mjs` is read-only and prints paths and lines, never the
  matched values. pre-push runs it too.
- `test_static.py` runs syntax/security gates and `kustomize build` over the
  Flux directories. Every namespaced resource in
  `projects/home/kubernetes/*/manifests` without `targetNamespace` must set
  `metadata.namespace`; fixtures are in `testdata/kustomize/`.
- `coverage.sh` rebuilds `reports/TEST-COVERAGE.md` (not in Git).
- Checks here and in `platform/ci/` are Node ESM without npm (`mise run test:ci`).
