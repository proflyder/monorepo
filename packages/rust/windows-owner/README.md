# windows-owner

What a program on Windows needs to work only for the user who runs it: processes that end
together, a private local channel, and the owner of a connection. All `unsafe` calls for
that live here. On other systems the crate has only the lookup in a TCP table and the form
of an account identifier. Users: `hub-connector-windows`, `hub-identity`, `hub-guard`,
`t3-adapter`, `node-release`, `owner-node`.

| Module | What |
|---|---|
| `job` | a job object that ends its processes when its handle closes, and lists them |
| `launch` | starts a program that outlives the terminal, or says that the terminal keeps it |
| `console` | Ctrl+C for one process with an own hidden console; a prompt that does not show what is typed |
| `pipe` | a named pipe only for the own user; both ends check the other one |
| `endpoint` | a pipe with a random name, found through a private file at a known path |
| `file` | files and directories only for the own user, SYSTEM and Administrators |
| `sid` | the identifier of an account |
| `clock` | time since boot, with sleep |
| `process`, `socket` | user and program at the other end of a loopback connection; a listener nobody can share; who listens on a port; a process by number and start time |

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
- `client_sid`: the thread takes the identity
  of the client for one call; if it cannot return to its own, the process ends.
- `file` refuses a file with a second hard link or behind a reparse point, and an entry in
  the access list for any other account. It checks the open handle, not the path.
- The owner of a file or pipe is set explicitly, because objects of an administrator belong to
  the group by default.
- Listeners use `SO_EXCLUSIVEADDRUSE`. Without it another program could bind the same
  address and take over connections.
- The TCP table is read again after the lookup, because a process number can be reused.
- `process::end` compares the start time on the handle it then ends, so a reused number is safe.
