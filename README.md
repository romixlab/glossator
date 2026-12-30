# glossator

[![CI](https://github.com/romixlab/glossator/actions/workflows/ci.yml/badge.svg)](https://github.com/romixlab/glossator/actions/workflows/ci.yml)
[![spirit level](.github/spl-badge.svg)](https://spl.vhrd.tech/tiers/medium/)

Mark what a person has really read. Select lines in any text file of a git repository, code or prose. Stamp them as proofread, signed with your SSH key, or leave a comment for whoever fixes them. Coverage then shows what a person has read as it is now, what changed since, and what nobody has read yet.

## How a stamp follows the text

A stamp keeps no copy of the text. It keeps a SHA-256 of the range, a short hash of each line in it, and short hashes of a few lines around it. To find the range in a newer version, glossator diffs those line hashes against the file's. This works the way `diff` aligns two versions:

- Lines that still match are read. They stay read wherever the range moves.
- Lines inside the range that are new or changed are stale: they need reading again.
- Every other line with text is unread. Blank lines do not count.

Stamps live in the repository, in `.glossator/stamps/<path>.jsonl`, and are meant to be committed. Each is signed with SSH (`ssh-keygen -Y sign`, namespace `glossator`). It counts only when its key and name are in `.glossator/allowed_signers`, the format `ssh-keygen` and git use. Your first stamp adds your key there. That file decides whose stamps count, so changes to it deserve a look in review.

Comments stay on your PC, in `$XDG_DATA_HOME/glossator/repos/<repo>/comments/`, one file per 15 minutes (`2026-11-26T05-45.jsonl`, universal time) (`data_dir` in `~/.config/glossator/config.toml` moves them). Each keeps the lines it is about as they were. They follow their lines the same way, and `glossator comment ls` prints them as a fix list, quoting those lines. A file whose comments are all done can be deleted.

## Command line

```sh
glossator stamp docs/spec.md 12-40            # stamp lines 12 to 40 as proofread
glossator comment add src/lib.rs 88 'wrong unit: ms, not s'
glossator comment ls                          # open comments with where they are now
glossator comment done 3fa2                   # by id, or a unique start of one
glossator status                              # read, stale and unread lines per file
glossator status --book                       # the same for the book's pages, in reading order
glossator book next docs/tracks.md            # the page after, as the site's Next button; also prev
glossator book unread docs/tracks.md          # the next page with lines left to review
glossator book url docs/tracks.md --line 40   # the page on the local preview when it runs, else on the site
glossator book export > target/vz/review.json # per page, section and run of lines, how much is proofread, for the book's build
glossator verify                              # every stamp's signature; fails on a bad one
```

The book is the `nav` of `zensical.toml` at the repository root, read depth first as Zensical's Previous and Next buttons step through it; paths are under `docs_dir` (default `docs`).

`glossator marks FILE --json` gives one file's state for editors; `--stdin` takes the text of an unsaved buffer. Completion: `source <(COMPLETE=bash glossator)`, and the same for zsh and fish.

## Neovim

The plugin in `nvim/` is a thin front end over the command. With lazy.nvim:

```lua
{ dir = "~/git/glossator/nvim", name = "glossator", opts = {} }
```

| Keys (default prefix `<leader>v`) | Does |
|---|---|
| `s` on a selection or line | stamp as proofread |
| `c` on a selection or line | comment |
| `d` | mark the comment under the cursor done |
| `l` | open comments in the quickfix list |
| `v` / `V` | coverage of this file and the repository / the full table |
| `n` | next page of the book with lines left to review |
| `b` | coverage of the book in reading order |
| `o` / `O` | open the page at the heading above the cursor, on the published site / the local preview |
| `]p` / `[p` (no prefix) | next / previous page of the book; `book_keys` changes them, `false` turns them off |

The sign column shows read lines in green and stale lines in yellow. Open comments appear as a blue mark with their text at the line's end. The marks follow unsaved edits. Stamping and commenting need the file saved, since stamps anchor to the saved text.

`require("glossator").statusline()` gives "gloss 42% · 3 stale · 1 comment · repo 8%" in repositories that use glossator, and nothing elsewhere. `require("glossator").lualine()` is the same as a lualine component. Commands: `:GlossatorStamp`, `:GlossatorComment`, `:GlossatorDone`, `:GlossatorComments`, `:GlossatorStatus[!]`, `:GlossatorNext`, `:GlossatorPrev`, `:GlossatorUnread`, `:GlossatorBook`, `:GlossatorOpen`.

`O` uses the local preview (`zensical serve` at `dev_addr`, default `localhost:8000`) when it answers. Otherwise the plugin starts the preview command your settings name for the repository, and stops it when Neovim exits. Without one, it opens the site.

## Settings

| File | Key | Default |
|---|---|---|
| `~/.config/glossator/config.toml` | `reviewer` | git's `user.email` |
| | `signing_key` | git's `user.signingkey` when it is a path, else `~/.ssh/id_ed25519` |
| | `data_dir` | `$XDG_DATA_HOME/glossator` |
| | `[preview]` | none; `"~/git/book" = ["just", "serve"]` per repository |
| `.glossator/config.toml` | `context_lines` | 3 |
| | `ignore` | none; `dir/`, `*.ext` or an exact path |

`signing_key` may name a private key, or the `.pub` of a key held by ssh-agent. Preview commands live in your own settings, never in the repository, so a cloned repository cannot choose what runs.

## Crates

<!-- spirit-level:crates -->
| Crate | Layer | Description |
|---|---|---|
| [`glossator`](crates/glossator) | lib | Signed proofread stamps and review comments on line ranges that follow the text as it moves |
| [`glossator_cli`](crates/glossator_cli) | app | The glossator command: stamp, comment, marks, status and verify |
<!-- /spirit-level:crates -->

## Licence

MIT or Apache-2.0, at your choice.
