# windows-owner

What a program on Windows needs to work only for the user who runs it: processes that end
together, a private local channel, and the owner of a connection. All `unsafe` calls for
that live here. On other systems the crate has only the lookup in a TCP table. Users:
`hub-connector-windows` now, the Windows node next.

| Module | What |
|---|---|
| `job` | a job object that ends its processes when its handle closes |
| `launch` | starts a program that outlives the terminal, or says that the terminal keeps it |
| `console` | Ctrl+C for one process with an own hidden console |
| `pipe` | a named pipe only for the own user; both ends check the other one |
| `process`, `socket` | user and program at the other end of a loopback connection; a listener nobody can share |

## Tests

`system_tests` runs only on Windows. CI builds it with Bazel on Linux and starts it on a
Windows runner (`test-windows.sh`), which also creates a second account for the refusals.

## Code notes

- `Job::spawn` creates the process suspended, puts it into the job and then lets it run,
  so it cannot start a child outside of the job.
- `launch` clears the inherit flag of the standard streams first. Otherwise the new
  program would hold the output pipe of the caller open, and `$x = program` would hang.
- A process can leave an inner job and stay in an outer one, and `launch` cannot see
  that. The new program asks `job::this_process_ends_with_its_job` itself.
- `GenerateConsoleCtrlEvent` cannot send Ctrl+C to one process group, only to a whole
  console. So the target has a console of its own, and `leave_own_and_interrupt` runs in
  a short helper process, because it gives up the console of its caller.
- Processes inherit the setting "ignore Ctrl+C". `let_children_be_interrupted` clears it
  before the first child starts.
- `client_sid` needs one message from the client before it. The thread takes the identity
  of the client for one call; if it cannot return to its own, the process ends.
- The owner of the pipe is set explicitly, because objects of an administrator belong to
  the group by default.
- Listeners use `SO_EXCLUSIVEADDRUSE`. Without it another program could bind the same
  address and take over connections.
- The TCP table is read again after the lookup, because a process number can be reused.
