# Copies of T3 Code threads

A [Mac node](MAC.md) can send one encrypted copy of chosen T3 threads per day to the home
server. The [server side](../backup/t3/README.md) stores, rotates and mirrors them and cannot
read them. The part is off after an installation, and nothing is copied that the owner did not
name. A failed copy does not touch the guard, T3 or running agents.

## What a copy holds

- Sessions of Claude Code and Codex that belong to a thread of a chosen project: the
  transcript, its folder with sub-agents and tool results, and the older Codex rollouts a
  thread continues. They contain everything the agent read and wrote, also a password that
  was once printed in a conversation.
- `manifest.json`: title and folder of the project; id, title, archived or not, **path of the
  working copy and name of the branch** of each thread; the list of files with their digests.

All of it is inside the encryption. The server sees the size and the day.

Not in a copy: the T3 database, settings and logins of the agents, uncommitted files, a
project that is not on the list, threads deleted in T3 and sessions of other agents.
`hub backup plan` prints what is left out.

## Set up

Do this in a terminal that no agent reads and that does not record its output.

```bash
~/AgentHub/hub backup keygen
~/AgentHub/hub backup init --public-key age1pq1...
~/AgentHub/hub backup check-key
```

1. `keygen` shows the private key once. Save it in the password manager, then press Enter:
   the screen is cleared and the public key stays. The private key is never written to the disk.
2. `init` takes the public key and prints the SSH key of the sender. The server needs it for
   its [installation](../backup/t3/README.md#install). In a terminal opened before the last
   login `ssh-keygen` cannot find the account. `init` then asks to quit the terminal app, open
   it again and repeat the command; the public key is already saved.
3. `check-key` asks for the key from the password manager and opens a local test file with it.
   After the first copy it opens the real one, so run it again then.

Then name the server and the projects, look at the plan and switch the part on:

```bash
~/AgentHub/hub backup server --address 192.0.2.27 --host-key "ssh-ed25519 AAAA..."
~/AgentHub/hub backup project add ~/src/app
~/AgentHub/hub backup plan
~/AgentHub/hub backup now
~/AgentHub/hub backup on
```

The host key is the last line of the server installation. The account is `t3-backup` and the
port 22 unless the address says otherwise.

| `backup` … | What happens |
|---|---|
| `on`, `off` | sends a copy every day while the node runs; stops that |
| `now` | makes and sends the copy of today, also when the part is off |
| `status` | shows settings, last copy and problems; fails when there is a problem |
| `project remove FOLDER` | leaves the project out of new copies; old ones on the server stay until they rotate |

`init` with another public key starts a new pair. Older copies still need the older private key.

## When a copy is made

The day is the UTC day of the server. The node looks every five minutes and sends when the
day has no copy yet, so a day missed in sleep or without the VPN is made up for at the next
chance. After a failure it waits half an hour. Running agents do not delay a copy: a session
that is being written is cut after its last whole line.

`hub status`, `hub backup status` and `hub self-check` report the last failure, more than
three days without a copy, and a day on which the server already had a copy from somebody else.
The last one means that another program has the sender key, unless the node was reinstalled
that day.

A node started by hand outlives a logout, and macOS then no longer tells `ssh` who the owner
is. The status says that the login session has ended; `hub stop` and `hub start` fix it.

## Restore

Get a file from the server as its [README](../backup/t3/README.md#get-a-copy-for-a-restore)
says. Then:

```bash
~/AgentHub/hub backup restore --copy DATE.tar.zst.age --to ~/restored-threads
```

It asks for the private key, checks every file against the list and unpacks into a folder that
must not exist yet. It changes nothing else. It then prints the steps for this copy: commands
that put the sessions back without replacing a file, the working copies to create, the import in
T3 and the old titles.

- T3 imports only sessions whose files changed within 30 days. Restored files have the
  current time, so import soon after the restore.
- T3 shows the last 200 messages of an imported thread. The agent still has the whole session.
- Imported threads run with full access. Set the mode before going on in one.
- T3 makes the title from the session. The old titles have to be typed in again.

Without this program the standard tools open a copy. `age` has to be 1.3 or newer:

```bash
age -d -i key.txt DATE.tar.zst.age | zstd -d | tar -x -C EMPTY_FOLDER
```

## Limits

- Any process of the owner, an agent included, can read the sender key and the settings and
  can switch the part off. It cannot open or delete copies on the server.
- The server takes at most 512 MiB per copy.
- The node reads the T3 database, whose layout can change with a T3 update. An unknown layout is
  reported as a failure and not sent as an empty copy.
- A Windows node has no copies.

## Code notes

- `crates/thread-backup` does the work and `owner-node/src/backup` connects it to the
  commands and to the supervisor. The part runs as a process of its own.
- The database is opened read-only, in one transaction. Only ids, titles, folders, branches and
  the ids of the sessions are read.
- Files are first cloned into `thread-backup/work`, so the size and the digest in the list
  belong to the bytes that are packed. APFS clones take no space.
- The finished archive stays in `thread-backup/` until the next one. When the answer of the
  server got lost, the same file is offered again and the server recognises its digest.
- The keys are the post-quantum kind of `age` (ML-KEM-768 with X25519), because copies lie in a cloud for
  weeks and the crate advises against the older kind.
- `ssh` and `ssh-keygen` of macOS are used with fixed options and without the settings of the
  owner (`-F none`, no agent, one pinned host key).
- `server_test.rs` runs the real `receive.py` behind a real `sshd` on loopback. It is a unit
  test because `sshd` does not start inside the sandbox of the end-to-end tests.
