//! Places in fact files: byte spans, lines and columns.

use std::ops::Range;

/// Which file of a [`FactSet`](crate::FactSet), as an index into its files.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FileIndex(pub usize);

/// A byte range of one fact file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Span {
    /// The file.
    pub file: FileIndex,
    /// First byte, from 0.
    pub start: usize,
    /// The byte after the last one.
    pub end: usize,
}

impl Span {
    /// The bytes as a range, to slice the file's text with.
    #[must_use]
    pub const fn range(self) -> Range<usize> {
        self.start..self.end
    }
}

/// A string of a fact file, with its place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Text {
    /// The string as KDL reads it: without quotes, escapes resolved.
    pub value: String,
    /// The string as written, quotes included.
    pub span: Span,
    /// Where `value` starts in the file, when it stands there letter for letter.
    verbatim: Option<usize>,
}

impl Text {
    /// A string whose written form is `repr`, at `span`.
    pub(crate) fn new(value: &str, repr: &str, span: Span) -> Self {
        Self {
            value: value.to_owned(),
            span,
            verbatim: repr.find(value).map(|at| span.start + at),
        }
    }

    /// The place in the file of a byte range of `value`: the whole string where escapes moved the bytes.
    #[must_use]
    pub fn part(&self, range: Range<usize>) -> Span {
        match self.verbatim {
            Some(start) if range.start <= range.end && range.end <= self.value.len() => Span {
                file: self.span.file,
                start: start + range.start,
                end: start + range.end,
            },
            _ => self.span,
        }
    }
}

/// Line and column of a byte offset, both from 1. The column counts characters, a byte order mark not included.
pub(crate) fn line_column(text: &str, offset: usize) -> (usize, usize) {
    let before = text.get(..offset).unwrap_or(text);
    let line_start = before.rfind('\n').map_or(0, |at| at + 1);
    let line = before.matches('\n').count() + 1;
    let column = before[line_start..]
        .trim_start_matches('\u{feff}')
        .chars()
        .count()
        + 1;
    (line, column)
}
