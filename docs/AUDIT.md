# Project audit

Open findings of the audit of the whole repository on 2026-12-23: 11 in
total, 0 P1, 2 P2, 9 P3. This file is the list;
the place, the problem and the fix of each finding are in `audit/<module>.md`.
Accepted work that is not a finding stays in [`PENDING.md`](PENDING.md).

- P1: data loss, an outage, or a function in use that does not work. P2: a wrong
  result in a rarer case, or a design that keeps producing bugs. P3: the rest.
- Size: S under an hour, M under a day, L more.
- The findings come from reading the code; a few were reproduced. All P1 and a
  sample of P2 were checked a second time. Items whose cause is not proven carry
  an Evidence line. Confirm a finding against the current code before fixing it.
- Security findings are not listed here.
- Close a finding in the PR that fixes it: delete its line here and its section
  in `audit/`. Delete a module file when it is empty. If a finding turns out to
  be wrong, delete it the same way and say why in the PR.

## Modules

| File | Module | P1 | P2 | P3 |
|---|---|---:|---:|---:|
| [SRV2](audit/SRV2.md) | Scheduler and executors | 0 | 0 | 1 |
| [CI1](audit/CI1.md) | CI, build and platform | 0 | 1 | 1 |
| [AND3](audit/AND3.md) | Android: alarms, control | 0 | 0 | 1 |
| [AND5](audit/AND5.md) | Android: app, music, calls, push | 0 | 0 | 1 |
| [STA2](audit/STA2.md) | Station protocols and radio | 0 | 0 | 1 |
| [STA3](audit/STA3.md) | Station UI, updates, deploy, tools | 0 | 0 | 1 |
| [APP1](audit/APP1.md) | Bulb | 0 | 0 | 1 |
| [APP2](audit/APP2.md) | code-index, bb plugins, currency bot | 0 | 1 | 0 |
| [STA4](audit/STA4.md) | Station controller | 0 | 0 | 2 |

## P2

### CI, build and platform (CI1, P2)

- [ ] CI1-04 (bug, S): The Pulsar publish script cannot replace a version tag

### code-index, bb plugins, currency bot (APP2, P2)

- [ ] APP2-06 (design, S): Nobody is told when the currency bot stops getting rates

## P3

### Scheduler and executors (SRV2, P3)

- [ ] SRV2-12 (bug, M): Recurring times are converted with a fixed January offset

### CI, build and platform (CI1, P3)

- [ ] CI1-24 (docs, S): An error text in `resolve.sh` still describes image promotion

### Android: alarms, control (AND3, P3)

- [ ] AND3-19 (workaround, M): Default favourites are chosen by the names of the owner's scenarios

### Android: app, music, calls, push (AND5, P3)

- [ ] AND5-21 (workaround, S): One-off data cleanups still run on every start

### Station protocols and radio (STA2, P3)

- [ ] STA2-10 (dead-code, S): Three golden files of `pulsar-esphome` are read by nothing

### Station UI, updates, deploy, tools (STA3, P3)

- [ ] STA3-16 (dead-code, M): The HA update logic exists twice

### Bulb (APP1, P3)

- [ ] APP1-15 (tests, M): Three Bazel tests never run in CI, and GPU tests pass without testing anything

### Station controller (STA4, P3)

- [ ] STA4-08 (bug, S): A paused HA timer can stay on the clock after a missed event
- [ ] STA4-13 (design, S): A refused resume stays silent, and any end of a Sendspin stream counts as a pause
