---
name: crash-decode
description: >-
  Decoding a pulsar crash report (=== CRASH) into source lines through addr2line and pulsar.debug. Keywords: crash, SIGSEGV, backtrace, addr2line, pulsar.debug, symbolize, crash report, fp chain.
---

# Decoding a crash

The contract (non-PIE, absolute addresses, the `.debug` of the same build) is `docs/development.md`,
"Diagnostics". The report format is `satellite/crates/pulsar/src/crash.rs` (the header and the field
writes in the handler). Do not touch the station: read the report from the log.

## 1. Find the report

`=== CRASH` in `tools/station.sh <station> log N` (the daemon log) or `test-log N` (the test
instance's log), under `station-test`, read-only; or in `/tmp/pulsar.log`. The log rotates: an old
report may be in `/tmp/pulsar.log.1`.

## 2. Take the debug file of the same build

- Release: the workflow artifact with `satellite/build/<arch>/pulsar.debug` from the run that built
  the version `pulsar --version` shows (`gh run download <id>`).
- Locally: `satellite/build/<arch>/pulsar.debug` **of the same commit**.

## 3. Check

`nm pulsar.debug | grep ' T pulsar_crash_handler$'` must give an address = `handler=` from the
report. No match means a different build and decoding is pointless: find the right `.debug`.

## 4. Decode

`addr2line -f -C -e pulsar.debug <addresses>`, the addresses from the report lines (which fields
exist on which architecture is in the `crash.rs` header): `pc`, `lr` and, where present, the `fp:`
chain.

If the host `addr2line` does not recognize the architecture, use `llvm-addr2line` or
`<triple>-addr2line` with the same flags.

## 5. Result

A summary: the signal, `addr` (the faulting address), the function stack with `file:line`, the build
version. Edit code only if the user asks.
