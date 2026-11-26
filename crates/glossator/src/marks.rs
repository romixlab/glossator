//! What a file looks like to a reviewer: each line read, stale or unread, and the comments on it.

use serde::Serialize;

use crate::Error;
use crate::anchor::line_hashes;
use crate::comment::Comment;
use crate::sign::{Trust, Verdict};
use crate::stamp::Stamp;

/// Review state of one line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum LineState {
    /// Empty or whitespace only: nothing to read.
    Blank,
    /// No valid stamp covers it.
    Unread,
    /// A valid stamp covers it as it is now.
    Read,
    /// Inside a stamped range, but new or changed since the stamp.
    Stale,
}

/// A stamp as it lies on the file now.
#[derive(Clone, Debug, Serialize)]
pub struct StampMark {
    /// Stamp id.
    pub id: String,
    /// Who read it.
    pub reviewer: String,
    /// When, RFC 3339 UTC.
    pub at: String,
    /// Whether the signature counts.
    pub verdict: Verdict,
    /// First and last line of the range now, 1-based.
    pub span: Option<(usize, usize)>,
    /// Lines still as they were read.
    pub kept: usize,
    /// Lines inside the range that are new or changed.
    pub changed: usize,
    /// Lines read then and gone now.
    pub lost: usize,
}

/// A comment as it lies on the file now.
#[derive(Clone, Debug, Serialize)]
pub struct CommentMark {
    /// Comment id.
    pub id: String,
    /// What to fix.
    pub text: String,
    /// When it was written.
    pub at: String,
    /// Marked done.
    pub done: bool,
    /// First and last line it is about now; `None` when its lines are gone.
    pub span: Option<(usize, usize)>,
    /// Its lines changed since it was written.
    pub changed: bool,
}

/// Line counts of a file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Summary {
    /// Lines with text.
    pub lines: usize,
    /// Of them, read as they are.
    pub read: usize,
    /// Of them, changed since a stamp.
    pub stale: usize,
    /// Of them, never stamped.
    pub unread: usize,
}

impl Summary {
    /// Share of lines read, in percent; 100 for a file without text.
    #[must_use]
    #[expect(clippy::cast_precision_loss, reason = "line counts are far below 2^52")]
    // spirit-level: allow(exact-units-quantity) a display and JSON figure, never computed with further
    pub fn read_percent(&self) -> f64 {
        if self.lines == 0 {
            100.0
        } else {
            self.read as f64 * 100.0 / self.lines as f64
        }
    }

    /// Adds another file's counts.
    pub fn add(&mut self, other: &Self) {
        self.lines += other.lines;
        self.read += other.read;
        self.stale += other.stale;
        self.unread += other.unread;
    }
}

/// The review state of one file.
#[derive(Clone, Debug, Serialize)]
pub struct FileMarks {
    /// File, relative to the repository root.
    pub path: String,
    /// Line counts.
    pub summary: Summary,
    /// Runs of read lines, first and last 1-based.
    pub read: Vec<(usize, usize)>,
    /// Runs of stale lines.
    pub stale: Vec<(usize, usize)>,
    /// Stamps on the file.
    pub stamps: Vec<StampMark>,
    /// Comments on the file.
    pub comments: Vec<CommentMark>,
    #[serde(skip)]
    states: Vec<LineState>,
}

impl FileMarks {
    /// Lays the stamps and comments of `path` over its current `text`.
    ///
    /// Stamps or comments recorded for another path are skipped. Only stamps whose signature is [`Verdict::Valid`]
    /// mark lines read.
    ///
    /// # Errors
    ///
    /// [`Error::Anchor`] when a stored anchor is malformed.
    pub fn compute<S: AsRef<str>>(
        path: &str,
        text: &[S],
        stamps: &[Stamp],
        trust: &Trust,
        comments: &[Comment],
    ) -> Result<Self, Error> {
        let current = line_hashes(text);
        let mut states: Vec<LineState> = text
            .iter()
            .map(|l| {
                if l.as_ref().trim().is_empty() {
                    LineState::Blank
                } else {
                    LineState::Unread
                }
            })
            .collect();
        let mut stamp_marks = Vec::new();
        for stamp in stamps.iter().filter(|s| s.body.path == path) {
            let verdict = stamp.verify(trust);
            let loc = stamp.body.anchor.locate(&current)?;
            if verdict == Verdict::Valid {
                for &l in &loc.changed {
                    if states[l - 1] == LineState::Unread {
                        states[l - 1] = LineState::Stale;
                    }
                }
                for &l in &loc.kept {
                    if states[l - 1] != LineState::Blank {
                        states[l - 1] = LineState::Read;
                    }
                }
            }
            stamp_marks.push(StampMark {
                id: stamp.id(),
                reviewer: stamp.body.reviewer.clone(),
                at: stamp.body.at.clone(),
                verdict,
                span: loc.span,
                kept: loc.kept.len(),
                changed: loc.changed.len(),
                lost: loc.lost,
            });
        }
        let mut comment_marks = Vec::new();
        for c in comments.iter().filter(|c| c.path == path) {
            let loc = c.anchor.locate(&current)?;
            comment_marks.push(CommentMark {
                id: c.id.clone(),
                text: c.text.clone(),
                at: c.at.clone(),
                done: c.done,
                span: loc.span,
                changed: !loc.intact(),
            });
        }
        let count = |s| states.iter().filter(|&&x| x == s).count();
        let summary = Summary {
            lines: states.len() - count(LineState::Blank),
            read: count(LineState::Read),
            stale: count(LineState::Stale),
            unread: count(LineState::Unread),
        };
        Ok(Self {
            path: path.to_owned(),
            summary,
            read: runs(&states, LineState::Read),
            stale: runs(&states, LineState::Stale),
            stamps: stamp_marks,
            comments: comment_marks,
            states,
        })
    }

    /// State of each line, index 0 for line 1.
    #[must_use]
    pub fn states(&self) -> &[LineState] {
        &self.states
    }
}

/// Runs of lines in `state`, as first and last 1-based line; blank lines between two such lines join the run.
fn runs(states: &[LineState], state: LineState) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    let mut pending_blank = false;
    for (i, &s) in states.iter().enumerate() {
        let line = i + 1;
        if s == state {
            match out.last_mut() {
                Some(run)
                    if run.1 + 1 == line || pending_blank && blank_between(states, run.1, line) =>
                {
                    run.1 = line;
                }
                _ => out.push((line, line)),
            }
            pending_blank = false;
        } else {
            pending_blank = s == LineState::Blank;
        }
    }
    out
}

fn blank_between(states: &[LineState], after: usize, before: usize) -> bool {
    states[after..before - 1]
        .iter()
        .all(|&s| s == LineState::Blank)
}

#[cfg(test)]
mod tests {
    use super::*;
    use LineState::{Blank, Read, Stale, Unread};

    #[test]
    fn runs_join_over_blank_lines_only() {
        let s = [Read, Blank, Read, Unread, Read, Stale, Stale];
        assert_eq!(runs(&s, Read), vec![(1, 3), (5, 5)]);
        assert_eq!(runs(&s, Stale), vec![(6, 7)]);
    }

    #[test]
    fn file_without_stamps_is_all_unread() {
        let text = ["a", "", "b"];
        let m = FileMarks::compute("f", &text, &[], &Trust::default(), &[]).unwrap();
        assert_eq!(
            m.summary,
            Summary {
                lines: 2,
                read: 0,
                stale: 0,
                unread: 2
            }
        );
        assert!((m.summary.read_percent() - 0.0).abs() < f64::EPSILON);
    }
}
