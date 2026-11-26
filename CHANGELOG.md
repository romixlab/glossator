# Changelog

All notable changes to glossator, newest first. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/). Ids in parentheses refer to [FEATURES.md](FEATURES.md).

## [Unreleased]

### Added

- Comments keep the lines they are about, as they were; `comment ls` quotes them under each comment and `--json` gives them as `quote` (GLOSS-6).
- Comments go into one file per day, `comments/<day>.jsonl`, with their done marks, so a day dealt with can be deleted whole (GLOSS-6).
- `glossator book export`: proofread state per page, section and run of lines, as JSON for the book (GLOSS-15).
- Open a page at the cursor's heading: Neovim `<prefix>o` on the site, `<prefix>O` on a local preview (GLOSS-14).
- Book reading order from `zensical.toml`: `book next|prev|unread`, `status --book`, Neovim `]p`, `[p`, `<prefix>n` (GLOSS-13).
- Neovim statusline and lualine component: file and repository coverage, shown only where glossator is used (GLOSS-9).
- `glossator stamp` says to unlock the password manager when the signing key is not in ssh-agent (GLOSS-2).
- Line ranges remembered by line hashes and found again after edits, by patience diff (GLOSS-1).
- `glossator stamp`: proofread stamps signed with SSH, kept in `.glossator/stamps/` (GLOSS-2).
- `.glossator/allowed_signers` decides whose stamps count; `glossator verify` checks every signature (GLOSS-3).
- `glossator comment add|done|ls`: review comments kept on this PC, listed as a fix list (GLOSS-6).
- `glossator marks`: each line read, stale or unread, as JSON for editors (GLOSS-7).
- `glossator status`: read, stale and unread lines per file and for the repository (GLOSS-8).
- Neovim plugin: stamp or comment a selection, signs for read and stale lines, comments in quickfix (GLOSS-9).
