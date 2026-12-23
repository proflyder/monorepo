# code-index

Code search over registered git projects: words in, ranked `path:line` out. No
daemon and no network. Two more commands print the code itself, so an agent needs
fewer reading steps. The agent skill is `.claude/skills/code-search/`.

`crates/code-index` is the command-line program, `crates/code-index-core` the
library: segment file, freshness, ranking, splitting files into definitions.

## Installing

macOS arm64 and Linux x86_64, from a checkout of this repository. No account,
`sudo`, service or schedule.

```bash
solutions/code-index/install.sh install
solutions/code-index/install.sh install 0.2.7
solutions/code-index/install.sh rollback
solutions/code-index/install.sh uninstall
code-index project add ~/src/shop
```

- `install` without a version takes the highest one, so it is also the update
  command. It resolves the version tag to a digest and downloads everything by
  digest from `ghcr.io/proflyder/code-index`. A file whose SHA-256 is wrong or that
  does not start is never linked.
- Programs are in `versions/<version>/` in the data directory, and
  `~/.local/bin/code-index` is a link to one of them. The link is replaced with one
  rename, so a search always starts either the old or the new version, and a
  running one finishes on its own.
- One earlier version is kept. `rollback` swaps the two, so a second `rollback`
  undoes the first.
- `uninstall` keeps the project list and the indexes; `--purge` deletes them too.
- Installing registers no project. The owner decides what is indexed.
- A `~/.local/bin/code-index` that this script did not make stops every command.

To check where a program was built, with `gh` logged in:
`gh attestation verify "$(readlink ~/.local/bin/code-index)" --repo proflyder/monorepo`.

## Using the program

```bash
code-index project add ~/src/shop --exclude 'vendor/**'
cd ~/src/shop && code-index search expired lease returned to queue
code-index search retry backoff --path 'solutions/scheduler/**' --json
code-index context "claim expired lease" "retry backoff attempts"
code-index show claim_due store.rs:Lease src/api.rs:40-90 src/api.rs:120 src/api.rs
code-index project refresh shop
code-index doctor
```

`code-index <command> --help` has an example for every command.

- A linked worktree belongs to the project that owns its git common directory
  and gets its own index. `--project <id>` from an unrelated directory searches
  the main working copy.
- Globs follow `.gitignore` syntax from the root. For `--path` and `--include`, a
  directory name also covers everything below it.
- Up to `--limit` code files come first, then up to 2 tests and up to 3 documents
  on top of that limit. With `--path`, `--limit` applies to each group instead.
- Question words such as "how", "where" and "the" (English and Russian) are ignored
  unless the query has nothing else.
- `context` prints up to 5 files with their best blocks, the outline of the rest of
  each file, "Defined elsewhere, used above", "Used at", other files, tests and
  documents. `show` prints what it is asked for, each line once, then the same two
  lists. Both stop at 21,000 bytes; `show` ends with a ready `Next: show ...` line if
  something did not fit.
- Leading spaces are halved in files indented by 4, and blank lines are skipped.
  Line numbers are always the real ones.
- `show` takes paths from the root, from the current directory, or the unique end of
  a path (`store.rs`). Only indexed files are shown, so `secrets/` stays closed. An
  argument that is not found gives one line with the closest name or path; the exit
  code is 4 only when nothing at all was shown.
- Exit codes: 0 success or nothing found, 2 wrong arguments, 3 not registered,
  4 failure. Code 3 names no registration command on purpose: agents read it, and
  the owner decides what gets indexed.
- `--threads` or `CODE_INDEX_THREADS` lowers the limits of 8 threads for a build
  and 4 for a search.
- In JSON, `kind` is `code`, `test` or `document`, `matches` starts with the best
  line, and `truncated` means results were dropped to stay within 4 KB.

## Data directory

`$CODE_INDEX_HOME`, else `$XDG_DATA_HOME/code-index`, else
`~/.local/share/code-index`; mode 0700.

| Path | Content |
|---|---|
| `registry.json` | version, and per project id: root, git common directory, include, exclude |
| `registry.lock` | taken for every registry change |
| `projects/<id>/lock` | taken to build, change or remove this project |
| `projects/<id>/<copy>-f<format>-t<text>-g<generation>.seg` | index of one working copy; `<copy>` is a hash of its real path |
| the same with `.tmp` | a build in progress, or one that was killed |
| `versions/<version>/code-index` | installed programs; written only by `install.sh` |
| `versions/previous` | the version `rollback` returns to |

- Lock files stay after `project remove`. Deleting a lock that someone holds
  would let a second process take it.
- Only files whose names fit the pattern are ever deleted, and never by a path
  taken from the registry. The data directory, `projects` and project directories
  must not be links.
- A damaged registry or one from a newer version stops every command with code 4
  and is not modified.
- Segments of other format or word-rule versions are left alone. They disappear
  with `project remove`, or with `prune` when their worktree is gone.
- `prune` asks git which worktrees exist. If the root or a worktree is missing
  from disk but git still lists it, the index stays, because the disk may be
  unmounted.

## When an index is rebuilt

The first search builds; others that arrive meanwhile wait up to 30 s. Later
searches answer from the newest valid segment plus the changes on disk, and start
a rebuild afterwards if:

| Condition | Why |
|---|---|
| changed files > max(200, 5%) | every search parses them again |
| include or exclude changed | every search walks the whole tree |
| ignore rules or the git index changed | a full walk or a git call on every search |
| files compared by hash > max(200, 5%) | the index was built right after a checkout |

The last two wait until the segment is 3 s old. Timestamps younger than 2 s are
not trusted, so an earlier rebuild would end in the same state.

If the data directory is not writable, a search without an index runs in memory
and says so on stderr.

If git cannot run, for example in a sandbox that forbids child processes, a search
uses the file list from the last index, prints one warning on stderr and starts no
rebuild. Only ignored files that were added to git since can be missing. The first
index of a working copy still needs git.

## Using the library

```rust
let source = Source::open(root, &Options::default())?;
build(&source, new_file)?;

let segment = Segment::open(file)?;
let query = Query::new("expired lease queue");
let changes = source.changes(Some(&segment))?;
let delta = Delta::build(&source, Some(&segment), changes, &query)?;
let postings = Postings::read(Some(&segment), &delta, &query)?;
let ranked = top_files(Some(&segment), &delta, &postings, &[10], |_| Some(0));
```

The closure puts a path into one of the groups, each with its own limit, or skips
it. `Lines` picks the lines to show. `Page` splits one file into definitions and
blocks; `Symbols` finds the files that define or mention a name.

Rules for the caller:

- `build` creates `new_file` (mode 0600, fails if it exists) and syncs it. The
  caller owns temporary names, the rename, locks and old generations.
- After `Error::Corrupt`, rebuild. After `Error::Version`, leave the file alone:
  another version of the program owns it.
- Pass `None` as the segment to search without an index, all in memory.
- `FileHit` has no text. Read it with `Source::text(path, hash)`, which returns
  `false` if the file changed or its parent now leads outside the root.
- `Delta::changed_files` counts real changes, `Delta::rechecked_files` files that
  had to be hashed and turned out equal. Rebuild when either gets large: the
  second one stays high after indexing a fresh checkout.
- Work runs in the current rayon pool. The measurements below use 8 threads for
  a build and 4 for a search.

## Measuring

```bash
cargo build --release -p code-index-core --example measure
target/release/examples/measure build <root> <segment>
target/release/examples/measure search <root> <segment> 4 "expired lease"
target/release/examples/measure repeat 40 1 search <root> <segment>
```

`repeat <runs> <parallel>` starts separate processes and prints p50, p95 and
peak memory from `/usr/bin/time`.

Apple M3 Pro, 12 cores, warm cache, load average 8 to 15, corpus 7161de2f. The
large corpus is nine copies of it in one repository (38,826 files). Rows marked *
are from format 1 at load 5 to 8 and were not repeated since. Build and segment size
are for format 3 at load 9 to 17; format 2 measured in the same run is in brackets.

| p95 | 4,314 files | 38,826 files |
|---|---|---|
| build | 203 ms, 18.9 MB (187 ms, 18.6 MB) | 1.24 s, 91 MB (1.11 s, 80 MB) |
| search | 3.8 ms, 2.9 MB | 30 ms, 10.2 MB |
| ten searches at once | 56 ms | 524 ms |
| full walk instead of fingerprints * | 63 ms | 442 ms |
| search after 20 edits * | 6 ms | |
| same, edits staged in git * | 37 ms | |
| fresh checkout indexed within 2 s * | 88 ms | |
| segment size | 3.09 MB (2.59 MB) | 22.7 MB (21.4 MB) |

The program itself, release profile, whole process including its start (about
5 ms here); same machine and corpora:

| p50 / p95 | 4,314 files | 38,826 files |
|---|---|---|
| search | 13 / 14 ms, 3.9 MB | 42 / 43 ms, 10.8 MB |
| ten searches at once | 48 / 59 ms | 529 / 558 ms |
| `context`, four queries | 20 / 23 ms, 7.8 MB | 72 / 81 ms, 19.6 MB |
| `show`, six arguments | 17 / 19 ms, 4.3 MB | 52 / 55 ms, 10.8 MB |
| ten `context` at once | 69 / 75 ms | 418 / 452 ms |
| first search with build * | 149 / 152 ms, 18.4 MB | 0.96 / 1.65 s, 79 MB |
| search that starts a rebuild (230 and 2,000 edited files) * | 15 / 17 ms | 344 / 382 ms |
| same, rebuilding before exit * | 158 / 528 ms | 1.28 / 1.28 s |

`context` and `show` ran at load 9 on the small corpus and about 34 on the large one.
At load 40 `context` on the small corpus reached 50 / 162 ms.

The released programs are 5.1 MB (macOS) and 4.3 MB (Linux). They are built without
thin LTO: with it the macOS program had the same search time (13 ms) and size.

## Release

Unit `code-index-release` in `platform/ci/units.mjs`. A pull request builds and tests
both programs; a merge to `develop` builds them again and publishes one OCI artifact
with both files and `SHA256SUMS`, tagged with the version and `sha-<commit>`
(decisions 34, 79, 80). `VERSION` holds major.minor, the patch is a commit count.

| Script | What |
|---|---|
| `build.sh` | both programs with Bazel and zig, into `out/` |
| `run-tests.sh` | install and publish script tests; on Linux also the command-line tests (sandbox, locks) against the static program |
| `test-macos.sh <dir>` | on a macOS runner, in pull requests only: checksums, signature, install script with the real program |
| `publish-oci.sh` | push; a version that exists with other content is an error |

GHCR may create the package as private. Until it is made public once in the UI,
`install.sh` says that it got no anonymous token.

## Code notes

### Installing and releasing

- The macOS program is cross-built on Linux with zig, as it needs only libSystem.
  Zig's linker adds the ad-hoc signature that arm64 macOS requires. The macOS
  runner builds nothing.
- `run-tests.sh` always sets a release version. Without one the program falls back to
  the crate version, and the test that compares `doctor` with `--version` cannot fail.
- `install.sh` does not use `curl --retry`: with curl 8.14.1 from macOS, `-f` together
  with `--retry` returned exit code 0 on HTTP 403 and 404.

### Rebuilding

- The rebuild runs in a detached child process, the hidden command
  `rebuild-segment`. An agent waits for the process to exit, so rebuilding in the
  search process would hold up an answer that is already printed. The child has
  its own process group and no inherited pipes.
- The child gets the generation the search saw and does nothing if a newer one
  exists, so ten searches do not cause ten rebuilds.
- Where child processes are forbidden or killed with the parent, searches stay
  correct but slow until `project refresh`.
- The builder reads the registry under the lock before the build and again before
  the rename. `remove` takes the same lock, so a removed project cannot come back.
- Old generations are deleted right after the rename. A reader that loses its
  file lists the directory again.

### Output

- The first line shown has the largest sum of word rarities, times 1.5 for a
  definition. The second is at least 3 lines away and counts words already shown
  at a quarter.
- 160 characters cover the whole printed line. The path and number are never cut,
  the text is.
- To fit 4 KB, second lines go first, then the lowest code results down to 5 files,
  then documents and tests, then the remaining code. With `--path`, tests and
  documents beyond their usual 2 and 3 go before any code.
- Control, zero-width and text-direction characters are removed from everything
  printed, error messages included.

### Context and show

- The file score of `context` is the best over the queries, each list divided by its
  top score. A block scores BM25 over its own text, plus 0.8 of the rarity of the
  query words in its name, times 0.35 plus the file score. Blocks under a third of
  the best one are dropped, bodies get 68% of the limit and one file 62% of that.
- A block over 110 lines is cut to 56 lines around its best line.
- Text and line numbers come from one read of the file during the call. The index only
  says which files to read.
- "Defined elsewhere" lists module or class level definitions only. An imported name
  goes to the file that matches the import best. Without an import, a name must be in
  the same directory, or be compound (`claim_due`, `LeaseRow`) and share two leading
  directories; a function must also be called in the shown code. Names bound there by
  `let` or as a parameter are skipped.
- "Used at" reads at most 60 files per name, nearest first. The files come from the
  postings of the words the name consists of.
- If JSON does not fit, the answer is computed again with a smaller budget.

### Splitting a file

- There is no parser. A small lexer knows strings, comments, character literals and
  regular expressions of each language and gives the bracket depth of every line.
  When brackets or quotes do not balance, the file is split by indentation instead.
  All 2,151 Rust, Kotlin, JS/TS, Python, C and proto files here balance.
- A container over 70 lines gives its members and its header, a smaller one is a block
  itself. Files with fewer than two definitions, and long stretches of top-level
  code in scripts, give windows of 25 lines every 20.
- YAML splits into documents, or keys and named list items; TOML into tables.
- In Rust everything under `#[cfg(test)]` or `#[test]` is a test and is left out of
  `context`.

### Segment file

Little-endian. A fixed header (signature, format and word-rule versions, counts,
section table, own checksum) is followed by the sections in this order, then by
the checksum table.

| Section | Content |
|---|---|
| Rules | ignore-rule files with fingerprints, git index fingerprint, tracked files that rules ignore |
| Dirs | every walked directory with its fingerprint, sorted by path |
| Files | fingerprint, path end, end of its chunk range, content hash; sorted by path |
| Lengths | words per chunk, path not included |
| Postings | per word: chunk gap and code (count in the text, word in the path or not) |
| TermIndex | first word of every block of 32, block offset, postings offset |
| Terms | the other words of each block, with the prefix shared with the previous word cut |

- Names of definitions are dictionary words too, stored as they are after a `0x01`
  byte, with the chunk that holds the definition. They need no section of their own.
  The line is found in the file at question time.
- Checksums cover 16 KB pages of each section, so a search verifies what it reads
  without loading all postings. Decoding still checks every bound: a checksum
  protects against damage, and a bad file must never cause a panic.
- Chunk numbers follow path, then line. Sorting by chunk number is therefore
  sorting by path and line, and a chunk's line is its place in the file times 100.
- The code is `count * 2`, plus 1 if the path has the word. Only a file's first
  chunk carries that bit, so a search never splits paths into words.
- A posting stores `gap * 2 + 1` when the word occurs once and is not in the path,
  which is the usual case. Otherwise it stores `gap * 2` and the code.
- Reads are positioned, not mapped: truncating a mapped file kills the process.
- Bump `segment::FORMAT_VERSION` when the layout changes and `text::VERSION` when
  word splitting, stemming or chunking changes.

### Freshness

- A search runs `lstat` on every known file and directory and lists only
  directories whose fingerprint changed. Creating, deleting or renaming an entry
  changes its directory. Empty and nested-repository directories are stored too,
  otherwise the first file in them would be missed.
- Ignore rules, git config or include/exclude rules changed: full walk. Git index
  changed: one `git ls-files` for tracked files that rules ignore.
- A listed directory also drops known entries it no longer names. On a
  case-insensitive disk `lstat` still finds `a.rs` after a rename to `A.rs`.
- Entries under a directory that disappeared or became a link are dropped without
  trusting their own `lstat`, which would follow the link.
- Fingerprints within 2 s of the build are stored as never matching. A later
  write could land in the same timestamp, so those files are compared by hash.
- The walk is our own, on top of the matcher from `ignore`. The same code lists one
  changed directory and the whole tree, and it records directory fingerprints.
  It uses at most 4 threads: more were no faster and cost 10 MB in matcher caches.

### Ranking

- A chunk scores BM25 (k1 1.2, b 0.75) over its text. A file scores its best three
  chunks at 1, 0.3 and 0.15, plus 0.5 of the rarity of every query word it has
  anywhere, plus the full rarity of every query word in its path.
- Rarity counts chunks. A word in the path counts for the first chunk even if the
  text of that chunk lacks it.
- A file that matches only by path is still found, and its first chunk supplies the
  line to show.
- Stop words are compared before stemming and only in the query. The index keeps
  every word, so changing the list needs no rebuild.
- Checked on 219 commits of this repository: the commit title is the query, run on
  the parent commit, and the files the commit changed are the answer. One of them is
  in the first ten results for 78.5% (70.8% when files are ranked by the rarity of
  the words they contain, path words twice); MRR 0.554 against 0.406.
- Word and chunk totals count live chunks only. That makes base plus delta equal
  to a full rebuild, bit for bit; a random-edit test checks it.
- The delta keeps counts for the query words only, so it needs no dictionary.
- A chunk is 120 lines, every 100 lines. Text is split once into 20-line stripes
  which overlapping chunks share.

### Building

Files are divided into runs in path order. Each thread writes a sorted run, and a
heap merges them; chunk gaps are copied, only the first of each run is
re-encoded. The file does not depend on the number of threads.

### What was measured

Small and large corpus; memory is the peak.

| Candidate | Result | Decision |
|---|---|---|
| Word arena instead of boxed words | build memory -23% / -13%, time -8% / -6% | kept |
| Shared-prefix dictionary, blocks of 32 | search time -14% / -1%, memory -24% / -9%, segment -21% / -3% | kept |
| Blocks of 16 or 64 | within 1% in size and memory | rejected |
| Count folded into the gap | postings -19% / -17%; decoding 0.5 to 2 ns per posting slower | kept |
| Bit packing, blocks of 128 | postings another -7% / -6%, decoding 1.4 / 2.3 times slower | rejected |
| Names of definitions in the dictionary | segment +19% / +6%, build time +7% / +9%; `context` 18 ms instead of 805 ms without them on the small corpus | kept |
| Sorted runs, 8 per thread, and the 4-thread walk | build memory -22% / -32%, time +5% / +10% | kept |

### Exclusions

Never indexed: root `secrets/`, secret file names, private keys, binary files and
files over 400 KB. Names are in `source/walk.rs`, content checks in
`source/mod.rs`. A line that mentions a key header stays indexed; a header alone
on its line or followed by key data excludes the file. `id_rsa*` and similar key
names and `kubeconfig*` are kept if they have a code extension (`kubeconfig.rs`).
Bump `EXCLUSIONS_VERSION` when these rules change, otherwise existing indexes keep
the old selection. `project show` lists what was left out.

On Windows the fingerprint has no inode or change time, so an edit that keeps
size and mtime is not noticed. Windows is untested.
