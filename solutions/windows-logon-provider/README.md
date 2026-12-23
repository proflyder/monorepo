# Windows logon provider (Home Komp Logon)

A reusable Credential Provider for Windows 11. It shows one tile, «Home —
Автовход» ("Home — auto logon", a UI string), and acts with the configured
account **only** when `wakegrant` has issued a one-time grant of the matching
purpose (contract `packages/contracts/wakegrant/PROTOCOL.md`):

- `logon`: logon after a cold boot (Wake-on-LAN);
- `unlock`: unlocking a running, locked PC.

Grants of the two purposes are stored, requested and MAC-checked separately: a
`logon` grant never unlocks a session, an `unlock` grant is never used to log
on.

- A PC powered off by its button has no grant, so no tile; the normal PIN
  logon works as before.
- Any error (no config, no secret, no network, bad MAC, `Disabled` set) means
  no tile, no dialogs, no hangs.
- A grant is spent on one attempt: after serialization the tile disappears and
  the background thread stops (in `unlock` mode, until the provider stops or
  the next lock).

The project supplies the service URL, machine name and account at install;
the solution holds none of them. The home install for the PC "komp":
`projects/home/windows-pc/README.md`.

## How it works

1. LogonUI creates the provider and calls `SetUsageScenario`. `CPUS_LOGON` and
   `CPUS_UNLOCK_WORKSTATION` are supported, the rest get `E_NOTIMPL`. Windows
   11 also calls `CPUS_LOGON` after `LockWorkStation`, so the scenario is not
   enough: before the thread starts, the pure function
   `gate::decide_mode(scenario, has_session, uptime, wts_query_ok)` picks the
   mode.
   - **User session.** `WTSEnumerateSessionsW` +
     `WTSQuerySessionInformationW` look for any session of the configured
     account in any state (Active, Disconnected, ...); session 0 and empty
     names are ignored. Only the user name is compared, case-insensitively:
     the WTS domain (NetBIOS, full name, Microsoft account) may differ from the
     configured one, and a needless refusal is safer than a needless logon. A
     session means `unlock` mode regardless of uptime. No session and uptime
     under 10 minutes means `logon`.
   - **Refusal.** `CPUS_UNLOCK_WORKSTATION` without the configured user's
     session, a failed WTS call, unreadable config or `Disabled` gives `off`:
     no tile, no thread, no network, `GetCredentialCount` = 0. The log says
     `scenario cpus=logon mode=off reason=...`.
2. The provider starts **one** background thread (`CreateThread`, not the UI
   thread). It reads config and secret, then loops
   `POST /v1/challenge` → `POST /v1/claim`.
   - **logon:** `"purpose":"logon"`, polls every 2 s without `waitSeconds`,
     budget 90 s from provider load.
   - **unlock:** `"purpose":"unlock"` and `"waitSeconds":25` (long-poll), no
     budget: the loop lives until the provider stops. A server `denied` starts
     the next round at once; the long-poll is the pause. A round shorter than
     2 s (the server did not hold the long-poll) is padded to 2 s so the thread
     does not spin on instant `denied`. Network errors, `429` or `5xx` back
     off 5/10/20/30 s (saturating at 30). Any other status stops the loop
     (fail closed).
   WinHTTP timeouts are 2/2/4/4 s; the unlock claim has a 35 s receive timeout
   (above `waitSeconds`). `WINHTTP_ACCESS_TYPE_NO_PROXY`, no redirects, no
   cookies. For `https://` the minimum is TLS 1.2
   (`WINHTTP_OPTION_SECURE_PROTOCOLS`, TLS 1.2 | 1.3) with system certificate
   checks and no pinning; plain `http://` on the LAN is allowed.
3. The `/v1/claim` answer is checked by HMAC with its own nonce, `granted` and
   **purpose**. Only `granted:true` with a valid MAC of the right purpose arms
   the tile and calls `CredentialsChanged` once. A MAC for another purpose is
   rejected.
4. Stopping: `UnAdvise`, a scenario change and serialization bump
   `cancel_generation`; the thread checks it before and after each request.
   The unlock claim runs on a separate short-lived thread with the module
   pinned: the worker stops waiting for the long-poll within about 100 ms, and
   the request itself is bounded by the receive timeout. Closing a WinHTTP
   handle of a synchronous request from another thread is a documented race,
   so the request just runs out and cannot arm anything.
5. `GetCredentialCount` returns `1`, default `0`, `autoLogonWithDefault =
   TRUE`; LogonUI calls `GetSerialization` at once.
6. `GetSerialization` decrypts the DPAPI blob at that moment, builds
   `KERB_INTERACTIVE_UNLOCK_LOGON` (`.\<user>`; `KERB_WORKSTATION_UNLOCK_LOGON`
   for `CPUS_UNLOCK_WORKSTATION`), calls `CredProtect` if needed, wipes the
   password with `SecureZeroMemory` and returns
   `CPGSR_RETURN_CREDENTIAL_FINISHED`.
7. A failed `ReportResult` increments `FailCount`; the third sets
   `Disabled=1`, and the provider does nothing (no network, no tile) until
   reinstalled. Same in both modes.

The provider CLSID is fixed: `{9459CCEA-4CCC-4435-89BF-E0E132E0C27F}`.
Changing it means editing every script and the test.

## Configuration

Registry `HKLM\SOFTWARE\Home\KompLogon` (x64): `ServiceUrl`
(`http://host:port[/path]` of wakegrant), `Machine` (`^[a-z0-9-]{1,32}$`),
`UserName`, `Domain` (`.` for a local account), `Disabled` (DWORD, `1`
disables), `FailCount` (DWORD, set by the provider). `Disabled` is read before
everything else, so `1` switches the provider off even if the other values
are broken; a missing `Disabled`/`FailCount` does not.

The secret `C:\ProgramData\Home\KompLogon\secret.bin` is machine-scope DPAPI
(`CRYPTPROTECT_LOCAL_MACHINE`) with the fixed entropy `home-komp-logon-v1`.
Decrypted it is `{"version":1,"password":"…","key":"<base64 32 bytes>"}`.
Directory and file: full access for System and Administrators, nobody else.

## Build (macOS/Linux, no Visual Studio)

`rules_rust` builds `x86_64-pc-windows-gnu` and links with the hermetic zig
0.14.1 `cc_toolchain` from `MODULE.bazel` (mingw-w64/UCRT, static CRT). No
Windows SDK, Visual Studio or separate mingw is needed; Bazelisk comes from
`mise install` (or set `BAZELISK`).

```bash
solutions/windows-logon-provider/build.sh
solutions/windows-logon-provider/run-tests.sh
```

`build.sh` builds `//solutions/windows-logon-provider/crates/provider:provider`
for `//platform/bazel/windows:x86_64_windows`, writes `out/HomeKompLogon.dll`
and `out/cp-selftest.exe`, and makes the PE reproducible (zero TimeDateStamp).
`pe_artifacts.py` then checks that the DLL exports exactly `DllGetClassObject`
and `DllCanUnloadNow` and imports only system libraries (KERNEL32, ntdll,
advapi32, combase, oleaut32, rpcrt4, crypt32, secur32, shlwapi, userenv,
winhttp, ws2_32, wtsapi32, bcryptprimitives and api-ms-win-*). This needs no
Windows toolchain on the host.

`run-tests.sh` runs `bazel test //solutions/windows-logon-provider/...`: the
portable protocol vectors and the safe provider core on the host, plus
rustfmt/clippy for host and Windows targets (the aspect switches to the
Windows platform, so real `#[cfg(windows)]` code is checked).

`out/cp-selftest.exe` loads the provider by CLSID (or from the DLL next to
it if not registered yet) and prints the number of fields and tiles. It starts
and immediately stops the background thread, so use it only when no grant is
expected.

### Win32 bindings

The portable layer uses the standard stack (decision 40): `serde`/`serde_json`
with `deny_unknown_fields`, `base64`, `thiserror`, `http::Uri` and
`home-secret` (zeroizing password, redacted `Debug`).

`crates/*/src/bindings.rs` are generated by `windows-bindgen 0.63.0` from the
`crates/*/bindings.txt` filters (`--no-comment --implement`), so Win32 needs
only `windows-core` and `windows-link`, not the `windows` crate. Generation is
not part of the build. After changing a filter run
`solutions/windows-logon-provider/regen-bindings.sh`: it builds the pinned
bindgen in a temporary cargo project, rewrites both `bindings.rs` and runs
`rustfmt`. Commit them with the filters.

## Publishing and installing from GHCR

CI computes the version: `VERSION` holds major.minor, the patch is the unit's
commit count (`platform/ci/version.mjs`, decision 60). Any change to the
provider paths, the shared `Cargo.lock`/`Cargo.toml`/`crate-universe.lock`,
used `packages/rust/*` crates or the Windows/zig toolchains runs PR unit
`logon-provider`: DLL and `cp-selftest` build, `run-tests.sh`,
`pe_artifacts.py` and `SHA256SUMS`. On push to `develop` job `native` of
`deploy-home` rebuilds and publishes tags `<version>` and `sha-<12>` with
provenance. Every merged change of the unit is a release:

```text
ghcr.io/proflyder/windows-logon-provider:<version>
ghcr.io/proflyder/windows-logon-provider:sha-<12 hex of the commit>
```

Artifact type `application/vnd.<owner>.windows-logon-provider.v1`; files
`HomeKompLogon.dll`, `cp-selftest.exe`, `SHA256SUMS`. A `<version>` tag is
content-immutable: republishing with the same `SHA256SUMS` is a no-op, with a
different one an error. With `--tag` (the pull request build)
`publish-oci.sh` publishes that single tag and no release tags; it pushes from
the artifact directory so the layer names have no path. Provenance attestations cover the artifact digest
(`push-to-registry`) and the DLL file.

The operator fetches by version or (preferred) digest; `oras` and an
authenticated `gh` come from `mise install`:

```bash
solutions/windows-logon-provider/fetch.sh <version>
solutions/windows-logon-provider/fetch.sh sha256:<digest>
```

`fetch.sh` runs `oras pull` into a temp directory, checks `SHA256SUMS` and
provenance with `gh attestation verify ... --owner <owner>` (owner from the
package name). Any mismatch, missing tool or failed attestation exits
non-zero. It prints the resolved digest and keeps the directory.

The first publish creates the GHCR package. If it is private (usual for a new
package), make it public once in the GitHub UI (owner profile, Packages,
`windows-logon-provider`, Package settings, Change visibility); anonymous
`oras pull` then works.

Install from an elevated PowerShell (`out` is the unpacked artifact). The
password is asked interactively; the key goes in as one line on stdin:

```powershell
cd solutions\windows-logon-provider
powershell -NoProfile -ExecutionPolicy Bypass -File install.ps1 `
    -ServiceUrl 'http://192.0.2.10:8080' `
    -Machine '<machine>' -UserName '<user>'
'BASE64KEY' | powershell -NoProfile -ExecutionPolicy Bypass -File set-secret.ps1
powershell -NoProfile -ExecutionPolicy Bypass -File status.ps1
```

`install.ps1` requires `-ServiceUrl`, `-Machine` and `-UserName`. It copies the
DLL to `C:\Program Files\Home\KompLogon\`, sets ACLs (write for
System/Administrators, read/execute for Users), writes the config, registers
`HKLM\SOFTWARE\Classes\CLSID\{…}\InprocServer32` (`ThreadingModel =
Apartment`, the machine part of `HKCR`) and the key under
`HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Authentication\Credential Providers\{…}`.
It does not touch other providers or filters.

`uninstall.ps1` removes the registrations at once, without a reboot; logs
stay.

## Updates

New releases apply at the next boot; LogonUI holds the DLL, so there is no hot
swap. `bulb-engine` with `[update] logon_provider = true` (user) drops a
verified `HomeKompLogon.dll` and `staged.json` (`version`, `sha256`) into
`C:\ProgramData\Home\KompLogon\staged` (Users have Modify only there). The
SYSTEM task only reads that directory.
`install.ps1` registers the task `HomeKompLogonApplyStaged` (SYSTEM,
`AtStartup` with a 2-minute delay) that runs `apply-staged.ps1`. After a failure
the script itself tries again up to 6 times, 10 minutes apart:

0. The directory and both files must not be links. They are copied to
   `C:\ProgramData\Home\KompLogon\apply`, which only SYSTEM and administrators
   can open, and every later step uses those copies. If `installed.json` and the
   installed DLL already match the staged release, the task stops here.
1. The tag in `staged.json` must be `X.Y.Z`.
2. If `installed.json` next to the DLL has a higher version, it is a
   downgrade: it is logged and the DLL stays.
3. It waits up to 15 minutes for GHCR (the network comes up late after boot).
4. It rereads `SHA256SUMS` of that tag from GHCR over HTTPS and checks the
   blob digest against the manifest; the staged DLL must match both it and
   `staged.json`, so a file planted by the user fails.
5. Provenance: `bulb-engine.exe verify-release <dll> --name HomeKompLogon.dll`
   from the install directory (`install.ps1` copies the exe there from
   `-EnginePath`, default `%LOCALAPPDATA%\Programs\Bulb`; only SYSTEM and
   administrators can write there). It checks the Sigstore signature,
   certificate and statement (see the `bulb-engine` README). No exe or a
   non-zero exit cancels the install. The exe copy is refreshed only by
   rerunning `install.ps1`, so machines installed before this check refuse
   until then.
6. The current DLL is renamed to `.old` (Windows allows renaming a loaded
   module), the new one copied and its hash checked; on error the copy is
   deleted and the old one, if there was one, comes back. The version goes to `installed.json`.
7. The `apply` directory is deleted; the staged files stay until `bulb-engine`
   replaces them with the next release. Log in
   `C:\ProgramData\Home\KompLogon\update.log`.

`install.ps1` copies `apply-staged.ps1` too, so a change to the script reaches a
PC only when `install.ps1` is run again.

Manually: `bulb-engine update`, then reboot, or as administrator
`Start-ScheduledTask HomeKompLogonApplyStaged` and sign out.

## Log

`C:\ProgramData\Home\KompLogon\logon.log`, append-only, rotated at 256 KiB to
`logon.log.1` (one generation):

```
2026-11-03T21:44:12.128Z pid=912 tid=913 scenario cpus=logon mode=logon
2026-11-03T21:44:12.130Z pid=912 tid=1204 worker phase=start mode=logon budget_ms=90000
2026-11-03T21:44:12.400Z pid=912 tid=1204 grant result=granted purpose=logon grant_id=… ms=41 elapsed_ms=270
2026-11-03T21:44:12.401Z pid=912 tid=1204 armed ok=1
2026-11-03T21:44:12.520Z pid=912 tid=913 serialization elapsed_ms=3
2026-11-03T21:44:13.900Z pid=912 tid=913 report_result status=0x0
```

Events go through `tracing`, but the provider layer renders the line into a
Win32 writer: the format, rotation and no stderr are part of the LogonUI
contract. In `unlock` mode `denied` is not logged (thousands per night); errors
are logged with repeat suppression; stop and `grant result=granted
purpose=unlock` always are. Password, key and MAC never reach the log, and
every value is stripped of control characters.

## Limits

- `logon` polls every 2 s: up to about 45 challenge/claim pairs in 90 s, within
  the service limits of 60/min. On `429` or `5xx` it
  backs off 4 s and continues.
- `unlock` holds 25 s long-polls (2 or 3 challenges a minute) while the
  provider lives. If the provider stops mid-request, the request thread runs at
  most the 35 s receive timeout, arms nothing and keeps the DLL pinned until
  it ends. The service gives the grant to the newest wait, so a new provider
  instance is not held up by that request.
- `SetUsageScenario` never blocks logon: `CPUS_LOGON` without the user's
  session needs uptime under 10 minutes; `CPUS_UNLOCK_WORKSTATION` without one
  does nothing.
- Only a reinstall (`install.ps1` resets `FailCount` and `Disabled`) or a
  registry edit clears `Disabled`.
- Disabling the provider does not affect the normal PIN logon.

## License

Own code is under the repository license. Files derived from Microsoft
Windows-classic-samples (MIT) keep their copyright notice; full text in
`THIRD-PARTY-NOTICES.md`.
