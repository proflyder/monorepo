# Copies of T3 Code threads

The owner's Mac sends one encrypted archive of its T3 threads per day. The K3s node
receives it, keeps 7 daily and 4 weekly copies and mirrors the same set to Google Drive.
The node cannot read a copy: the private key is only in the owner's password manager.

The Mac side (what is copied, keys, restore) belongs to the
[agent node](../../node/THREAD-BACKUP.md).

| Part | Account | What it may do |
|---|---|---|
| `receive.py` | `t3-backup`, from a forced SSH command | put one new file per day into `incoming/` |
| `keep.py` | `root` in a systemd sandbox | move it to `kept/`, rotate, mirror, write metrics |

`keep.py` runs when a file arrives and every hour.

## Install

1. On the Mac, `hub backup init` makes the SSH key of the sender and prints its public part.
2. Write `secret/infra/backup/t3-threads` in OpenBao: `sender_public_key` and `allowed_from`
   (addresses for `from=` in `authorized_keys`; behind the VPN the node sees the address of
   the VPN container).
3. Run it. The [offsite backup](../offsite/README.md) must be installed already, because the
   mirror uses its `rclone` login.

```bash
mise run admin:t3-backup-install -- --dry-run
mise run admin:t3-backup-install
```

The last line is the host key of the node. The Mac pins it with `hub backup server
--host-key`, so take it from here and not from `ssh-keyscan`. A repeated install replaces
the programs and the sender key and keeps the copies. The install fails when
`t3-backup.path` or `t3-backup.timer` is not active afterwards.

It also writes `/etc/sysctl.d/60-inotify.conf`, which raises `fs.inotify.max_user_instances`
of the whole node to 1024. With the default of 128 the pods and systemd had used up the
instances of `root`, and `t3-backup.path` ended with "Failed to enter waiting state: Too many
open files".

## Check

```bash
systemctl list-timers t3-backup.timer
journalctl -u t3-backup.service -n 50 --no-pager
ls -l /var/lib/t3-backup/kept
cat /var/lib/node-exporter-textfile/t3_backup.prom
```

## Get a copy for a restore

The Mac cannot read from the node with the sender key. Use the admin access, or
`rclone copy gdrive:home-t3-threads` when the node is lost:

```bash
ssh -F ~/.ssh/home-lab/config k3s 'sudo cat /var/lib/t3-backup/kept/DATE.tar.zst.age' > DATE.tar.zst.age
```

## Protocol

The client sends `t3-backup 1 <size> <sha256 in hex>` and a line feed. The answers are single
lines:

| Answer | Meaning |
|---|---|
| `send` | the client sends exactly `<size>` bytes and closes its side |
| `stored <date>` | the copy of this day is stored; also the answer to the same digest again |
| `taken <date>` | another copy was stored on this day, nothing is transferred |
| `refused <reason>` | nothing was stored; the day is not used up |

The date is the UTC day of the server. The server chooses the name of the file.

## What a stolen sender key can do

It can add one file per day, and nothing else: no reading, listing, deleting or
overwriting, no shell, no forwarding. Pushing out all good copies takes more than 21 days
of uploads, because the weekly copy is the oldest one of its week and a week counts only when it
has a copy. Two alerts show it earlier: `T3BackupSecondUpload`, a second upload on one day, and
`T3BackupShrunk`, less than half the size of the largest copy of the last three days. The server
cannot recognise junk of the usual size, because it cannot decrypt; the Mac notices that its
day was taken by somebody else and reports it.

## Code notes

- `keep.py` copies the file instead of renaming it. A process of the receiving account may
  still hold it open and could change a renamed copy later. For the same reason it refuses
  links and checks days and size again.
- `authorized_keys` and the home folder belong to `root`, so the receiving account cannot
  add a key.
- Rotation counts days and weeks that have a copy, so nothing is removed while nothing
  arrives. A date before the newest copy stops the intake instead of filling old days.
- The mirror first copies, compares names and sizes, and only then deletes single files
  whose name is that of a copy. It never runs `rclone sync`, because the login also reaches the
  repository of the offsite backup.
- `rclone` gets a throw-away copy of its settings. The offsite backup stays the only one
  that writes the original.
- Limits: 512 MiB per copy, 10 GiB must stay free, 30 minutes per transfer.
