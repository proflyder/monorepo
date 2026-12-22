# code-index

Local search index for one git working copy: words in, ranked `path:line` out.
Only the core library exists so far (`crates/code-index-core`). The CLI, the
project registry and the agent skill are not written yet.

The library never writes to the index during a search, uses no network, and
starts `git` only to build, to walk the whole tree, or after the git index
changed.

## Using the library

```rust
let source = Source::open(root, &Options::default())?;
build(&source, new_file)?;

let segment = Segment::open(file)?;
let query = Query::new("expired lease queue");
let changes = source.changes(Some(&segment))?;
let delta = Delta::build(&source, Some(&segment), changes, &query)?;
let postings = Postings::read(Some(&segment), &query)?;
let hits = top(Some(&segment), &delta, postings, 10);
```

Rules for the caller:

- `build` creates `new_file` (mode 0600, fails if it exists) and syncs it. The
  caller owns temporary names, the rename, locks and old generations.
- After `Error::Corrupt`, rebuild. After `Error::Version`, leave the file alone:
  another version of the program owns it.
- Pass `None` as the segment to search without an index, all in memory.
- `Hit` has no text. Read it with `Source::text(path, hash)`, which returns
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

Apple M3 Pro, 12 cores, warm cache, load average 5 to 8, corpus 7161de2f. The
large corpus is nine copies of it in one repository (38,826 files).

| p95 | 4,314 files | 38,826 files |
|---|---|---|
| build | 136 ms, 17.5 MB | 1.10 s, 81 MB |
| search | 3.3 ms, 2.9 MB | 41 ms, 10.6 MB |
| ten searches at once | 57 ms | 465 ms |
| full walk instead of fingerprints | 63 ms | 442 ms |
| search after 20 edits | 6 ms | |
| same, edits staged in git | 37 ms | |
| fresh checkout indexed within 2 s | 88 ms | |
| segment size | 2.6 MB | 21.9 MB |

## Code notes

### Segment file

Little-endian. A fixed header (signature, format and word-rule versions, counts,
section table, own checksum) is followed by the sections in this order, then by
the checksum table.

| Section | Content |
|---|---|
| Rules | ignore-rule files with fingerprints, git index fingerprint, tracked files that rules ignore |
| Dirs | every walked directory with its fingerprint, sorted by path |
| Files | fingerprint, path end, end of its chunk range, content hash; sorted by path |
| Lengths | words per chunk |
| Postings | per word: chunk gap and count |
| TermIndex | first word of every block of 32, block offset, postings offset |
| Terms | the other words of each block, with the prefix shared with the previous word cut |

- Checksums cover 16 KB pages of each section, so a search verifies what it reads
  without loading all postings. Decoding still checks every bound: a checksum
  protects against damage, and a bad file must never cause a panic.
- Chunk numbers follow path, then line. Sorting by chunk number is therefore
  sorting by path and line, and a chunk's line is its place in the file times 100.
- A posting stores `gap * 2 + 1` when the count is 1, which most are. Otherwise it
  stores `gap * 2` and the count.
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

- Word and chunk totals count live chunks only. That makes base plus delta equal
  to a full rebuild, bit for bit; a random-edit test checks it.
- The delta keeps counts for the query words only, so it needs no dictionary.
- A chunk is 120 lines, every 100 lines. Text is split once into 20-line stripes
  which overlapping chunks share. Path words count three times.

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
| Sorted runs, 8 per thread, and the 4-thread walk | build memory -22% / -32%, time +5% / +10% | kept |

### Exclusions

Never indexed: root `secrets/`, secret file names, private keys, binary files and
files over 400 KB. Names are in `source/walk.rs`, content checks in
`source/mod.rs`. A line that mentions a key header stays indexed; a header alone
on its line or followed by key data excludes the file. `id_*` and `kubeconfig*`
match any extension, so `id_map.rs` is excluded too.

On Windows the fingerprint has no inode or change time, so an edit that keeps
size and mtime is not noticed. Windows is untested.
