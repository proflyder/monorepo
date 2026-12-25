# phone-push (home deployment)

FCM delivery to the owner's phone (find my phone, notifications). Flux
(`Kustomization/app-phone-push`, image `PHONE_PUSH_IMAGE` from pins). One
stateless Deployment in `home-assistant`, ClusterIP `:8095`, not published
outside. Callers: `mcp-gateway` (find, notifications), `secrets-gateway` (audit
pushes) and the scheduler (silent sync pushes on entity changes,
`POST /v1/push/sync`).

## Owner setup (once)

1. **FCM service account.** In the Firebase GCP project (the same one as
   `google-services.json`) create a service account, e.g. `phone-push-fcm`,
   with a role that has `cloudmessaging.messages.create`: either the built-in
   **Firebase Cloud Messaging API Admin**
   (`roles/firebasecloudmessaging.admin`) or a custom role with exactly
   `cloudmessaging.messages.create` (plus `cloudmessaging.messages.send` if
   policy requires it). `firebase.admin` and `owner` are not needed.
2. Put the account's **JSON key** into OpenBao at
   `secret/k8s/home-assistant/phone-push`, field `service_account_json` (the
   whole JSON as one string). Never print it or put it in Git. ESO renders
   Secret `phone-push` (the service token from `scheduler-auth`,
   `service_account_json` from this path). Write with GET, merge, POST with
   `options.cas` (`docs/SECRETS.md`).
3. Enable the **Firebase Cloud Messaging API** in the same project (usually
   already on).
4. Nothing goes into the phone's Remote Config: the app registers its FCM
   token at the already configured scheduler address with the same bearer
   token.

## Checks after merge

```bash
mise run kubectl -- -n home-assistant get deploy phone-push
mise run kubectl -- -n home-assistant logs deploy/phone-push --tail=50
mise run kubectl -- -n home-assistant port-forward svc/phone-push 8095:8095
```

The port-forward gives access to the device registry; do not print tokens.

Voice check: «<wake word>, где телефон?» ("where is my phone?"). The speaker
answers «Звоню на телефон» ("calling the phone"), the phone rings like an
alarm and stops on its «Нашёл» ("found it") button or after a minute. Without
a phone, from inside the cluster with the service token
`scheduler-auth#service_token` (no fallback to the legacy `#token`):

```bash
curl -fsS -X POST "$PHONE_PUSH_URL/v1/push/find" \
  -H "Authorization: Bearer $TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{"reason":"check"}'
```

Expected `{"sent":1,"failed":0,"unregistered":0,"devices":1}`. `sent: 0,
devices: 0` means the phone has not registered yet: open the app's notifications and find-phone
screen and refresh the registration.

## Sync pushes

`POST /v1/push/sync` with `{"entity","op","id","originDeviceId"}` sends a
data-only FCM message without a notification: `{type:"sync", entity, op, id}`.
`entity` is `alarms|reminders|timers|scenarios|notifications|access`, `op` is
`upsert|delete`. The entity content never goes into the push; the app fetches
it. Optional `targetDeviceId` addresses exactly one phone (the scheduler uses
it to update a notification history for its owner); if it equals
`originDeviceId`, nothing is sent. The `originDeviceId` device (the
`Home-Device-Id` header of the original scheduler request) never gets the
push. The scheduler calls the endpoint after its mutations and engine ticks
when `SCHEDULER_PUSH_URL` is set, with the same `scheduler-auth` service
token. Notification history is written to the scheduler after each delivery
(egress `phone-push` to `scheduler:8098` is allowed), so the service has no
storage of its own.

## Secrets and network

- `secret/k8s/home-assistant/scheduler-auth#service_token` to `phone-push`
  (the same service token mcp-gateway and the scheduler present).
- `secret/k8s/home-assistant/phone-push#service_account_json` to
  `phone-push#service_account_json` (FCM).
- `secret/k8s/agent-hub/relay-push#token` to Secret `phone-push-agent-signal`:
  the bearer of the agent hub relay. The pod starts without it and the signal
  route stays off. After writing or changing the value, refresh the
  ExternalSecret and restart the Deployment. **Write the value before the first
  rollout:** `app-phone-push` has `wait: true`, so an ExternalSecret without its
  source keeps the Kustomization not ready although the pod is healthy.
- The rule that admits the relay is in `../agent-hub/manifests`.
- NetworkPolicy: ingress only from `mcp-gateway`, the scheduler,
  `secrets-gateway` (audit pushes) and kubelet; egress to scheduler `:8098`,
  CoreDNS `:53`, HTTPS `:443` (OAuth/FCM).
- Rollback: `../flux/README.md`; the service has no state.
