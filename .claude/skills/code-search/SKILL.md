---
name: code-search
description: Finds and prints the code behind a question with the local code-index program, many functions in one call instead of rounds of grep and file reads. Use when the question is "how does X work", "where does X happen" or "what happens when X" and you do not know the files yet. Not for a name, string or config value you already have (use rg) and not for a file you already know (read it).
---

# Code search

1. Start with one call, one to four quoted queries. Each has 3 to 8 English words the code itself
   would use and covers a different part of the question:

   ```bash
   code-index context "claim expired lease" "retry backoff attempts exhausted"
   ```

   It prints the best functions with line numbers, the outline of their files, where the names they
   use are defined and who uses them. `--path '<glob>'` narrows the search.
2. Collect everything still missing into one `show` call:

   ```bash
   code-index show claim_due store.rs:Lease src/api.rs:40-90 src/api.rs
   ```

   Arguments: `name`, `path:name`, `path:from-to`, `path:line` (the definition around it), `path`
   (a file over 220 lines gives an outline). If the output ends with `Next: show ...`, run that for the rest.
3. Stop as soon as the question is answered. Do not read the same lines again.

- Paths may be relative to the root or to the current directory. Contents and line numbers are
  those of the files right now, uncommitted edits included.
- One output is at most 21,000 bytes. Do not add other big output to the same command: the shell cuts
  at about 30 KB. Make a parallel call instead.
- Use rg for an exact string or value, never to repeat the search. Read a known file directly.
- Works only in registered projects. Exit code 3 means this one is not: use rg. Never run
  `code-index project add`; the owner decides what is indexed. If the program is missing, use rg.
