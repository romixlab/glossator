//! Review comments: notes on a line range for whoever fixes the text, kept on this PC only.
//!
//! Comments are not in the repository. Each repository gets a folder under the data folder, named after its root
//! path, holding `comments/<UTC quarter hour>.jsonl`: one file per 15 minutes comments were written in, one event
//! per line, a comment added (with the lines it is about, as they were) or marked done. A comment's done mark goes
//! into its own file, so a batch whose comments are all dealt with can be deleted whole. An older `comments.jsonl` beside the folder
//! is still read.

use std::path::{Path, PathBuf};
use std::time::Duration;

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
        /// The lines it is about, as they were when it was written.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        quote: Vec<String>,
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
    /// The lines it is about, as they were when it was written; empty for comments from before quotes.
    pub quote: Vec<String>,
    /// What to fix.
    pub text: String,
    /// When it was written, RFC 3339 UTC.
    pub at: String,
    /// Marked done.
    pub done: bool,
    /// The file it is in, where its done mark goes.
    #[serde(skip)]
    file: PathBuf,
}

/// The comments folder of `repo`.
#[must_use]
fn dir_of(repo: &Repo, config: &Config) -> PathBuf {
    let root = repo.root().to_string_lossy();
    let name = repo
        .root()
        .file_name()
        .map_or_else(|| "root".into(), |n| n.to_string_lossy());
    let tag = &hex(&Sha256::digest(root.as_bytes()))[..ID_HEX];
    config.data_dir.join("repos").join(format!("{name}-{tag}"))
}

/// The span of time whose comments one file holds; whole minutes.
const BATCH: Duration = Duration::from_mins(15);

/// The file of comments written at `at` (RFC 3339 UTC), by its quarter hour: 05:52:05 goes into
/// `comments/2026-11-26T05-45.jsonl`.
fn batch_file(dir: &Path, at: &str) -> PathBuf {
    let name = match (
        at.get(..14),
        at.get(14..16).and_then(|m| m.parse::<u64>().ok()),
    ) {
        (Some(hour), Some(min)) => {
            let batch = BATCH.as_secs() / 60;
            format!("{}{:02}", hour.replace(':', "-"), min / batch * batch)
        }
        _ => at.replace(':', "-"),
    };
    dir.join("comments").join(format!("{name}.jsonl"))
}

/// The files holding comments, oldest first: the older single file, then the batches.
fn files(dir: &Path) -> Result<Vec<PathBuf>, Error> {
    let days = dir.join("comments");
    let mut out: Vec<PathBuf> = match std::fs::read_dir(&days) {
        Ok(entries) => entries
            .map(|e| e.map(|e| e.path()))
            .collect::<Result<_, _>>()
            .map_err(Error::io(&days))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => {
            return Err(Error::Io {
                path: days,
                source: e,
            });
        }
    };
    out.retain(|p| p.extension().is_some_and(|x| x == "jsonl"));
    out.sort();
    out.insert(0, dir.join("comments.jsonl"));
    Ok(out)
}

/// Every comment of the repository, oldest first.
///
/// # Errors
///
/// [`Error::Io`] when a file cannot be read, [`Error::Record`] when a line does not parse.
pub fn all(repo: &Repo, config: &Config) -> Result<Vec<Comment>, Error> {
    let mut out: Vec<Comment> = Vec::new();
    for file in files(&dir_of(repo, config))? {
        for event in read_records::<Event>(&file)? {
            match event {
                Event::Add {
                    id,
                    path,
                    anchor,
                    quote,
                    text,
                    at,
                } => out.push(Comment {
                    id,
                    path,
                    anchor,
                    quote,
                    text,
                    at,
                    done: false,
                    file: file.clone(),
                }),
                Event::Done { id, .. } => out
                    .iter_mut()
                    .filter(|c| c.id == id)
                    .for_each(|c| c.done = true),
            }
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
    let quote = lines[first - 1..last].to_vec();
    let event = Event::Add {
        id: id.clone(),
        path: rel.to_owned(),
        anchor: anchor.clone(),
        quote: quote.clone(),
        text: text.to_owned(),
        at: at.clone(),
    };
    let file = batch_file(&dir_of(repo, config), &at);
    append_record(&file, &event)?;
    Ok(Comment {
        id,
        path: rel.to_owned(),
        anchor,
        quote,
        text: text.to_owned(),
        at,
        done: false,
        file,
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
            [c] => found.push(*c),
            _ => return Err(Error::NoComment(want.clone())),
        }
    }
    for c in &found {
        append_record(
            &c.file,
            &Event::Done {
                id: c.id.clone(),
                at: at.round(jiff::Unit::Second).unwrap_or(at).to_string(),
            },
        )?;
    }
    Ok(found.into_iter().map(|c| c.id.clone()).collect())
}
