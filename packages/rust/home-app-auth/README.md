# home-app-auth

Shared check of app tokens and their modules: the module catalogue,
`AccessSnapshot` (token sha256 and modules), `AccessCache`, and `AccessClient`
for services that read the snapshot from the scheduler
(`GET /v1/access/snapshot` with a service token).

## Code notes

- `AccessCache::new` is the scheduler's authoritative cache and never expires.
  `AccessCache::remote`/`default` is a consumer cache: fresh for
  `MAX_SNAPSHOT_AGE` (1 h) after the last successful refresh; after that every
  app request is rejected (fail-closed). An hour covers a long rollout or a pod
  or PVC move without breaking calls and control. The cost: a revoked token
  stays valid at consumers for up to an hour if the scheduler is down that whole
  time. With the scheduler up, a revocation arrives within 30 s.
- Each successful refresh replaces the snapshot whole, even with a lower
  revision: the scheduler is the source of truth (think DB restore from backup).
- `AccessClient` refreshes singleflight: concurrent requests with an unknown
  token wait for one refresh while the cache is fresh; on-demand refreshes run
  at most once a second. With a stale cache a request does not wait for
  another refresh: if one is in flight it gets `401` immediately.
- `Modules::parse` is strict (admin API returns `400`); `Modules::parse_lenient`
  ignores unknown ids (snapshot and seed log `warn`).
- `secrets` and `admin` are owner-only modules: `Module::owner_only` and
  `Principal::allows` refuse a non-owner even if the id is in their list.
  `Modules::all_but_admin` (the legacy «Мама» token) has no owner-only modules;
  the scheduler checks issuance.
- `AccessClient::fixed` is a network-free client for consumer tests.
- `snapshot_url` strips an optional `/home.v1.SchedulerService` suffix.
