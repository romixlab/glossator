# Working on glossator

glossator marks what a person has read in a git repository. It keeps signed proofread stamps and local review comments on line ranges of any text file. Coverage is computed from them, and a Neovim plugin drives the CLI.

## Records

- [FEATURES.md](FEATURES.md) is the only status tracker, ids `GLOSS-N`, and `FACT-N` for fact files. Read the area before starting; update it in the same commit as the code. Name ids with their slug when talking to people: `GLOSS-1 line-anchors`.
- [CHANGELOG.md](CHANGELOG.md): one line per user-visible change under `## [Unreleased]`, 20 words at most, with the id.
- Design notes and review rounds do not live here; this repo holds docs of the feature as it is.

## Layout

| Path | What |
|---|---|
| `crates/glossator` | library: `anchor` (line hashes, relocation by patience diff), `stamp` (signed records), `sign` (SSHSIG, allowed signers), `comment` (local events), `marks` (per-line state), `config`, `repo` |
| `crates/glossator_cli` | binary `glossator`: `main.rs` (clap, commands), `report.rs` (comment ls, status, verify), `facts.rs` (the facts commands) |
| `crates/glossator_facts` | library for fact files, on its own: `model`, `reader` (KDL to model, all problems), `place` (spans, lines), `value` (reads through `si_dynamic`), `markup`, `check`, `export` (format: `docs/export.md`), `edit`; a new error gets a file in `tests/fixtures/broken` |
| `nvim/lua/glossator/init.lua` | Neovim plugin, Lua; calls the binary, keeps no state of its own |
| `nvim/tests/smoke.lua` | headless plugin check, run by the CLI's integration tests |
| `deploy/binkeep.toml` | the binkeep set `just install` uses |

## Formats

- Stamp: one JSON line in `.glossator/stamps/<path>.jsonl`; `.glossator/.gitattributes` merges these by union. The signed message is the JSON of `stamp::Body` in field order; changing a field or its order breaks every existing signature, so it needs a new `v`.
- Anchor: `line` (1-based, at stamp time), `hash` (SHA-256 of the normalised lines), `lines`, `before`, `after` (8 hex digits per line: first 4 bytes of the line's SHA-256). Normalising strips trailing whitespace and `\r` only.
- Comments: events (`add`, `done`) in `$XDG_DATA_HOME/glossator/repos/<name>-<hash of root path>/comments.jsonl`.

## Languages

Rust for everything but the plugin. The plugin is Lua because Neovim plugins are; it stays thin. Signing runs `ssh-keygen -Y sign`, which handles ssh-agent, passphrases and hardware keys; verifying is pure Rust (`ssh-key`).

## Commands

| Recipe | Does |
|---|---|
| `just test` | all tests (nextest); `--changed` for those touched against main |
| `just lint` | fmt check, clippy `-D warnings`, `spl check` |
| `just install` | deploy build, installed through binkeep (else `cargo install`) |
| `just deploy` | pull, install, check `--version` against main |

## Conventions

- Library code returns `glossator::Error`; it never prints. The binary prints in `main.rs`, `report.rs` and `facts.rs` only.
- Tests drive the real binary in a scratch repository with its own HOME, XDG folders and SSH key (`crates/glossator_cli/tests/it`). A missing `ssh-keygen`, `git` or `nvim` makes a test print `skipped: X missing`.
- Commits: `type(scope): change`, a `Tested:` line in the body.
- Versions: `perch release`; a landing alone never changes the version.
