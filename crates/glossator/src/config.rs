//! Settings: the reviewer's own (who signs, with which key, where comments go) and the repository's.

use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::Error;
use crate::repo::{Repo, git_config};

/// Lines of context kept on each side of an anchored range, unless the repository sets another number.
const CONTEXT_LINES_DEFAULT: usize = 3;

/// The reviewer's settings, from `$XDG_CONFIG_HOME/glossator/config.toml`.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct UserFile {
    /// Name stamps are signed under; default: git's `user.email`.
    reviewer: Option<String>,
    /// SSH key that signs stamps (private key, or `.pub` of a key held by ssh-agent); default: git's
    /// `user.signingkey` when it is a path, else `~/.ssh/id_ed25519`.
    signing_key: Option<PathBuf>,
    /// Folder for local data (comments); default: `$XDG_DATA_HOME/glossator`.
    data_dir: Option<PathBuf>,
    /// Command that serves a repository's book locally, by repository path: `"~/git/book" = ["just", "serve"]`.
    /// Kept here, not in the repository, so a cloned repository cannot choose what runs.
    preview: Option<std::collections::BTreeMap<PathBuf, Vec<String>>>,
}

/// The repository's settings, from `.glossator/config.toml`.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RepoFile {
    /// Lines of context an anchor keeps on each side of its range.
    context_lines: Option<usize>,
    /// Paths left out of coverage: `dir/` for a folder, `*.ext` for an extension, else an exact path.
    ignore: Option<Vec<String>>,
    /// Fact files, `[facts]`.
    facts: Option<FactsTable>,
}

/// `[facts]` of the repository's settings.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FactsTable {
    /// The fact files, as patterns relative to the repository root: `spec/*.kdl`.
    files: Vec<String>,
}

/// Settings in effect for one repository.
#[derive(Clone, Debug)]
pub struct Config {
    /// Name stamps are signed under.
    pub reviewer: Option<String>,
    /// SSH key that signs stamps.
    pub signing_key: PathBuf,
    /// Folder for local data.
    pub data_dir: PathBuf,
    /// Lines of context an anchor keeps on each side.
    pub context_lines: usize,
    /// Paths left out of coverage.
    pub ignore: Vec<String>,
    /// The fact files, as patterns relative to the repository root; empty when none are configured.
    pub fact_files: Vec<String>,
    /// Command that serves this repository's book locally, from the user's settings.
    pub preview: Option<Vec<String>>,
}

fn read_toml<T: for<'de> Deserialize<'de> + Default>(path: &Path) -> Result<T, Error> {
    match std::fs::read_to_string(path) {
        Ok(text) => toml::from_str(&text).map_err(|source| Error::Config {
            path: path.to_path_buf(),
            source,
        }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(e) => Err(Error::Io {
            path: path.to_path_buf(),
            source: e,
        }),
    }
}

fn xdg(var: &str, fallback: &str) -> PathBuf {
    std::env::var_os(var)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(fallback)))
        .unwrap_or_else(|| PathBuf::from(fallback))
}

fn expand_home(path: PathBuf) -> PathBuf {
    match (path.strip_prefix("~"), std::env::var_os("HOME")) {
        (Ok(rest), Some(home)) => PathBuf::from(home).join(rest),
        _ => path,
    }
}

impl Config {
    /// Settings for `repo`: the user's file, then the repository's, then git's config for what both leave open.
    ///
    /// # Errors
    ///
    /// [`Error::Config`] when a settings file does not parse, [`Error::Io`] when it cannot be read.
    pub fn load(repo: &Repo) -> Result<Self, Error> {
        let user: UserFile =
            read_toml(&xdg("XDG_CONFIG_HOME", ".config").join("glossator/config.toml"))?;
        let local: RepoFile = read_toml(&repo.dir().join("config.toml"))?;
        let root = std::fs::canonicalize(repo.root()).unwrap_or_else(|_| repo.root().to_path_buf());
        let preview = user
            .preview
            .unwrap_or_default()
            .into_iter()
            .find_map(|(path, cmd)| {
                let path = expand_home(path);
                let path = std::fs::canonicalize(&path).unwrap_or(path);
                (path == root && !cmd.is_empty()).then_some(cmd)
            });
        let signing_key = user
            .signing_key
            .or_else(|| {
                git_config(repo.root(), "user.signingkey")
                    .filter(|k| !k.starts_with("key::"))
                    .map(PathBuf::from)
            })
            .unwrap_or_else(|| PathBuf::from("~/.ssh/id_ed25519"));
        Ok(Self {
            reviewer: user
                .reviewer
                .or_else(|| git_config(repo.root(), "user.email")),
            signing_key: expand_home(signing_key),
            data_dir: user.data_dir.map_or_else(
                || xdg("XDG_DATA_HOME", ".local/share").join("glossator"),
                expand_home,
            ),
            context_lines: local.context_lines.unwrap_or(CONTEXT_LINES_DEFAULT),
            ignore: local.ignore.unwrap_or_default(),
            fact_files: local.facts.map(|facts| facts.files).unwrap_or_default(),
            preview,
        })
    }

    /// Whether coverage leaves `rel` out: the glossator folder always, and what the repository's `ignore` names.
    #[must_use]
    pub fn ignored(&self, rel: &str) -> bool {
        rel.starts_with(&format!("{}/", crate::repo::DIR))
            || self.ignore.iter().any(|p| {
                if let Some(dir) = p.strip_suffix('/') {
                    rel.starts_with(&format!("{dir}/"))
                } else if let Some(ext) = p.strip_prefix("*.") {
                    rel.ends_with(&format!(".{ext}"))
                } else {
                    rel == p
                }
            })
    }
}
