use std::path::PathBuf;

/// What can go wrong in glossator.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// A file could not be read or written.
    #[error("{}: {source}", path.display())]
    Io {
        /// The file.
        path: PathBuf,
        /// The cause.
        #[source]
        source: std::io::Error,
    },
    /// The path is in no git repository, or outside the one in use.
    #[error("{} is not inside a git repository{}", path.display(), root.as_ref().map(|r| format!(" at {}", r.display())).unwrap_or_default())]
    NotInRepo {
        /// The path.
        path: PathBuf,
        /// The repository it was expected in.
        root: Option<PathBuf>,
    },
    /// The file is not UTF-8 text.
    #[error("{} is not UTF-8 text", path.display())]
    NotText {
        /// The file.
        path: PathBuf,
    },
    /// A line range is empty or outside the file.
    #[error("lines {first}-{last} are not a range of a file with {len} lines")]
    Range {
        /// First line asked for, 1-based.
        first: usize,
        /// Last line asked for, 1-based.
        last: usize,
        /// Lines in the file.
        len: usize,
    },
    /// The stored hashes of an anchor are malformed.
    #[error("anchor: {0}")]
    Anchor(String),
    /// A record in a stamp or comment file does not parse.
    #[error("{}:{line}: {source}", path.display())]
    Record {
        /// The file.
        path: PathBuf,
        /// Its line, 1-based.
        line: usize,
        /// The cause.
        #[source]
        source: serde_json::Error,
    },
    /// The repository has no book, or the page asked for has no neighbour there.
    #[error("{0}")]
    Book(String),
    /// A config file does not parse.
    #[error("{}: {source}", path.display())]
    Config {
        /// The file.
        path: PathBuf,
        /// The cause.
        #[source]
        source: toml::de::Error,
    },
    /// A public key or signature does not parse.
    #[error("{what}: {source}")]
    Key {
        /// What was parsed.
        what: String,
        /// The cause.
        #[source]
        source: ssh_key::Error,
    },
    /// An outside tool (git, ssh-keygen) failed or is missing.
    #[error("{tool}: {detail}")]
    Tool {
        /// The command.
        tool: String,
        /// What it said.
        detail: String,
    },
    /// No comment has this id.
    #[error("no comment {0}")]
    NoComment(String),
    /// A record could not be serialised.
    #[error("serialise: {0}")]
    Serialise(#[from] serde_json::Error),
}

impl Error {
    pub(crate) fn io(path: impl Into<PathBuf>) -> impl FnOnce(std::io::Error) -> Self {
        let path = path.into();
        move |source| Self::Io { path, source }
    }
}
