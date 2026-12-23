# bb-profiles

A bb plugin for isolated work and personal profiles: separate logins,
configs, memory and provider history per project, plus allowlists of
providers and machines.

The plugin stores no secrets: a profile is only paths and environment variable
names. Providers run on the thread's machine; the bb server can live on
another host.

## Behaviour

- A profile is a set of env variables per provider (`claude-code`, `codex`,
  `pi`, `acp-cursor`, `opencode`, `*`); `*` applies to every provider of the
  profile.
- A project is bound to one profile. Env applies through
  `bb.providers.experimental_contributeEnv` from the next message on.
- The `message.dispatch` hook checks the provider (`allowed`) and machine
  (`machines`) allowlists before a message reaches the provider.
- `null` (command `all`) means no restriction. A profile without an entry in
  `allowed`/`machines` is unrestricted. The exception is a fresh install
  without the `allowed` key, where `work → ["claude-code"]` applies.
- Default profiles (until a `profiles` key exists): `work` without env (plain
  `~/.claude`, `~/.codex`) and `personal` with `CLAUDE_CONFIG_DIR` and
  `GH_CONFIG_DIR` under `~/.bb-profiles/personal/`. Unbound projects get the
  `defaultProfile` setting (`work`). If that profile does not exist, the
  `message.dispatch` hook rejects the message: running without a profile would
  mean no isolation and no limits.
- The sidebar shows only the active profile's projects; the **Profiles** page
  assigns profiles and creates projects. A project is created on a machine the
  profile may use. With several of them the page asks which one, and the RPC
  refuses a request without a machine.

Commands: `bb profiles --help`. `bb profiles providers` and `bb profiles
machines` drop empty items and check the ids against the provider catalog and
the machine list. An unknown id is refused; if the list is unavailable the
update goes through with a warning that the ids were not checked.

### Env on one machine

`host-env` overrides a profile's env on one machine. Later layers win: global
`*`, global provider, host `*`, host provider. A host `*` value therefore beats
a global value set for a specific provider. `host-unset` drops the override and
the global value applies again; a global variable cannot be hidden on a single
machine.

```bash
bb profiles host-env personal <hostId> codex CODEX_HOME '~/.codex-personal'
bb profiles effective personal <hostId> codex
bb profiles host-unset personal <hostId> codex CODEX_HOME
```

Quote `~`, otherwise the local shell expands it. `effective` prints the expanded
values with their source layer.

### Removing a profile

`bb profiles remove <profile>` refuses the default profile and any profile
that still has an assigned project, including assignments left by deleted
projects (reassign those with `bb profiles use`). If the profile was active,
the default becomes active. Directories on disk stay. The `allowed` and
`machines` entries stay too, so recreating the name does not lift its
restrictions.

### Policy RPC for other plugins

Plugin `profiles` exposes `allowedProviders({ profile })` and
`allowedMachines({ profile })` (`string[] | null`) and `profilePolicy({ profile
})` (`{ providers, machines }`). `null` means everything is allowed; an unknown
profile is refused with `not_found`. `bb-home-dispatcher` relies on this.

## Storage

State lives in the plugin kv at `<bb-data-dir>/plugins/profiles/`: keys
`profiles`, `assignments`, `allowed`, `machines`, `active`, `lastThreads`,
`hiddenManaged`, `hostEnv` (profile → host id → provider → variables).

**Never change the plugin id (`profiles`), the package name
(`bb-plugin-profiles`) or the format of these keys**: live data must survive
upgrades. `bb plugin remove profiles` deletes settings and state and is not
needed for an upgrade.

### profileEnv with a separate server and provider machine

New profiles use paths relative to the provider machine's home:
`~/.bb-profiles/<profile>/...`. Older absolute values are kept as they are.

When a provider starts, `~` expands to the target machine's home from the
`hostHomes` setting:

```bash
bb machines list
bb plugin config profiles set hostHomes '{"<hostId>":"/home/<user>"}'
```

Windows homes need a drive-absolute path, `C:/Users/<user>` or
`C:\\Users\\<user>` (escaped in JSON); expanded paths use forward slashes.
Relative homes, including `C:Users`, are ignored.

An empty setting means the bb server's home, which is right only for an
all-in-one install. With a split install (server on Linux, threads on the Mac)
fill `hostHomes`, otherwise new profiles get paths relative to the server's
home. The plugin creates directories on the server only for paths inside its
own `~/.bb-profiles`; on a remote machine the provider or the operator creates
them.

`pickFolder` uses the native macOS dialog (`osascript`). On a non-macOS server
the **Choose…** button is hidden and the path is typed in; the RPC returns a
clear error instead of crashing.

## Development

```bash
cd solutions/bb-profiles
npm install
npm test
npm run typecheck
bb plugin build
```

`npm install` is only for build and types; `node_modules` and `dist/` are not
committed. The tests need no npm packages: `policy.test.js` covers
`lib/policy.ts`, and `server.test.js` registers the plugin with a fake `bb`
object and stubs of the SDK and `zod`. CI unit `bb-profiles`
(`platform/ci/units.mjs`) runs the same `tests/*.test.js` with `node --test`;
it does not run `typecheck` or the build, so run both before a rollout.

## Rollout to the bb server

The plugin is installed from a local path. bb keeps state by id
(`<bb-data-dir>/plugins/profiles/`) apart from the sources, so updating the
same directory keeps profiles, bindings and allowlists;
`bb plugin install path:<new dir>` for the same id keeps them too,
`bb plugin remove` does not.

```bash
cp -a "$HOME/bb-plugins/bb-plugin-profiles" "$HOME/bb-plugins/bb-plugin-profiles.backup"
rsync -a --delete --exclude node_modules --exclude .git \
  solutions/bb-profiles/ "$HOME/bb-plugins/bb-plugin-profiles/"
cd "$HOME/bb-plugins/bb-plugin-profiles" && npm install && bb plugin build
bb plugin reload profiles
bb plugin logs profiles -n 50 && bb profiles list
```

Rollback: restore `bb-plugin-profiles.backup` and run
`bb plugin reload profiles`; state in `<bb-data-dir>` is untouched.
