# home / Cloudflare heartbeat

Deployment wrapper for `solutions/heartbeat`, the home's external dead man's
switch (Cloudflare Worker + KV, Cron Trigger `*/5 * * * *`). The Worker is
project-agnostic; this directory holds only private config and deployment.

## Deploy

```bash
mise run admin:heartbeat
mise run admin:heartbeat -- --secrets
```

Pass `--secrets` once, or when rotating Worker secrets. fnox (profile
`heartbeat`) materialises two env files from OpenBao `secret/infra/cloudflare`
(`workers/heartbeat_env`, `workers/cloudflare_workers_env`); path map in
`docs/SECRETS.md`. Env keys: `CLOUDFLARE_ACCOUNT_ID`, `CLOUDFLARE_API_TOKEN`
(Workers Scripts and KV of the account only), `KV_NAMESPACE_ID`,
`PING_TOKEN`, `TELEGRAM_BOT_TOKEN`, `TELEGRAM_CHAT_ID`; optional
`WORKER_NAME`, `GRACE_SECONDS`, `REMIND_SECONDS`, `SITE_NAME`.

`wrangler.toml.example` is the template; `wrangler.generated.toml` is rendered
from env and deleted after the run. `deploy.sh` pins the exact Wrangler
version. Worker secrets go only through stdin.

Alertmanager pings the Worker. The URL and the same `PING_TOKEN` live in
`secret/k8s/monitoring/heartbeat` (`url`, `token`); after a change,
force-sync the ExternalSecret `alertmanager-telegram` in `monitoring`.

## Checks

```bash
node --test solutions/heartbeat/src/*.test.js
bash -n projects/home/cloudflare/heartbeat/deploy.sh
```

After a deploy, `GET /health` returns `ok` and `POST /ping` without a token
returns `401`.
