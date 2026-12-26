# t3-adapter

Connects the hub guard with T3 Code on the same machine. One binary, two modes,
each with its own process, token, state folder and guard socket:

- `signals` turns events of T3 Code into signals without content. Its token can
  only read.
- `tasks` carries out the task calls of the assistant role. Its token goes up to the
  mode `auto`, never to full access.

Written against T3 Code v0.1.17. The fixtures in `tests/support/t3.rs` follow the
source of that tag; they were not recorded from a running server.

## Running

`t3-adapter signals|tasks --help` lists the options and their environment
variables. The state folder must belong to the adapter user with mode 0700. T3
Code is reached only at a literal loopback address, and metrics listen only on
loopback.

### Pairing socket

The adapter never starts `t3` and needs no access to its data folder. For each
sign-in it connects to `PAIRING_SOCKET` and reads JSON with a `credential` until
the end of the stream, at most 16 KiB in 30 seconds. It sends nothing. Behind the
socket systemd starts, per connection, with standard output on the socket:

- `signals`: `t3 auth pairing create --json --ttl 2m --scope orchestration:read`
- `tasks`: the same with `--scope orchestration:operate` added

The listener must be root; `--as-owner`, only in builds for macOS and
Windows, expects the user of the adapter instead. With `Accept=yes` the peer credentials are those of
PID 1, which opened the socket, and not of the user the service runs as.

Each mode needs its own socket that only its user can open. T3 Code refuses a
code with too few scopes. It does not report one with too many: the scopes in the
token answer follow the access the adapter asked for, not the code. The adapter
revokes a token whose scopes differ from that access, but the scopes of the unit
have to be right in the unit.

### Allow list

`tasks` reads it again for every call, so a change needs no restart. The file and its
folder belong to root and nobody else can write to them. With `--as-owner` both belong to
the user of the adapter and nobody else can open them.

```json
{
  "clients": {
    "<client id>": {
      "limits": { "running": 2, "starts_per_day": 20, "hours_per_task": 2 },
      "targets": {
        "app": {
          "project": "<project id>",
          "agents": [
            {
              "provider": "<provider instance id>",
              "model": "<model>",
              "effort": { "option": "effort", "values": ["low", "high"] }
            }
          ],
          "mode": "auto-accept-edits",
          "workspace": "worktree"
        }
      }
    }
  }
}
```

- A client that is not listed sees no target and starts nothing.
- `limits` and each of its values are optional; the numbers above are the defaults. The
  highest values are 16, 1000 and 168.
- The first agent with its first effort is the default. A caller may name only what is
  listed; anything else is `AGENT_NOT_ALLOWED`.
- `mode` is `approval-required`, `auto-accept-edits` or `auto`. Full access does not
  parse.
- `effort` is optional; its option is named `effort` for Claude and `reasoningEffort`
  for Codex.
- `workspace` is `worktree`, the default, for a new working copy, or `project` for the
  folder of the project itself.
- A file that is missing or damaged refuses every call with `APP_UNAVAILABLE`. Running
  tasks keep their time limit.

## Security rules

- The code can call six tools: the list of projects, and launch, list, read, send and
  interrupt for threads. There is no call that answers a question or an approval.
- Before `send` the adapter reads the project and mode of the thread. A thread that the
  owner moved out of the present target gets no message.
- `send` is refused while a question or approval is open, and always queues a new
  turn. A question that appears between the check and the send stays open.
- A client sees only its own targets and tasks. Another client's task looks like an unknown
  one.
- Titles, prompts and answers never reach signals, logs, metrics or SQLite.
  Error texts of T3 Code are dropped too, because they can quote content.
- The guard is accepted only if its process runs as `GUARD_UID`.

## End of access

The guard names the clients with access right after the adapter connects and after
each change. When a client is no longer among them, the adapter refuses its new calls
and stops each of its unfinished tasks with `t3_thread_interrupt` and `stop: true`.
A stop that fails is repeated every 5 seconds.

T3 Code then interrupts the current run, does not start queued ones and stops tasks
the agent delegated. What this does not do:

- Commits, pushes and changed files stay as they are.
- A process the agent left in the background can go on. Stopping the T3 service of the
  instance ends it.
- While the adapter has no connection to the guard, running tasks go on. If access was
  opened again before it is back, it never learns of the gap and the tasks continue.
- A target that is taken away does not stop its tasks. They go on within their limits and
  accept no new message.

## Code notes

### Signals

- The three event streams have separate cursors, so an answer can arrive before
  its question. The store remembers answered requests and stays silent.
- T3 Code keeps recent events in memory only. After each stream opens or reports
  a gap, the adapter compares its open waits with the thread list. An event newer
  than the list wins.
- The queue holds an hour and at most 1024 signals. When an undelivered approval
  or question expires, its wait is forgotten too, and the next comparison raises
  it again. Results older than an hour are skipped.
- The adapter decides what is worth a notification (`Quiet`). It alone knows when a
  turn began, its queue survives a restart, and a phone in Doze would delay or lose
  a timer of its own. The guard and the relay stay free of app rules, and the
  messages do not change.
- A completed turn shorter than 30 seconds gives no signal. The start comes from
  `t3_thread_read`, matched by `runId`. If it cannot be read in 5 seconds, the
  signal is sent. `FAILED` never waits.
- An approval or question is held for 15 seconds after the adapter learned of it. An
  answer in that time deletes it from the queue. The hold is computed from the
  `queued` column: an older version refuses a newer schema, which would break a
  rollback of the node.
- `RESOLVED` is sent even when the question was never delivered, because the adapter
  cannot tell a lost acknowledgement from a lost signal. The phone ignores it.
- `RESOLVED` is sent when the last wait of a thread is gone. If the run died at
  the same time without an event, `FAILED` follows.

### Tasks

- The title of a thread is the one the caller gave, or the first 80 characters of the
  task. The task id is only the `clientRequestId` of the launch.
- T3 Code removes duplicate requests only within one client session, and a new token is a
  new session. After a launch without an answer the adapter asks `t3_thread_list` for the
  same `clientRequestId` and takes the thread it finds. If the token changed in between, it cannot
  ask: the task is `FAILED`, is never launched a second time, and a thread that T3 Code did
  create goes on without the adapter. A lost `send` is repeated only in the same session.
  In both cases the caller gets `INTERNAL`.
- A launch with an unknown outcome keeps its slot for two minutes.
- The limits count per client, starts over the last 24 hours. A task that waits for the
  owner still counts. A message to a finished task counts as a start and begins the time
  of a task again.
- The time limit uses the clock since boot. After a restart the rest is computed
  from wall time.
- The turn counter is in SQLite with the task and with each idempotent call. A `send`
  that T3 Code refuses gives its number back.
- T3 Code creates the run before it answers `send`, so after an accepted message the
  thread reads as running. A result of the previous turn cannot be taken for the new one.
- The task list asks T3 Code only about unfinished tasks; the rest comes from SQLite.
- A refusal is not stored under the idempotency key, so the same key can be used
  again after `LIMIT_REACHED`.

### Sign-in

T3 Code issues MCP tokens for 30 days without a refresh token. The adapter signs
in again after 7 days, moves the streams to the new token and revokes the old one
a minute later. A rejected token is replaced with growing pauses.
`t3_adapter_token_expires_timestamp_seconds` shows when the current one ends.
