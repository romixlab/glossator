# glossator features and roadmap

The single source of truth for what glossator does, what is broken and what is planned. [CHANGELOG.md](CHANGELOG.md) records what changed and when.

Status: ✅ done, 🚧 in progress, 🐛 known bug, 📋 planned, 💡 idea. Ids (`GLOSS-N`) are stable: never renumbered or reused.

## Stamps and anchors

- **GLOSS-1 line-anchors** ✅ A line range is kept as hashes, never as text. It keeps a SHA-256 of the range and short hashes of its lines and their neighbours. An exact match is found first: most matching context, then nearest. Else a patience diff of the line hashes places it, and the largest cluster of matches wins. `anchor.rs`.
- **GLOSS-2 signed-stamps** ✅ `glossator stamp FILE LINES`: a proofread stamp signed with SSH (`ssh-keygen -Y sign`, namespace `glossator`), one JSON line in `.glossator/stamps/<path>.jsonl`, merged by union in git. `stamp.rs`, `sign.rs`.
- **GLOSS-3 allowed-signers** ✅ A stamp counts only when its key may sign as its reviewer in `.glossator/allowed_signers`; the first stamp with a new key adds it. `glossator verify` checks every stamp and fails on a bad one. `sign.rs`, `report.rs`.
- **GLOSS-4 renames-followed** 📋 Stamps and comments of a file renamed in git follow it to its new path.
- **GLOSS-5 delta-view** 📋 For a stale range, show what changed since the stamp: the old text from git at the stamp's time, diffed with now.

## Comments

- **GLOSS-6 local-comments** ✅ `glossator comment add|done|ls`: comments on a line range kept outside the repository, per PC; each keeps the lines it is about as they were, in one file per 15 minutes (`comments/2026-11-26T05-45.jsonl`, UTC, done marks included) so a batch dealt with is deleted whole; `ls` prints them where their lines are now, quoting the lines, as a fix list, or `--json`. `comment.rs`, `report.rs`.

## Coverage

- **GLOSS-7 line-marks** ✅ Each line with text is read, stale (inside a stamped range, new or changed since) or unread; `glossator marks FILE [--stdin]` as JSON for editors. `marks.rs`.
- **GLOSS-8 status** ✅ `glossator status [PATH...] [--all] [--json]`: read percent, stale, unread and open comments per stamped file and for all tracked text files; `ignore` in `.glossator/config.toml` leaves paths out. `report.rs`.

## Neovim

- **GLOSS-9 nvim-plugin** ✅ Stamp or comment a selection, mark a comment done, list comments in quickfix, show coverage. Signs mark read and stale lines and show comment text; they follow unsaved edits. `nvim/lua/glossator/init.lua`.
- **GLOSS-10 nvim-jump-unread** 📋 Jump to the next or previous unread or stale range.

- **GLOSS-13 book-order** ✅ The book is `zensical.toml`'s `nav` read depth first. `glossator book next|prev|unread FILE` and `]p`, `[p`, `<prefix>n` in Neovim step through it as the site's buttons do. `glossator status --book` lists its coverage in reading order. `book.rs`.
- **GLOSS-15 book-export** ✅ `glossator book export`: JSON per page, by its path under the docs folder. It holds lines read and stale, the newest stamp's date, each section's state and date, and the runs of read and stale lines. Only valid, trusted stamps count; no names, keys or signatures. `review.rs`.
- **GLOSS-14 open-rendered** ✅ `glossator book url FILE --line N` , `<prefix>o` and `<prefix>O` open the page at the heading above the cursor, on the site or the local preview. The plugin starts a preview named in the user's settings and stops it on exit. `book.rs`.

## CLI

- **GLOSS-11 live-completion** 📋 Completion of comment ids with their text for `comment done`.
- **GLOSS-12 chunk-stamps** 💡 Stamps on chunks the tool picks (Markdown sections and paragraphs, code items) beside free line ranges.
