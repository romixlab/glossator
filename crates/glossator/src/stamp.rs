//! Proofread stamps: signed records that a person read a line range as it was then.
//!
//! Stamps live in the repository, one JSON line each, in `.glossator/stamps/<path>.jsonl` beside nothing else,
//! so stamps of different files never touch. The folder's `.gitattributes` merges these files by union: two
//! people stamping the same file on different branches both keep their lines.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::Error;
use crate::anchor::{Anchor, hex};
use crate::config::Config;
use crate::repo::Repo;
use crate::sign::{self, ALLOWED_SIGNERS, Trust, Verdict};

/// Version of the stamp record format.
const FORMAT_VERSION: u32 = 1;

/// Hex digits of a stamp's id: the start of its signature's SHA-256.
const ID_HEX: usize = 12;

const GITATTRIBUTES: &str = "# Stamps are append-only lines: merging two branches keeps both sides' lines.\n*.jsonl merge=union\n";

/// What a stamp vouches for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// A person read the range through.
    Proofread,
}

/// The signed part of a stamp.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Body {
    /// Record format version.
    pub v: u32,
    /// File, relative to the repository root.
    pub path: String,
    /// What the stamp vouches for.
    pub kind: Kind,
    /// The range read.
    pub anchor: Anchor,
    /// Who read it: a principal of the allowed signers file.
    pub reviewer: String,
    /// The signing key, OpenSSH text.
    pub key: String,
    /// When, RFC 3339 UTC.
    pub at: String,
}

/// A stamp as stored: the body and its SSH signature.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stamp {
    /// The signed part.
    #[serde(flatten)]
    pub body: Body,
    /// SSHSIG over the body's JSON, armored.
    pub sig: String,
}

impl Stamp {
    /// Short id: the start of the signature's SHA-256.
    #[must_use]
    pub fn id(&self) -> String {
        hex(&Sha256::digest(self.sig.as_bytes()))[..ID_HEX].to_owned()
    }

    /// Whether the signature holds and the signer may sign as the reviewer.
    #[must_use]
    pub fn verify(&self, trust: &Trust) -> Verdict {
        match serde_json::to_vec(&self.body) {
            Ok(msg) => trust.verify(&self.body.reviewer, &self.body.key, &msg, &self.sig),
            Err(_) => Verdict::BadSignature,
        }
    }
}

/// Where the stamps of `rel` are kept.
#[must_use]
fn file_of(repo: &Repo, rel: &str) -> PathBuf {
    repo.dir().join("stamps").join(format!("{rel}.jsonl"))
}

/// The repository's trusted signers.
///
/// # Errors
///
/// As [`Trust::load`].
pub fn trust(repo: &Repo) -> Result<Trust, Error> {
    Trust::load(&repo.dir().join(ALLOWED_SIGNERS))
}

/// Stamps of one file, oldest first.
///
/// # Errors
///
/// [`Error::Io`] when the file cannot be read, [`Error::Record`] when a line does not parse.
pub fn load(repo: &Repo, rel: &str) -> Result<Vec<Stamp>, Error> {
    read_records(&file_of(repo, rel))
}

pub(crate) fn read_records<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<Vec<T>, Error> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => {
            return Err(Error::Io {
                path: path.to_path_buf(),
                source: e,
            });
        }
    };
    text.lines()
        .enumerate()
        .filter(|(_, l)| !l.trim().is_empty())
        .map(|(n, l)| {
            serde_json::from_str(l).map_err(|source| Error::Record {
                path: path.to_path_buf(),
                line: n + 1,
                source,
            })
        })
        .collect()
}

pub(crate) fn append_record<T: Serialize>(path: &Path, record: &T) -> Result<(), Error> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(Error::io(dir))?;
    }
    let mut line = serde_json::to_string(record)?;
    line.push('\n');
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .and_then(|mut f| f.write_all(line.as_bytes()))
        .map_err(Error::io(path))
}

/// What [`add`] did besides writing the stamp.
#[derive(Debug)]
pub struct Added {
    /// The new stamp.
    pub stamp: Stamp,
    /// The signer's key was added to the allowed signers file, which did not list it.
    pub trusted_key: bool,
}

/// Stamps lines `first..=last` of `rel` as proofread now by the configured reviewer, signed with their key.
///
/// The first stamp by a key the allowed signers file does not list adds it there: the file is the trust root,
/// and its changes show in the repository's history like any other.
///
/// # Errors
///
/// [`Error::Range`] for a bad range, [`Error::Tool`] when no reviewer is set or signing fails, and the errors
/// of reading the file and writing the stamp.
pub fn add(
    repo: &Repo,
    config: &Config,
    rel: &str,
    first: usize,
    last: usize,
    at: jiff::Timestamp,
) -> Result<Added, Error> {
    let reviewer = config.reviewer.clone().ok_or_else(|| Error::Tool {
        tool: "reviewer".to_owned(),
        detail:
            "no reviewer: set `reviewer` in ~/.config/glossator/config.toml or git's user.email"
                .to_owned(),
    })?;
    let text = repo.read_lines(rel)?;
    let key = sign::public_key(&config.signing_key)?;
    let body = Body {
        v: FORMAT_VERSION,
        path: rel.to_owned(),
        kind: Kind::Proofread,
        anchor: Anchor::take(&text, first, last, config.context_lines)?,
        reviewer: reviewer.clone(),
        key: {
            let mut k = key.clone();
            k.set_comment("");
            k.to_openssh().map_err(|source| Error::Key {
                what: "signing key".to_owned(),
                source,
            })?
        },
        at: at.round(jiff::Unit::Second).unwrap_or(at).to_string(),
    };
    let sig = sign::sign(&config.signing_key, &serde_json::to_vec(&body)?)?;
    let stamp = Stamp { body, sig };
    let trust = trust(repo)?;
    let trusted_key = !trust.allows(&reviewer, &key);
    if trusted_key {
        let path = repo.dir().join(ALLOWED_SIGNERS);
        let mut line = sign::allowed_signers_line(&reviewer, &key);
        line.push('\n');
        std::fs::create_dir_all(repo.dir()).map_err(Error::io(repo.dir()))?;
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .and_then(|mut f| f.write_all(line.as_bytes()))
            .map_err(Error::io(&path))?;
    }
    let attributes = repo.dir().join(".gitattributes");
    if !attributes.exists() {
        std::fs::write(&attributes, GITATTRIBUTES).map_err(Error::io(&attributes))?;
    }
    append_record(&file_of(repo, rel), &stamp)?;
    Ok(Added { stamp, trusted_key })
}

/// Every stamp in the repository with the file it belongs to.
///
/// # Errors
///
/// As [`load`].
pub fn all(repo: &Repo) -> Result<Vec<Stamp>, Error> {
    let root = repo.dir().join("stamps");
    let mut out = Vec::new();
    let mut dirs = vec![root];
    while let Some(dir) = dirs.pop() {
        let entries = match std::fs::read_dir(&dir) {
            Ok(e) => e,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => {
                return Err(Error::Io {
                    path: dir,
                    source: e,
                });
            }
        };
        for entry in entries {
            let path = entry.map_err(Error::io(&dir))?.path();
            if path.is_dir() {
                dirs.push(path);
            } else if path.extension().is_some_and(|e| e == "jsonl") {
                out.extend(read_records::<Stamp>(&path)?);
            }
        }
    }
    out.sort_by(|a, b| (&a.body.path, &a.body.at).cmp(&(&b.body.path, &b.body.at)));
    Ok(out)
}
