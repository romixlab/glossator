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

## Fact files

A product's facts (ratings, pinouts, limits), written once in KDL 2 and read by every document that states them. Library: `crates/glossator_facts`.

- **FACT-1 fact-reader** ✅ `read_files` turns fact files into a model of groups, facts, tables and rows, each with its file and byte span. An unknown node, property, status or column is an error. Every error of every file is collected in one run, with file, line and column. `reader/`, `model.rs`.
- **FACT-2 fact-ids** ✅ An id is a path of two parts, `abs.vbus`: lower case letters, digits and `-`, unique over all files. An id declared twice names its first place. `FactSet::get` finds an element by id. `reader/mod.rs`, `model.rs`.
- **FACT-3 fact-forms** ✅ A fact is `min`/`typ`/`max`, or `value`, or `text`. `tbd` means owed, in a fact and in a cell; `unit` is needed where no other bound gives it. `unsettled` marks a number not decided. `reader/fact.rs`.
- **FACT-4 fact-values** ✅ Numbers and units are read by `si_dynamic`: exact, with tolerances and ranges. A value that does not parse, different dimensions in one fact, min above typ or typ above max is an error at its place. So is a formula, and `MS/s`, where `MSa/s` is meant. `value.rs`.
- **FACT-5 status-and-sources** ✅ `status`, `source` and `note` on a fact, row, group or table. A number needs a status, its own or that of its group or table; own and inherited stay apart in the model. A measured number needs a source of its own. `reader/details.rs`.
- **FACT-6 fact-conditions** ✅ `at` children on a fact, row, group or table. An item inherits the conditions of its group or table; one of its own replaces the inherited one of the same name. `model.rs`, `value.rs`.
- **FACT-7 fact-tables** ✅ A table declares its columns: text, integer, value or one-of, with an optional header text. Each row is checked against them. `reader/table.rs`.
- **FACT-8 fact-limits** ✅ 4 MiB per file, 10,000 facts and rows over all files, braces 8 deep. A file over a limit is an error, never a crash. `reader/mod.rs`, `reader/scan.rs`.
- **FACT-9 note-markup** 📋 Notes are split into text, code (`` `x` ``), subscripts (`V_IH`) and references (`{abs.vbus.max}`).
- **FACT-10 fact-references** 📋 A reference to a fact or field that does not exist, and a circle of references, are errors at the reference.
- **FACT-11 facts-check** 📋 `glossator facts check`: every error of all fact files, and the list of `tbd` and `unsettled` facts; `--no-tbd` makes those errors. The files are named in `.glossator/config.toml`: `[facts] files = ["spec/*.kdl"]`.
- **FACT-12 facts-ls-show** 📋 `glossator facts ls [--tbd]`: ids with label, value and status. `glossator facts show ID`: one fact whole, with its sources and the facts that refer to it.
- **FACT-13 facts-export** 📋 `glossator facts export [--out FILE] [--check]`: one JSON document in file order, the same bytes for the same input, with its version and the hash of its inputs. A number has its decimal text, unit and exact SI value; notes are spans with references resolved. `--check` fails when FILE is out of date.
- **FACT-14 facts-set** 📋 `glossator facts set ID FIELD VALUE` changes one field in place. Comments and layout stay; a change that fails the check is refused.
- **FACT-15 facts-fmt** 📋 `glossator facts fmt [--check]`: canonical layout; comments stay.
- **FACT-16 fact-stamps** 📋 `glossator stamp` takes a fact id in place of line numbers; the stamp goes stale when the fact changes.
