# Node on Windows

`owner-node` runs an agent node from one folder of its owner on Windows, like on a
[Mac](../MAC.md): no administrator rights, no service, no autostart. There is no release
and no install command yet. Example of the settings: [windows-node.example.json](../windows-node.example.json).

## Code notes

- Code for one system is in `owner-node/src/system/{mac,windows}`. Both have the same
  modules and functions; `cfg` picks one.
- `current` is a text file with the version, because an ordinary user cannot create a
  symbolic link. `hub.cmd` reads it and starts `owner-node.exe` of that version.
- A running program cannot delete itself. `remove` deletes everything except its own
  version, `current` and `hub.cmd` and ends with code 77. `hub.cmd` deletes the rest,
  but only when `node.json` and `state` are gone too. Its
  last step is one line, because `cmd` reads a script line by line and the file is gone by then.
- The supervisor puts itself into a job that ends with it, and each part into a nested
  job. So no `watch` process is needed. `state/processes.json` only serves to count agents
  and to show the parts.
- A part that ended takes its job along: agents of a crashed T3 end before T3 starts again.
- Before all that the supervisor checks its own job. Some terminals end their programs when
  they close; then nothing is started and `start` asks for an ordinary PowerShell window.
  Windows shows only the innermost job. An outer one that ends its programs stays unseen
  behind a job that does not, and then the node ends with the terminal.
- `stop` connects to the pipe in `run/supervisor.sock`. The supervisor sends Ctrl+C to the
  parts and ends their jobs after 10 seconds. T3 does not get a chance to close with
  anything but Ctrl+C.
- The PID of the supervisor is in `state/supervisor.pid`, because Windows refuses to read a
  locked file.
- T3 gets the variables that name the folders of the system and the owner
  (`environment.rs`) and no other. It adds the `PATH` of the registry itself.
- A node started as administrator is refused: its files would belong to the group.

## Tests

`build.sh` builds the tests on Linux or macOS, `test-windows.sh` runs them on a Windows
runner under an ordinary account with a space in its name. T3 and the agents are fakes and
no relay runs. That account is in a job that lets no program out, so the tests first
put themselves into a job that does, like an ordinary terminal.
