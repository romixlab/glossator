//! The marks in notes, text facts and text cells: `` `code` ``, a subscript as in `V_IH`, and `{abs.vbus.max}`,
//! which inserts another fact.
//!
//! Labels, sources and the words of a one-of column have no marks.

use std::fmt;

use crate::model::{Cell, Element, Form, Stated};
use crate::value::Quantity;
use crate::{FactSet, Span, Text};

/// The characters a mark starts with, and the brace that only ends one.
const MARKS: [char; 3] = ['`', '{', '}'];

/// How many texts may insert each other in a row. The check reports a longer chain, and an export stops there.
pub(crate) const REFERENCE_DEPTH_MAX: usize = 32;

/// A part of a text with marks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Piece {
    /// Text without a mark.
    Text(String),
    /// `` `code` ``, without its backticks. Nothing inside is a mark.
    Code(String),
    /// `V_IH`
    Subscript {
        /// The symbol, `V`.
        base: String,
        /// What stands below the line, `IH`.
        sub: String,
    },
    /// `{abs.vbus.max}`
    Reference(Reference),
}

/// A place where a field of another fact or row is inserted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reference {
    /// The fact or row, `abs.vbus`.
    pub id: String,
    /// `min`, `typ`, `max`, `value` or `text` of a fact; the name of a column for a row.
    pub field: String,
    /// The reference as written, braces included.
    pub span: Span,
}

/// What a reference inserts.
#[derive(Clone, Copy, Debug)]
pub enum Target<'a> {
    /// A quantity of a fact or of a value cell.
    Quantity(&'a Quantity),
    /// A text fact, a text cell or the word of a one-of cell.
    Text(&'a Text),
    /// An integer cell.
    Integer(i64),
    /// `tbd`: the word is inserted. The span is the one of the word in the other fact.
    Owed(Span),
}

/// Why a reference inserts nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unresolved {
    /// The model has no element of that id. It may be declared and have problems: [`FactSet::declared`] tells.
    NoElement,
    /// The element has no field of that name; a group or table has none at all.
    NoField,
    /// The field exists and this element leaves it out.
    EmptyField,
}

impl fmt::Display for Unresolved {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NoElement => "there is no fact or row of that id",
            Self::NoField => "the element has no field of that name",
            Self::EmptyField => "the field is empty",
        })
    }
}

impl std::error::Error for Unresolved {}

/// Splits a text at its marks.
///
/// A subscript is a whole word of one letter, `_`, and letters or digits; `Δ` may stand before the letter. So
/// `max_packet` and `USB_DP` stay text, and so does `V_IN_MAX`.
///
/// # Errors
///
/// Every mark that is not closed or not complete, each with its place.
pub fn pieces(text: &Text) -> Result<Vec<Piece>, Vec<(Span, String)>> {
    let Split { pieces, wrong } = split(text);
    if wrong.is_empty() {
        Ok(pieces)
    } else {
        Err(wrong)
    }
}

/// A text taken apart, its wrong marks aside.
pub(crate) struct Split {
    /// What could be read. After a backtick that is not closed this is text alone: it may have been meant as code.
    pub(crate) pieces: Vec<Piece>,
    /// Each wrong mark with its place.
    pub(crate) wrong: Vec<(Span, String)>,
}

/// Splits a text at its marks, past the wrong ones.
pub(crate) fn split(text: &Text) -> Split {
    let value = text.value.as_str();
    let mut pieces = Vec::new();
    let mut wrong = Vec::new();
    let mut at = 0;
    let mut open_code = false;
    while let Some(found) = value[at..].find(MARKS).filter(|_| !open_code) {
        let start = at + found;
        plain(&value[at..start], &mut pieces);
        let rest = &value[start..];
        let read = if rest.starts_with('`') {
            code(rest)
        } else if rest.starts_with('{') {
            reference(rest, start, text)
        } else {
            Err((1, "this `}` closes nothing".to_owned()))
        };
        let len = match read {
            Ok((piece, len)) => {
                pieces.push(piece);
                len
            }
            Err((len, message)) => {
                wrong.push((text.part(start..start + len), message));
                // only an open backtick is one byte long and starts a code
                open_code = len == 1 && rest.starts_with('`');
                len
            }
        };
        at = start + len;
    }
    plain(&value[at..], &mut pieces);
    Split { pieces, wrong }
}

/// Finds what a reference inserts. A text that is found may have references of its own.
///
/// # Errors
///
/// When the element or the field does not exist, or the field is empty.
pub fn resolve<'a>(set: &'a FactSet, reference: &Reference) -> Result<Target<'a>, Unresolved> {
    let element = set.get(&reference.id).ok_or(Unresolved::NoElement)?;
    let field = reference.field.as_str();
    match element {
        Element::Group(_) | Element::Table(_) => Err(Unresolved::NoField),
        Element::Fact(_, fact) => match (&fact.form, field) {
            (Form::Limits { min, .. }, "min") => limit(min.as_ref()),
            (Form::Limits { typ, .. }, "typ") => limit(typ.as_ref()),
            (Form::Limits { max, .. }, "max") => limit(max.as_ref()),
            (Form::Value(number), "value") => limit(Some(number)),
            (Form::Text(Stated::Given(text)), "text") => Ok(Target::Text(text)),
            (Form::Text(Stated::Owed(span)), "text") => Ok(Target::Owed(*span)),
            _ => Err(Unresolved::NoField),
        },
        Element::Row(table, row) => {
            let column = table.columns.iter().position(|c| c.name.value == field);
            match row.cells.get(column.ok_or(Unresolved::NoField)?) {
                Some(Some(Stated::Given(cell))) => Ok(match cell {
                    Cell::Text(text) | Cell::Word(text) => Target::Text(text),
                    Cell::Integer(number, _) => Target::Integer(*number),
                    Cell::Value(quantity) => Target::Quantity(quantity),
                }),
                Some(Some(Stated::Owed(span))) => Ok(Target::Owed(*span)),
                Some(None) | None => Err(Unresolved::EmptyField),
            }
        }
    }
}

/// The fields a reference to this element can name.
pub(crate) fn fields(element: Element<'_>) -> Vec<&str> {
    match element {
        Element::Group(_) | Element::Table(_) => Vec::new(),
        Element::Fact(_, fact) => match &fact.form {
            Form::Limits { .. } => vec!["min", "typ", "max"],
            Form::Value(_) => vec!["value"],
            Form::Text(_) => vec!["text"],
        },
        Element::Row(table, _) => table
            .columns
            .iter()
            .map(|c| c.name.value.as_str())
            .collect(),
    }
}

fn limit(stated: Option<&Stated<Quantity>>) -> Result<Target<'_>, Unresolved> {
    match stated {
        Some(Stated::Given(quantity)) => Ok(Target::Quantity(quantity)),
        Some(Stated::Owed(span)) => Ok(Target::Owed(*span)),
        None => Err(Unresolved::EmptyField),
    }
}

/// A mark and its length in bytes; for a wrong one the length of what the message is about.
type Mark = Result<(Piece, usize), (usize, String)>;

/// The code `rest` starts with.
fn code(rest: &str) -> Mark {
    match rest[1..].find('`') {
        None => Err((1, "this backtick is not closed".to_owned())),
        Some(0) => Err((2, "there is no code between these backticks".to_owned())),
        Some(len) => Ok((Piece::Code(rest[1..=len].to_owned()), len + 2)),
    }
}

/// The reference `rest` starts with; `start` is its place in `text`.
fn reference(rest: &str, start: usize, text: &Text) -> Mark {
    // a second `{` before the `}` means that the first one was left open
    let inner = rest[1..]
        .find(['{', '}'])
        .map(|len| rest[1..].split_at(len))
        .and_then(|(inner, tail)| tail.starts_with('}').then_some(inner));
    let Some(inner) = inner else {
        return Err((1, "this `{` is not closed".to_owned()));
    };
    let len = inner.len() + 2;
    let parts: Vec<_> = inner.split('.').collect();
    let complete = (2..=3).contains(&parts.len())
        && parts
            .iter()
            .all(|p| !p.is_empty() && !p.contains(char::is_whitespace));
    match inner.rsplit_once('.') {
        Some((id, field)) if complete => Ok((
            Piece::Reference(Reference {
                id: id.to_owned(),
                field: field.to_owned(),
                span: text.part(start..start + len),
            }),
            len,
        )),
        _ => {
            let message = format!(
                "`{{{inner}}}` is no reference: write an id and a field, as {{abs.vbus.max}}"
            );
            Err((len, message))
        }
    }
}

/// Adds text without other marks, its subscripts split off.
fn plain(text: &str, pieces: &mut Vec<Piece>) {
    let in_word = |c: char| c.is_alphanumeric() || c == '_';
    // where the text starts that is not in `pieces` yet
    let mut from = 0;
    let mut at = 0;
    while let Some(found) = text[at..].find(in_word) {
        let start = at + found;
        let len = text[start..]
            .find(|c: char| !in_word(c))
            .unwrap_or(text.len() - start);
        at = start + len;
        if let Some((base, sub)) = subscript(&text[start..at]) {
            if from < start {
                pieces.push(Piece::Text(text[from..start].to_owned()));
            }
            pieces.push(Piece::Subscript {
                base: base.to_owned(),
                sub: sub.to_owned(),
            });
            from = at;
        }
    }
    if from < text.len() {
        pieces.push(Piece::Text(text[from..].to_owned()));
    }
}

/// The two parts of a word like `V_IH`.
pub(crate) fn subscript(word: &str) -> Option<(&str, &str)> {
    let (base, sub) = word.split_once('_')?;
    let after_delta = base.strip_prefix('Δ').filter(|rest| !rest.is_empty());
    let mut symbol = after_delta.unwrap_or(base).chars();
    let one_letter = symbol.next().is_some_and(char::is_alphabetic) && symbol.next().is_none();
    (one_letter && !sub.is_empty() && !sub.contains('_')).then_some((base, sub))
}
