//! What `comment ls`, `status`, `book` and `verify` print.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::ExitCode;

use glossator::Error;
use glossator::anchor::line_hashes;
use glossator::book::Book;
use glossator::comment::{self, Comment};
use glossator::marks::{FileMarks, Summary};
use glossator::repo::Repo;
use glossator::sign::Verdict;
use glossator::stamp::{self, Stamp};

use crate::{BookCmd, DIM, ERROR, Fail, ID, READ, STALE, open_cwd, paint};

/// How a report is printed.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Format {
    /// For people, coloured where the output allows.
    Text,
    /// One JSON value, for editors and scripts.
    Json,
}

impl Format {
    pub(crate) fn json_if(json: bool) -> Self {
        if json { Self::Json } else { Self::Text }
    }
}

pub(crate) fn json(
    out: &mut impl std::io::Write,
    value: &impl serde::Serialize,
) -> Result<(), Fail> {
    serde_json::to_writer(&mut *out, value)?;
    writeln!(out)?;
    Ok(())
}

/// Repository-relative prefixes for paths named on the command line; empty means everything.
fn prefixes(repo: &Repo, paths: &[PathBuf]) -> Result<Vec<String>, Error> {
    paths.iter().map(|p| repo.relative(p)).collect()
}

fn under(rel: &str, prefixes: &[String]) -> bool {
    prefixes.is_empty()
        || prefixes
            .iter()
            .any(|p| p.is_empty() || rel == p || rel.starts_with(&format!("{p}/")))
}

/// A comment and where it is now.
#[derive(serde::Serialize)]
struct CommentRow<'a> {
    id: &'a str,
    path: &'a str,
    span: Option<(usize, usize)>,
    changed: bool,
    /// The lines as they were when it was written.
    quote: &'a [String],
    text: &'a str,
    at: &'a str,
    done: bool,
}

impl CommentRow<'_> {
    fn line(&self) -> String {
        let place = match self.span {
            Some((a, b)) if a == b => format!("{}:{a}", self.path),
            Some((a, b)) => format!("{}:{a}-{b}", self.path),
            None => format!("{} (its lines are gone)", self.path),
        };
        let mut notes = Vec::new();
        if self.changed && self.span.is_some() {
            notes.push(paint(STALE, "changed since"));
        }
        if self.done {
            notes.push(paint(DIM, "done"));
        }
        let notes = if notes.is_empty() {
            String::new()
        } else {
            format!(" ({})", notes.join(", "))
        };
        let quote: Vec<String> = self
            .quote
            .iter()
            .map(|l| format!("\n  {}", paint(DIM, format!("> {l}"))))
            .collect();
        let quote = quote.concat();
        format!(
            "- {} {place}{notes}: {}{quote}",
            paint(ID, self.id),
            self.text
        )
    }
}

/// Comments with where their lines are now, file by file.
fn locate<'a>(repo: &Repo, comments: &'a [Comment]) -> Result<Vec<CommentRow<'a>>, Error> {
    let mut by_file: BTreeMap<&str, Vec<&Comment>> = BTreeMap::new();
    for c in comments {
        by_file.entry(&c.path).or_default().push(c);
    }
    let mut rows = Vec::new();
    for (path, list) in by_file {
        let current = repo.read_lines(path).map(|t| line_hashes(&t)).ok();
        for c in list {
            let loc = current.as_ref().map(|h| c.anchor.locate(h)).transpose()?;
            rows.push(CommentRow {
                id: &c.id,
                path: &c.path,
                span: loc.as_ref().and_then(|l| l.span),
                changed: loc.as_ref().is_some_and(|l| !l.intact()),
                quote: &c.quote,
                text: &c.text,
                at: &c.at,
                done: c.done,
            });
        }
    }
    Ok(rows)
}

pub(crate) fn comments(
    out: &mut impl std::io::Write,
    paths: &[PathBuf],
    all: bool,
    format: Format,
) -> Result<(), Fail> {
    let (repo, config) = open_cwd()?;
    let prefixes = prefixes(&repo, paths)?;
    let comments: Vec<Comment> = comment::all(&repo, &config)?
        .into_iter()
        .filter(|c| (all || !c.done) && under(&c.path, &prefixes))
        .collect();
    let rows = locate(&repo, &comments)?;
    if format == Format::Json {
        return json(out, &rows);
    }
    if rows.is_empty() {
        writeln!(
            out,
            "{}",
            paint(
                DIM,
                if all {
                    "no comments"
                } else {
                    "no open comments"
                }
            )
        )?;
    }
    for r in &rows {
        writeln!(out, "{}", r.line())?;
    }
    Ok(())
}

/// One file's line of `status`.
#[derive(serde::Serialize)]
struct FileRow {
    path: String,
    summary: Summary,
    // spirit-level: allow(exact-units-quantity) a JSON field for editors and scripts, rounded for display only
    read_percent: f64,
    open_comments: usize,
}

/// Which files `status` lists; the total always covers every tracked text file under the paths.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Scope {
    /// Files with stamps or open comments.
    Touched,
    /// Every file.
    All,
    /// The book's pages, every one, in reading order; the total covers them only.
    Book,
}

/// Coverage of the repository's tracked text files under `prefixes`.
struct Coverage {
    files: Vec<FileRow>,
    total: Summary,
    untouched: usize,
}

fn coverage(prefixes: &[String], scope: Scope) -> Result<Coverage, Fail> {
    let (repo, config) = open_cwd()?;
    let trust = stamp::trust(&repo)?;
    let comments = comment::all(&repo, &config)?;
    let mut cov = Coverage {
        files: Vec::new(),
        total: Summary::default(),
        untouched: 0,
    };
    let files = if scope == Scope::Book {
        Book::load(&repo)?.pages().to_vec()
    } else {
        repo.tracked_files()?
    };
    for rel in files
        .into_iter()
        .filter(|r| !config.ignored(r) && under(r, prefixes))
    {
        let Ok(text) = repo.read_lines(&rel) else {
            continue;
        };
        let stamps = stamp::load(&repo, &rel)?;
        let marks = FileMarks::compute(&rel, &text, &stamps, &trust, &comments)?;
        cov.total.add(&marks.summary);
        let open_comments = marks.comments.iter().filter(|c| !c.done).count();
        if scope != Scope::Touched || !stamps.is_empty() || open_comments > 0 {
            cov.files.push(FileRow {
                path: rel,
                read_percent: marks.summary.read_percent(),
                summary: marks.summary,
                open_comments,
            });
        } else {
            cov.untouched += 1;
        }
    }
    Ok(cov)
}

fn status_row(
    out: &mut impl std::io::Write,
    s: &Summary,
    open: usize,
    name: &str,
) -> Result<(), Fail> {
    let pct = format!("{:>5.0}%", s.read_percent());
    let pct = if s.read == s.lines {
        paint(READ, pct)
    } else {
        pct
    };
    let stale = format!("{:>6}", s.stale);
    let stale = if s.stale > 0 {
        paint(STALE, stale)
    } else {
        stale
    };
    writeln!(
        out,
        "{pct} {stale} {:>6} {:>6} {open:>8}  {name}",
        s.unread, s.lines
    )?;
    Ok(())
}

pub(crate) fn status(
    out: &mut impl std::io::Write,
    paths: &[PathBuf],
    scope: Scope,
    format: Format,
) -> Result<(), Fail> {
    let (repo, _) = open_cwd()?;
    let cov = coverage(&prefixes(&repo, paths)?, scope)?;
    if format == Format::Json {
        let total = serde_json::json!({"files": cov.files, "total": cov.total, "read_percent": cov.total.read_percent()});
        return json(out, &total);
    }
    let head = format!(
        "{:>6} {:>6} {:>6} {:>6} {:>8}  file",
        "read", "stale", "unread", "lines", "comments"
    );
    writeln!(out, "{}", paint(DIM, head))?;
    for f in &cov.files {
        status_row(out, &f.summary, f.open_comments, &f.path)?;
    }
    let open_total: usize = cov.files.iter().map(|f| f.open_comments).sum();
    status_row(out, &cov.total, open_total, &paint(DIM, "total"))?;
    let hint = match cov.untouched {
        0 => None,
        1 => Some("1 file nobody stamped is in the total: --all lists it".to_owned()),
        n => Some(format!(
            "{n} files nobody stamped are in the total: --all lists them"
        )),
    };
    if let Some(hint) = hint {
        writeln!(out, "{}", paint(DIM, hint))?;
    }
    Ok(())
}

/// Prints what `book` asks for: a page relative to the repository root, an address, or the review export.
pub(crate) fn book(out: &mut impl std::io::Write, cmd: BookCmd) -> Result<ExitCode, Fail> {
    let (repo, config) = open_cwd()?;
    let book = Book::load(&repo)?;
    match cmd {
        BookCmd::Export => json(out, &book.review(&repo)?)?,
        BookCmd::Url { file, line, json } => book_url(
            out,
            (&repo, &config, &book),
            &file,
            line,
            Format::json_if(json),
        )?,
        step => writeln!(out, "{}", book_step(&repo, &config, &book, step)?)?,
    }
    Ok(ExitCode::SUCCESS)
}

/// The page a step through the book reaches.
fn book_step<'a>(
    repo: &Repo,
    config: &glossator::config::Config,
    book: &'a Book,
    step: BookCmd,
) -> Result<&'a str, Fail> {
    Ok(match step {
        BookCmd::Next { file } => book.next(&repo.relative(&file)?)?,
        BookCmd::Prev { file } => book.prev(&repo.relative(&file)?)?,
        BookCmd::Unread { file } => book.next_unread(repo, config, &repo.relative(&file)?)?,
        BookCmd::Export | BookCmd::Url { .. } => {
            unreachable!("book() prints export and url itself")
        }
    })
}

/// Prints where `file` is shown: the address to open, or both with the preview's state and command as JSON.
fn book_url(
    out: &mut impl std::io::Write,
    (repo, config, book): (&Repo, &glossator::config::Config, &Book),
    file: &std::path::Path,
    line: Option<usize>,
    format: Format,
) -> Result<(), Fail> {
    let rel = repo.relative(file)?;
    let urls = book.urls(&rel, &repo.read_lines(&rel)?, line)?;
    if format == Format::Json {
        let value = serde_json::json!({"local": urls.local, "site": urls.site, "served": urls.served, "preview": config.preview});
        self::json(out, &value)?;
    } else {
        let url = if urls.served {
            &urls.local
        } else {
            urls.site.as_ref().unwrap_or(&urls.local)
        };
        writeln!(out, "{url}")?;
    }
    Ok(())
}

/// One stamp's line of `verify --json`.
#[derive(serde::Serialize)]
struct VerifyRow<'a> {
    id: String,
    path: &'a str,
    reviewer: &'a str,
    at: &'a str,
    verdict: Verdict,
}

pub(crate) fn verify(out: &mut impl std::io::Write, format: Format) -> Result<ExitCode, Fail> {
    let (repo, _) = open_cwd()?;
    let trust = stamp::trust(&repo)?;
    let stamps: Vec<(Stamp, Verdict)> = stamp::all(&repo)?
        .into_iter()
        .map(|s| {
            let v = s.verify(&trust);
            (s, v)
        })
        .collect();
    let bad = stamps.iter().filter(|(_, v)| *v != Verdict::Valid).count();
    if format == Format::Json {
        let rows: Vec<VerifyRow> = stamps
            .iter()
            .map(|(s, v)| VerifyRow {
                id: s.id(),
                path: &s.body.path,
                reviewer: &s.body.reviewer,
                at: &s.body.at,
                verdict: *v,
            })
            .collect();
        json(out, &rows)?;
    } else {
        for (s, v) in stamps.iter().filter(|(_, v)| *v != Verdict::Valid) {
            let why = match v {
                Verdict::Untrusted => "key or name not in .glossator/allowed_signers",
                _ => "signature does not match the stamp",
            };
            let (id, path, who) = (paint(ID, s.id()), &s.body.path, &s.body.reviewer);
            writeln!(out, "{} {id} {path} by {who}: {why}", paint(ERROR, "bad"))?;
        }
        writeln!(
            out,
            "{} stamps, {} valid, {bad} not",
            stamps.len(),
            stamps.len() - bad
        )?;
    }
    Ok(if bad == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}
