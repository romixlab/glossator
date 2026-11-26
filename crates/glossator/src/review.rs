//! What a book shows of its review: per page, how much is proofread, the state of each section and the runs of
//! read and stale lines.
//!
//! Only stamps with a valid signature from a trusted key count, so building the export checks the signatures.
//! Reviewers, keys and signatures stay out of it: they are in the repository's git history.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::Error;
use crate::book::{Book, headings};
use crate::comment::Comment;
use crate::marks::{FileMarks, LineState};
use crate::repo::Repo;
use crate::sign::{Trust, Verdict};
use crate::stamp;

/// Version of the export's format; a reader skips a format it does not know.
pub(crate) const FORMAT: u32 = 1;

/// The review of a book's pages.
#[derive(Clone, Debug, Serialize)]
pub struct Review {
    /// Version of the format, 1.
    pub format: u32,
    /// By page path relative to the docs folder, as the site knows it.
    pub pages: BTreeMap<String, PageReview>,
}

/// The review of one page.
#[derive(Clone, Debug, Serialize)]
pub struct PageReview {
    /// Lines with text.
    pub lines: usize,
    /// Lines a valid stamp covers as they are now.
    pub read: usize,
    /// Stamped lines changed since.
    pub stale: usize,
    /// Date of the newest stamp that still covers a line, `YYYY-MM-DD`.
    pub reviewed: Option<String>,
    /// The page's sections in order; sections without text are left out.
    pub sections: Vec<Section>,
    /// The read and the stale lines, as runs in order; a blank line joins a run, an unread line ends it.
    pub runs: Vec<Run>,
}

/// Neighbouring lines in one state, read or stale, with blank lines between them.
#[derive(Clone, Debug, Serialize)]
pub struct Run {
    /// First line with text, 1-based.
    pub from: usize,
    /// Last line with text, 1-based.
    pub to: usize,
    /// `read` or `stale`.
    pub state: RunState,
    /// Date of the newest stamp that still covers one of its lines, `YYYY-MM-DD`.
    pub reviewed: Option<String>,
}

/// The state of a run's lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum RunState {
    /// A valid stamp covers them as they are now.
    Read,
    /// Changed since their stamp.
    Stale,
}

/// A part of a page: the lines from one heading (below the title) to the next, or before the first.
#[derive(Clone, Debug, Serialize)]
pub struct Section {
    /// The heading's id on the site; `None` for the part under the page title.
    pub id: Option<String>,
    /// First line, 1-based.
    pub line: usize,
    /// How much of it is read.
    pub state: SectionState,
    /// Date of the newest stamp that still covers one of its lines, `YYYY-MM-DD`.
    pub reviewed: Option<String>,
}

/// How much of a section is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum SectionState {
    /// Every line with text.
    Read,
    /// Some lines, none stale.
    Partial,
    /// Some lines changed since their stamp.
    Stale,
    /// No line.
    Unread,
}

impl SectionState {
    fn of(states: &[LineState]) -> Option<Self> {
        let count = |s| states.iter().filter(|&&x| x == s).count();
        let (read, stale, unread) = (
            count(LineState::Read),
            count(LineState::Stale),
            count(LineState::Unread),
        );
        match (read, stale, unread) {
            (0, 0, 0) => None,
            (_, 1.., _) => Some(Self::Stale),
            (0, 0, _) => Some(Self::Unread),
            (_, 0, 0) => Some(Self::Read),
            _ => Some(Self::Partial),
        }
    }
}

impl Book {
    /// The review of every page of the book; pages missing from the repository are left out.
    ///
    /// # Errors
    ///
    /// The errors of reading the pages and their stamps.
    pub fn review(&self, repo: &Repo) -> Result<Review, Error> {
        let trust = stamp::trust(repo)?;
        let mut pages = BTreeMap::new();
        for rel in self.pages() {
            let Ok(text) = repo.read_lines(rel) else {
                continue;
            };
            let page = page_review(repo, &trust, rel, &text)?;
            pages.insert(self.site_relative(rel).to_owned(), page);
        }
        Ok(Review {
            format: FORMAT,
            pages,
        })
    }
}

fn page_review(
    repo: &Repo,
    trust: &Trust,
    rel: &str,
    text: &[String],
) -> Result<PageReview, Error> {
    let no_comments: [Comment; 0] = [];
    let marks = FileMarks::compute(rel, text, &stamp::load(repo, rel)?, trust, &no_comments)?;
    let states = marks.states();
    let starts: Vec<(Option<String>, usize)> = std::iter::once((None, 1))
        .chain(
            headings(text)
                .into_iter()
                .filter(|h| h.level > 1)
                .map(|h| (Some(h.id), h.line)),
        )
        .collect();
    let mut sections = Vec::new();
    for (i, (id, line)) in starts.iter().enumerate() {
        let end = starts.get(i + 1).map_or(states.len(), |(_, next)| next - 1);
        let lines = states.get(line - 1..end).unwrap_or_default();
        if let Some(state) = SectionState::of(lines) {
            sections.push(Section {
                id: id.clone(),
                line: *line,
                state,
                reviewed: newest(&marks, |(a, b)| a <= end && b >= *line),
            });
        }
    }
    let runs = runs(states)
        .into_iter()
        .map(|(from, to, state)| Run {
            from,
            to,
            state,
            reviewed: newest(&marks, |(a, b)| a <= to && b >= from),
        })
        .collect();
    let reviewed = newest(&marks, |_| true);
    Ok(PageReview {
        lines: marks.summary.lines,
        read: marks.summary.read,
        stale: marks.summary.stale,
        reviewed,
        sections,
        runs,
    })
}

/// `(first, last, state)` of each run of read or stale lines, 1-based; blank lines join a run.
fn runs(states: &[LineState]) -> Vec<(usize, usize, RunState)> {
    let mut out: Vec<(usize, usize, RunState)> = Vec::new();
    let mut open = false;
    for (i, s) in states.iter().enumerate() {
        let state = match s {
            LineState::Blank => continue,
            LineState::Unread => {
                open = false;
                continue;
            }
            LineState::Read => RunState::Read,
            LineState::Stale => RunState::Stale,
        };
        match out.last_mut() {
            Some(last) if open && last.2 == state => last.1 = i + 1,
            _ => out.push((i + 1, i + 1, state)),
        }
        open = true;
    }
    out
}

/// Day of the newest valid stamp with lines kept whose span `covers` accepts.
fn newest(marks: &FileMarks, covers: impl Fn((usize, usize)) -> bool) -> Option<String> {
    marks
        .stamps
        .iter()
        .filter(|s| s.verdict == Verdict::Valid && s.kept > 0 && s.span.is_some_and(&covers))
        .filter_map(|s| s.at.get(..10))
        .max()
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blank_lines_join_a_run_and_unread_lines_end_it() {
        use LineState::{Blank as B, Read as R, Stale as S, Unread as U};
        assert_eq!(
            runs(&[R, B, R, S, U, R, B, B, R, B]),
            [
                (1, 3, RunState::Read),
                (4, 4, RunState::Stale),
                (6, 9, RunState::Read)
            ]
        );
        assert_eq!(runs(&[U, B]), []);
    }
}
