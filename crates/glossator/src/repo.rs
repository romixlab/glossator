//! The git repository the reviewed files live in.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::Error;

/// Folder in the repository root that holds stamps, trusted keys and the repository's settings.
pub(crate) const DIR: &str = ".glossator";

/// A git repository, found from a path inside it.
#[derive(Clone, Debug)]
pub struct Repo {
    root: PathBuf,
}

impl Repo {
    /// The repository holding `path`: the nearest folder upwards with a `.git` folder or file.
    ///
    /// # Errors
    ///
    /// [`Error::NotInRepo`] when there is none, [`Error::Io`] when `path` does not exist.
    pub fn discover(path: &Path) -> Result<Self, Error> {
        let abs = std::fs::canonicalize(path).map_err(Error::io(path))?;
        let mut dir = if abs.is_dir() {
            abs.as_path()
        } else {
            abs.parent().unwrap_or(&abs)
        };
        loop {
            if dir.join(".git").exists() {
                return Ok(Self {
                    root: dir.to_path_buf(),
                });
            }
            dir = dir.parent().ok_or_else(|| Error::NotInRepo {
                path: abs.clone(),
                root: None,
            })?;
        }
    }

    /// The repository's root folder.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The repository's glossator folder.
    #[must_use]
    pub fn dir(&self) -> PathBuf {
        self.root.join(DIR)
    }

    /// `path` relative to the root, with `/` separators.
    ///
    /// # Errors
    ///
    /// [`Error::NotInRepo`] when `path` is outside the repository, [`Error::Io`] when it does not exist.
    pub fn relative(&self, path: &Path) -> Result<String, Error> {
        let abs = std::fs::canonicalize(path).map_err(Error::io(path))?;
        let Ok(rel) = abs.strip_prefix(&self.root) else {
            return Err(Error::NotInRepo {
                path: abs.clone(),
                root: Some(self.root.clone()),
            });
        };
        Ok(rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/"))
    }

    /// The lines of a file, by its path relative to the root.
    ///
    /// # Errors
    ///
    /// [`Error::Io`] when it cannot be read, [`Error::NotText`] when it is not UTF-8.
    pub fn read_lines(&self, rel: &str) -> Result<Vec<String>, Error> {
        let path = self.root.join(rel);
        let bytes = std::fs::read(&path).map_err(Error::io(&path))?;
        let Ok(text) = String::from_utf8(bytes) else {
            return Err(Error::NotText { path });
        };
        Ok(split_lines(&text))
    }

    /// Files git tracks, relative to the root.
    ///
    /// # Errors
    ///
    /// [`Error::Tool`] when git fails.
    pub fn tracked_files(&self) -> Result<Vec<String>, Error> {
        let out = Command::new("git")
            .arg("-C")
            .arg(&self.root)
            .args(["ls-files", "-z"])
            .output()
            .map_err(|e| Error::Tool {
                tool: "git ls-files".to_owned(),
                detail: e.to_string(),
            })?;
        if !out.status.success() {
            return Err(Error::Tool {
                tool: "git ls-files".to_owned(),
                detail: String::from_utf8_lossy(&out.stderr).trim().to_owned(),
            });
        }
        Ok(String::from_utf8_lossy(&out.stdout)
            .split('\0')
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect())
    }
}

/// A text's lines as an editor numbers them: `\n` or `\r\n` ends a line, a final newline adds none.
#[must_use]
pub fn split_lines(text: &str) -> Vec<String> {
    text.lines().map(str::to_owned).collect()
}

/// Output of `git config --get KEY` in `dir`, if set.
pub(crate) fn git_config(dir: &Path, key: &str) -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["config", "--get", key])
        .output()
        .ok()?;
    let value = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    (out.status.success() && !value.is_empty()).then_some(value)
}
