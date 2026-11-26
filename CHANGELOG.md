# Changelog

All notable changes to glossator, newest first. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/). Ids in parentheses refer to [FEATURES.md](FEATURES.md).

## [Unreleased]

### Added

- Open a page in the browser at the cursor's heading: `book url`, Neovim `<prefix>o`, local preview started on demand (GLOSS-14).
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
