---
name: router-admin
description: Reads and changes router and network gear settings through the admin web UI in a browser session the owner has logged in to. Use when a task needs port forwards, DHCP reservations, Wi-Fi, firewall or status on the router or other network devices. Not for host firewalls (nftables) or Cloudflare (use cloudflare).
---

# Router admin

Devices, roles and which forwards exist: [docs/NETWORK.md](../../../docs/NETWORK.md); open items
such as pending forwards: [docs/PENDING.md](../../../docs/PENDING.md). Addresses and users are only in
`secrets/NETWORK.md`; never write them into the repo, a skill or chat.

1. Ask the owner to log in to the admin UI in the shared browser. Never type or request the
   password; do not store cookies or sessions.
2. Through browser automation on that session, read the current state of the page you need and
   save nothing secret.
3. Show the owner the planned change (setting, old value, new value, impact such as a Wi-Fi
   drop or VPN reconnect) and wait for a yes.
4. Apply exactly that change. Nothing else on the page.
5. Verify: reload and read the value back, then test from the outside effect (port reachable,
   lease assigned, device online).
6. Update NETWORK.md or PENDING.md if a documented fact changed (anonymised, TEST-NET addresses).
7. Stop the browser session so the owner gets the keyboard back.
