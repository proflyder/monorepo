# Komp: power control for the Windows PC

Voice and app control for the wired Windows desktop "komp" (alias "my komp"):

- power on: Wake-on-LAN magic packet;
- power off: `shutdown /s /t 60` over restricted SSH, cancellable;
- lock: runs the scheduled task `\Home\KompLock` over the same SSH;
- case lighting on/off: the global switch of the motherboard lighting
  controller, over the same SSH (below);
- unlock: a one-time `wakegrant` grant (logon provider, below);
- state: ICMP ping from Home Assistant and, for a running PC, the screen lock
  state from the SSH word `status`.

The HA side is `projects/home-assistant/ha-voice/` (see its README). Real
IP/MAC/user name live only in HA `secrets.yaml`; this file uses TEST-NET
`192.0.2.0/24` and placeholders.

## Logon provider

The logon provider is the reusable `solutions/windows-logon-provider` (build,
GHCR publishing, self-test and install steps are in its README). It holds no
home values; the install on this PC passes the project parameters (replace the
TEST-NET placeholder with the real address):

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File install.ps1 `
    -ServiceUrl 'http://192.0.2.27:30130' `
    -Machine 'komp' -UserName '<user>'
```

`switch.komp.turn_on` issues a `wakegrant` grant before Wake-on-LAN. Without a
grant there is no tile and the normal PIN logon works. Fetching the artifact,
checking the digest and swapping the DLL: `docs/OPERATIONS.md`, section on the
logon provider.

## Windows checklist

1. **BIOS/UEFI.** Enable Wake-on-LAN / "Power On by PCI-E" (the name depends on
   the board); disable "ErP/EuP" if it cuts NIC standby power.
2. **Network adapter.** Properties, Power Management: allow the device to wake
   the computer, only with a magic packet. Advanced: `Wake on Magic Packet` =
   Enabled.
3. **Fast Startup.** Turn it off (Control Panel, Power Options, "Choose what the
   power buttons do"). Otherwise S5 can be hybrid and WoL is unreliable.
4. **ICMP.** Enable the Windows Firewall rule "File and Printer Sharing (Echo
   Request - ICMPv4-In)" for the private profile. HA must get a `ping` reply
   without auth.
5. **Address.** DHCP reservation or static IP on the wire; the MAC is the
   Ethernet adapter's from `ipconfig /all`.

## OpenSSH Server

```powershell
Add-WindowsCapability -Online -Name OpenSSH.Server~~~~0.0.1.0
Set-Service -Name sshd -StartupType Automatic
Start-Service sshd
```

Port 22; Windows creates the inbound rule itself. For an admin user the key
goes into the shared file, not `%USERPROFILE%\.ssh`. Copy `komp-power.ps1`
to `C:\ProgramData\Home\komp-power.ps1`, then:

```powershell
New-Item -ItemType Directory -Force C:\ProgramData\Home
New-Item -ItemType File -Force C:\ProgramData\ssh\administrators_authorized_keys
icacls.exe "C:\ProgramData\ssh\administrators_authorized_keys" /inheritance:r `
  /grant "Administrators:F" /grant "SYSTEM:F"
```

The line in `administrators_authorized_keys` (one line, no breaks):

```text
from="192.0.2.28",restrict,command="powershell.exe -NoProfile -ExecutionPolicy Bypass -File C:\ProgramData\Home\komp-power.ps1" ssh-ed25519 AAAA... ha-komp
```

- `from="192.0.2.28"` is the HA address (placeholder); the key fails from any
  other address.
- `command=` is a forced command: the client can run only `komp-power.ps1`,
  which accepts only `shutdown`, `cancel`, `lock`, `status`, `light-on`,
  `light-off` and `light-status`.
- `restrict` disables port/agent/X11 forwarding and the pty.
- `AAAA...` is the public key (`/config/.ssh/komp_ed25519.pub` in HA).

A non-admin user uses the normal `%USERPROFILE%\.ssh\authorized_keys` (file and
directory owned only by that user). For an admin user Win32-OpenSSH reads
`administrators_authorized_keys`, and the `icacls` step above is required:
otherwise `sshd` ignores the file.

Save `komp-power.ps1` as UTF-8 **with BOM**. Without it Windows PowerShell 5.1
reads the file as ANSI and garbles the Russian text of the shutdown dialog.

## Screen lock

The HA SSH session runs in the OpenSSH service session, so calling
`LockWorkStation` from there does not lock the user's screen. Instead
`komp-power.ps1 lock` starts the scheduled task `\Home\KompLock`, which runs
`rundll32.exe user32.dll,LockWorkStation` in the interactive session.

Create the task **once** from an elevated PowerShell in the session of the user
who works at the PC (copy `install-lock-task.ps1` to the PC first):

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File C:\ProgramData\Home\install-lock-task.ps1
```

The script registers `\Home\KompLock` with the `Interactive` principal (only
when the user is logged on, no password) and no trigger, so it runs only via
`schtasks /run`. Rerunning it replaces the task safely. Check that
`schtasks /run` locks the screen:

```powershell
schtasks /query /tn '\Home\KompLock' /v /fo LIST
schtasks /run /tn '\Home\KompLock'
```

## Lock state

`komp-power.ps1 status` only reads the process list:

- `locked` if `LogonUI.exe` runs in the user's interactive session;
- `unlocked` if it does not;
- no interactive shell (`explorer.exe`) at all means the logon screen, which
  also counts as `locked`.

The user session is found through `explorer.exe`, so the OpenSSH service
session (session 0) cannot produce a false `locked`. `LogonUI.exe` also shows
up briefly on a UAC prompt; a 30 s poll usually misses that blip. The command
prints exactly `locked` or `unlocked` and always exits 0.

## Case lighting

`komp-power.ps1 light-on`, `light-off` and `light-status` print the resulting
state, exactly `on` or `off`. A missing controller, a bad or late reply, or a
state that did not change gives a non-zero exit code and a message on stderr.

Install the helper **once** from an elevated PowerShell. Put
`install-light.ps1` in your own profile directory, not in
`C:\ProgramData\Home`, where other users can create files:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File $HOME\install-light.ps1
```

It compiles `C:\Program Files\Home\KompLight\komp-light.exe`, leaves the
directory to Administrators and SYSTEM only, and reads the current state as a
self-test. Rerunning it replaces the helper. HA polls every minute, so
compiling on each call would cost CPU time in games. `komp-power.ps1` refuses to
start the helper if anyone else owns it or can write to it.

### Lighting protocol

The controller is USB HID `0DB0:0076`, usage page `FF00`, usage 1, with 64-byte
interrupt reports. The instance part of its device path changes, so the helper
finds it by these ids. It needs no driver and no MSI Center, and works from the
SSH session.

| Command | Bytes (the rest are zero) |
|---|---|
| read the state | `01 BA` |
| set the state | `01 BB 00 00 00 00 XX` |
| reply to both | `01 5A 00 00 00 00 XX` |

`XX` is 1 for on and 0 for off. This is the controller's global switch: it
leaves effects, colours and fans alone, so switching back on restores the
effect that was set before. Send this device nothing else: no other command
has been tested on it.

A named mutex serialises calls, because every open handle receives the replies
to all of them and a poll could otherwise be read as the answer to a change.

## Key and known_hosts in HA

In HA, Terminal & SSH add-on:

```bash
mkdir -p /config/.ssh && chmod 700 /config/.ssh
ssh-keygen -t ed25519 -f /config/.ssh/komp_ed25519 -N '' -C ha-komp
ssh-keyscan -H '<host>' >> /config/.ssh/komp_known_hosts
```

`komp_ed25519` (0600) and `komp_known_hosts` stay in `/config/.ssh`, the
persistent directory of the HA container. Add the public key on Windows
(above).

## HA secrets

Only in `secrets.yaml`, never in Git:

```yaml
komp_mac: "AA:BB:CC:DD:EE:FF"
komp_ssh_target: "<user>@<host>"
komp_ping_command: "ping -c 1 -W 1 <host> >/dev/null 2>&1 && echo 1 || echo 0"
```

`komp_ping_command` is stored whole because HA cannot join `!secret` with
text. `komp_ssh_target` reaches `shell_command` through
`input_text.komp_ssh_target`.

## Checks

From the Terminal & SSH add-on: `ping -c 1 -W 1 <host>`, then `shutdown`
(power off in 60 s), `cancel`, `lock`, `status` and the `light-*` words one by
one:

```bash
ssh -i /config/.ssh/komp_ed25519 \
  -o BatchMode=yes -o ConnectTimeout=5 \
  -o UserKnownHostsFile=/config/.ssh/komp_known_hosts \
  -o StrictHostKeyChecking=accept-new <user>@<host> <word>
```

From HA, Developer Tools, Actions:

- `shell_command.komp_shutdown`: power off in a minute;
- `shell_command.komp_cancel_shutdown`: cancel;
- `shell_command.komp_lock`: lock the screen;
- `script.komp_lock` / `script.komp_unlock`: lock and unlock after checking the
  PC is online (buttons `button.komp_lock`/`button.komp_unlock`);
- `switch.komp_light`: case lighting, unavailable while the PC is off;
- `wake_on_lan.send_magic_packet` with `mac`: power on;
- `switch.komp`: on/off like any switch;
- voice (Russian phrases from `custom_sentences/ru/station_komp.yaml`):
  «включи комп» (turn on), «выключи комп» (turn off), «отмени выключение
  компа» (cancel shutdown), «заблокируй комп» (lock), «разблокируй комп»
  (unlock), «комп включён» (is it on), «включи подсветку компа» / «выключи
  подсветку компа» (case lighting), «горит подсветка компа» (is it lit).

Any other SSH command must fail with exit code 1.
