//! Review comments: notes on a line range for whoever fixes the text, kept on this PC only.
//!
//! Comments are not in the repository. Each repository gets a folder under the data folder, named after its root
//! path, holding `comments.jsonl`: one event per line, a comment added or marked done.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::Error;
use crate::anchor::{Anchor, hex};
use crate::config::Config;
use crate::repo::Repo;
use crate::stamp::{append_record, read_records};

/// Hex digits of a comment's id.
const ID_HEX: usize = 8;

/// One line of the comments file.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "kebab-case")]
enum Event {
    Add {
        id: String,
        path: String,
        anchor: Anchor,
        text: String,
        at: String,
    },
    Done {
        id: String,
        at: String,
    },
}

/// A comment and whether it was dealt with.
#[derive(Clone, Debug, Serialize)]
pub struct Comment {
    /// Short id.
    pub id: String,
    /// File, relative to the repository root.
    pub path: String,
    /// The range it is about.
    #[serde(skip)]
    pub anchor: Anchor,
    /// What to fix.
    pub text: String,
    /// When it was written, RFC 3339 UTC.
    pub at: String,
    /// Marked done.
    pub done: bool,
}

/// The comments file of `repo`.
#[must_use]
fn file_of(repo: &Repo, config: &Config) -> PathBuf {
    let root = repo.root().to_string_lossy();
    let name = repo
        .root()
        .file_name()
        .map_or_else(|| "root".into(), |n| n.to_string_lossy());
    let tag = &hex(&Sha256::digest(root.as_bytes()))[..ID_HEX];
    config
        .data_dir
        .join("repos")
        .join(format!("{name}-{tag}"))
        .join("comments.jsonl")
}

/// Every comment of the repository, oldest first.
///
/// # Errors
///
/// [`Error::Io`] when the file cannot be read, [`Error::Record`] when a line does not parse.
pub fn all(repo: &Repo, config: &Config) -> Result<Vec<Comment>, Error> {
    let mut out: Vec<Comment> = Vec::new();
    for event in read_records::<Event>(&file_of(repo, config))? {
        match event {
            Event::Add {
                id,
                path,
                anchor,
                text,
                at,
            } => out.push(Comment {
                id,
                path,
                anchor,
                text,
                at,
                done: false,
            }),
            Event::Done { id, .. } => out
                .iter_mut()
                .filter(|c| c.id == id)
                .for_each(|c| c.done = true),
        }
    }
    Ok(out)
}

/// Adds a comment on lines `first..=last` of `rel`.
///
/// # Errors
///
/// [`Error::Range`] for a bad range, and the errors of reading the file and writing the event.
pub fn add(
    repo: &Repo,
    config: &Config,
    rel: &str,
    first: usize,
    last: usize,
    text: &str,
    at: jiff::Timestamp,
) -> Result<Comment, Error> {
    let lines = repo.read_lines(rel)?;
    let anchor = Anchor::take(&lines, first, last, config.context_lines)?;
    let at = at.round(jiff::Unit::Second).unwrap_or(at).to_string();
    let id = hex(&Sha256::digest(
        format!("{rel}\n{first}-{last}\n{}\n{at}\n{text}", anchor.hash).as_bytes(),
    ))[..ID_HEX]
        .to_owned();
    let event = Event::Add {
        id: id.clone(),
        path: rel.to_owned(),
        anchor: anchor.clone(),
        text: text.to_owned(),
        at: at.clone(),
    };
    append_record(&file_of(repo, config), &event)?;
    Ok(Comment {
        id,
        path: rel.to_owned(),
        anchor,
        text: text.to_owned(),
        at,
        done: false,
    })
}

/// Marks comments done, by id or a unique start of one.
///
/// # Errors
///
/// [`Error::NoComment`] when an id matches no open comment or more than one, and the errors of the file.
pub fn done(
    repo: &Repo,
    config: &Config,
    ids: &[String],
    at: jiff::Timestamp,
) -> Result<Vec<String>, Error> {
    let open: Vec<Comment> = all(repo, config)?.into_iter().filter(|c| !c.done).collect();
    let mut found = Vec::new();
    for want in ids {
        let hits: Vec<&Comment> = open
            .iter()
            .filter(|c| c.id.starts_with(want.as_str()))
            .collect();
        match hits.as_slice() {
            [c] => found.push(c.id.clone()),
            _ => return Err(Error::NoComment(want.clone())),
        }
    }
    for id in &found {
        append_record(
            &file_of(repo, config),
            &Event::Done {
                id: id.clone(),
                at: at.round(jiff::Unit::Second).unwrap_or(at).to_string(),
            },
        )?;
    }
    Ok(found)
}
