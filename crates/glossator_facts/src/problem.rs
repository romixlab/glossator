//! What is wrong in a fact file, and where.

use std::fmt;
use std::path::PathBuf;

use crate::Span;

/// The kind of a [`Problem`], for tools; people read the message.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum ProblemKind {
    /// The file cannot be read, or is not UTF-8.
    File,
    /// The file is not KDL 2, or a mark in a note or text is not closed or not complete.
    Syntax,
    /// A size limit is passed.
    Limit,
    /// A node, property, status, column or word that fact files do not have there.
    Unknown,
    /// Something required is not there.
    Missing,
    /// A property, column or header given twice.
    Repeated,
    /// A value of the wrong type for its place, or an empty one.
    Type,
    /// An id that is not made of lower case letters, digits and `-`.
    Id,
    /// An id declared twice.
    Duplicate,
    /// Properties that do not go together, such as `max` beside `text`.
    Form,
    /// A quantity, unit or condition that does not parse, or is not one quantity where one is needed.
    Value,
    /// Quantities of one fact or column that cannot be compared, such as volts and amperes.
    Dimension,
    /// Limits in the wrong order: min above typ, or typ above max.
    Order,
    /// A reference to a fact, row or field that does not exist or is empty.
    Reference,
    /// Texts that insert each other in a circle.
    Circle,
    /// Something `tbd` or unsettled, where that is refused.
    Open,
}

impl ProblemKind {
    /// A stable word for the kind, for machine-readable output.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Syntax => "syntax",
            Self::Limit => "limit",
            Self::Unknown => "unknown",
            Self::Missing => "missing",
            Self::Repeated => "repeated",
            Self::Type => "type",
            Self::Id => "id",
            Self::Duplicate => "duplicate",
            Self::Form => "form",
            Self::Value => "value",
            Self::Dimension => "dimension",
            Self::Order => "order",
            Self::Reference => "reference",
            Self::Circle => "circle",
            Self::Open => "open",
        }
    }
}

/// One error in a fact file. It prints as `path:line:column: message`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// What kind of error.
    pub kind: ProblemKind,
    /// The file, as it was named to the reader.
    pub path: PathBuf,
    /// Line, from 1.
    pub line: usize,
    /// Column in characters, from 1.
    pub column: usize,
    /// The bytes it is about.
    pub span: Span,
    /// What is wrong, in one sentence without a full stop.
    pub message: String,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}:{}:{}: {}",
            self.path.display(),
            self.line,
            self.column,
            self.message
        )
    }
}

impl std::error::Error for Problem {}
