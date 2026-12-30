//! Changes to fact files that keep what a person wrote: one field set in place, or the whole file laid out anew.
//!
//! Nothing here writes to disk: [`set`] and [`format()`] return the new text.
//!
//! [`set`] cuts the new value into the text at the places the KDL parser gives, so every other byte stays.
//! [`format()`] moves white space only: the file has the same strings, numbers and comments in the same order before
//! and after.

use std::fmt;
use std::ops::Range;

use kdl::{KdlDocument, KdlEntry, KdlIdentifier, KdlNode, KdlValue};

use crate::ProblemKind::{Duplicate, File, Form};
use crate::check::{OpenFacts, check};
use crate::reader::scan;
use crate::value::{self, UnitExpr};
use crate::{FactSet, FileIndex, Problem, Source, Span, Text, read_sources, read_text};

/// The word for something that is owed.
const OWED: &str = "tbd";
/// The properties of a fact, in the order they are written.
const FACT_ORDER: [&str; 9] = [
    "label",
    "min",
    "typ",
    "max",
    "value",
    "text",
    "unit",
    "status",
    "unsettled",
];
/// The properties of a fact that are numbers and share one unit.
const NUMBERS: [&str; 4] = ["min", "typ", "max", "value"];
const COLUMN_ORDER: [&str; 5] = ["label", "type", "one-of", "optional", "unit"];
const INDENT: &str = "    ";

/// A changed fact file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    /// The file that changes.
    pub file: FileIndex,
    /// Its whole new text.
    pub text: String,
}

/// Why a file is not changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditError {
    /// No fact file declares the id.
    NoElement,
    /// The element has no field of this name.
    NoField,
    /// The change would bring these problems. Their places are those of the changed text; for a unit that does not
    /// go with the ones there, the place of that other unit in the text as it is.
    Refused(Vec<Problem>),
    /// A file is not KDL, or could not be read.
    NotKdl(Problem),
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoElement => f.write_str("no fact file has an element with this id"),
            Self::NoField => f.write_str("the element has no such field"),
            Self::Refused(problems) => {
                f.write_str("the change is refused")?;
                problems.iter().try_for_each(|p| write!(f, "\n{p}"))
            }
            Self::NotKdl(problem) => write!(f, "{problem}"),
        }
    }
}

impl std::error::Error for EditError {}

/// Sets one field of the element `id` and returns the changed file.
///
/// The fields are those of the element's node: `label` and `status` of a group or table; `label`, `min`, `typ`,
/// `max`, `value`, `text`, `unit`, `status` and `unsettled` of a fact; `status` and the columns of a row.
///
/// - `tbd V` for a number means that it is owed, in volts. `unit` is written too, for a cell at its column, unless
///   another number of the fact has that unit already. A unit that differs from the one there is refused.
/// - A number that is no longer owed takes the `unit` of its fact away. It has to fit that unit while another
///   number is still owed in it.
/// - An empty `value` removes the field, and so does `false` for `unsettled`.
///
/// Problems the files had before do not stand in the way, so a broken file can be mended step by step.
///
/// # Errors
///
/// When there is no such element or field, when a file that may declare it is not KDL, and when the change brings a
/// problem that was not there before.
pub fn set(set: &FactSet, id: &str, field: &str, value: &str) -> Result<Edit, EditError> {
    let Some(declared) = set.declared(id) else {
        // the id may stand in a file that could not be read
        let unread = set.files.iter().position(|f| !f.parsed);
        return Err(unread.map_or(EditError::NoElement, |file| {
            EditError::NotKdl(unreadable(set, FileIndex(file)))
        }));
    };
    let document = parsed(set, declared.file)?;
    let place = Place::find(&document, declared).ok_or(EditError::NoElement)?;
    let kind = place.field(field).ok_or(EditError::NoField)?;

    let text = &set.file(declared).text;
    let mut change = Change {
        text,
        splices: Vec::new(),
    };
    let order = place.order();
    if value.trim().is_empty() || (kind == FieldKind::Flag && flag(value) == Some(false)) {
        change.remove(place.node, field);
    } else {
        change.put(place.node, &order, field, &kind.literal(value));
        match (kind, owed(value)) {
            (FieldKind::Number, state) => {
                let fact = Fact {
                    set,
                    file: declared.file,
                    node: place.node,
                };
                match fact.unit_with(field, value, state)? {
                    UnitChange::Keep => {}
                    UnitChange::Write(unit) => {
                        change.put(place.node, &order, "unit", &FieldKind::Text.literal(unit));
                    }
                    UnitChange::Remove => change.remove(place.node, "unit"),
                }
            }
            (FieldKind::Quantity(column), Some(Owed { unit: Some(unit) })) => {
                column_unit(set, declared.file, column, unit)?;
                change.put(
                    column,
                    &COLUMN_ORDER,
                    "unit",
                    &FieldKind::Text.literal(unit),
                );
            }
            _ => {}
        }
    }
    change.splices.sort_by_key(|s| s.range.start);

    let text = change.apply();
    let problems = new_problems(set, declared.file, &text, &change.splices);
    if problems.is_empty() {
        Ok(Edit {
            file: declared.file,
            text,
        })
    } else {
        Err(EditError::Refused(problems))
    }
}

/// The text of a file in its canonical layout.
///
/// Each node stands on its own line, four spaces deep per block, with one space between its parts. Comments, line
/// breaks after a `\` and single blank lines between nodes stay; strings and numbers stay as they are written.
/// Laying out a text twice changes nothing.
///
/// # Errors
///
/// When the file is not KDL. Other problems of the file do not matter.
///
/// # Panics
///
/// When `file` is not of this set, and when the layout would change more than white space, which is a bug.
pub fn format(set: &FactSet, file: FileIndex) -> Result<String, EditError> {
    let document = parsed(set, file)?;
    let text = &set.files[file.0].text;
    let before = tokens(text);
    let formatted = Layout::of(text, &before);
    assert!(
        content(&tokens(&formatted)).eq(content(&before)),
        "the layout keeps every word and comment"
    );
    let same = KdlDocument::parse_v2(&formatted)
        .is_ok_and(|after| same_nodes(document.nodes(), after.nodes()));
    assert!(same, "the layout keeps the nodes");
    Ok(formatted)
}

/// The nodes of a file that was read before.
fn parsed(set: &FactSet, file: FileIndex) -> Result<KdlDocument, EditError> {
    if set.files[file.0].parsed
        && let Ok(document) = KdlDocument::parse_v2(&set.files[file.0].text)
    {
        return Ok(document);
    }
    Err(EditError::NotKdl(unreadable(set, file)))
}

/// The first reason why a file was not parsed.
fn unreadable(set: &FactSet, file: FileIndex) -> Problem {
    let source = &set.files[file.0];
    let start = Span {
        file,
        start: 0,
        end: 0,
    };
    let again = read_text(&source.path, &source.text);
    let found = again.problems.into_iter().next();
    // a file that could not be loaded has no text, and nothing in it to point at
    match found.filter(|_| !again.set.is_whole()) {
        Some(mut problem) => {
            problem.span.file = file;
            problem
        }
        None => set.problem(File, start, "the file could not be read"),
    }
}

/// The problems of all files with the changed one, without those that were there before.
fn new_problems(set: &FactSet, file: FileIndex, text: &str, splices: &[Splice]) -> Vec<Problem> {
    let problems = |changed: Option<&str>| {
        let sources = set.files.iter().enumerate().map(|(index, f)| Source {
            path: f.path.clone(),
            text: changed
                .filter(|_| index == file.0)
                .unwrap_or(&f.text)
                .to_owned(),
        });
        check(read_sources(sources.collect()), OpenFacts::Listed).problems
    };
    let mut before = problems(None);
    let mut after = problems(Some(text));
    after.retain(|problem| {
        let start = if problem.span.file == file {
            old_place(splices, problem.span.start)
        } else {
            Some(problem.span.start)
        };
        let known = before.iter().position(|old| {
            old.kind == problem.kind
                && old.span.file == problem.span.file
                && Some(old.span.start) == start
                // the message of a duplicate names a column, which the change may move
                && (old.message == problem.message || old.kind == Duplicate)
        });
        if let Some(known) = known {
            before.swap_remove(known);
        }
        known.is_none()
    });
    after
}

/// A cell that is owed takes its unit from the column: refuses one that differs from the unit there.
fn column_unit(
    set: &FactSet,
    file: FileIndex,
    column: &KdlNode,
    unit: &str,
) -> Result<(), EditError> {
    let Some(entry) = property(column, "unit") else {
        return Ok(());
    };
    if is_unit(set, file, entry, unit) {
        return Ok(());
    }
    let message = format!(
        "the column has a `unit` for all its cells already, not `{unit}`; write only `{OWED}`"
    );
    Err(refused_at(set, file, entry, message))
}

/// A fact's node, in the set it was read into.
struct Fact<'d> {
    set: &'d FactSet,
    file: FileIndex,
    node: &'d KdlNode,
}

/// What happens to a fact's `unit` when one of its numbers changes.
enum UnitChange<'v> {
    Keep,
    Write(&'v str),
    Remove,
}

/// A number of a fact: its name and where it is written.
type Number<'d> = (&'static str, &'d KdlEntry);

impl<'d> Fact<'d> {
    /// What `unit` needs when the number `field` becomes `value`, which is owed as `state` says.
    fn unit_with<'v>(
        &self,
        field: &str,
        value: &str,
        state: Option<Owed<'v>>,
    ) -> Result<UnitChange<'v>, EditError> {
        let (open, written): (Vec<Number<'d>>, Vec<Number<'d>>) = NUMBERS
            .into_iter()
            .filter(|key| *key != field)
            .filter_map(|key| Some((key, property(self.node, key)?)))
            .partition(|(_, entry)| entry.value().as_string() == Some(OWED));
        // the unit that is written, and a number that is owed in it
        let shared = property(self.node, "unit").zip(open.first().copied());
        match state {
            Some(Owed { unit: None }) => Ok(UnitChange::Keep),
            Some(Owed { unit: Some(unit) }) if written.is_empty() => {
                if let Some((entry, (key, _))) = shared
                    && !is_unit(self.set, self.file, entry, unit)
                {
                    let message = format!(
                        "`{key}` is {OWED} in this `unit`, not in `{unit}`; write only `{OWED}`"
                    );
                    return Err(refused_at(self.set, self.file, entry, message));
                }
                Ok(UnitChange::Write(unit))
            }
            Some(Owed { unit: Some(unit) }) => {
                for number in written {
                    self.is_in(number, unit)?;
                }
                Ok(UnitChange::Remove)
            }
            None => {
                if let Some((entry, number)) = shared {
                    self.fits_owed(value, entry, number)?;
                }
                Ok(UnitChange::Remove)
            }
        }
    }

    /// Refuses a number that is written in another unit than `unit`.
    fn is_in(&self, (key, entry): Number<'d>, unit: &str) -> Result<(), EditError> {
        // one that is no quantity has a problem of its own
        if let Some(text) = text_of(self.set, self.file, entry)
            && let Ok(there) = value::quantity(text)
            && !names(unit, there.value.unit(), there.text.span)
        {
            let message = format!(
                "`{key}` is `{}`, not in `{unit}`; write only `{OWED}`",
                there.text.value
            );
            return Err(refused_at(self.set, self.file, entry, message));
        }
        Ok(())
    }

    /// Refuses a new `value` that is no quantity of the `unit` in which another number is owed.
    fn fits_owed(
        &self,
        value: &str,
        unit: &KdlEntry,
        (key, _): Number<'d>,
    ) -> Result<(), EditError> {
        if let Some(text) = text_of(self.set, self.file, unit)
            && let Ok(shared) = value::unit(text)
            && let Ok(number) = value::quantity(Text::new(value, value, shared.text.span))
            && number.value.min_in(&shared.expr).is_err()
        {
            let message = format!("`{key}` is {OWED} in this `unit`, which `{value}` does not fit");
            return Err(refused_at(self.set, self.file, unit, message));
        }
        Ok(())
    }
}

/// A refusal because of an entry that is there.
fn refused_at(set: &FactSet, file: FileIndex, entry: &KdlEntry, message: String) -> EditError {
    let span = value_span(file, entry);
    EditError::Refused(vec![set.problem(Form, span, message)])
}

/// Whether a `unit` property is the unit called `name`, in this or another spelling.
fn is_unit(set: &FactSet, file: FileIndex, entry: &KdlEntry, name: &str) -> bool {
    entry.value().as_string() == Some(name)
        || text_of(set, file, entry)
            .and_then(|text| value::unit(text).ok())
            .is_some_and(|there| names(name, &there.expr, there.text.span))
}

/// Whether `name` is a spelling of the unit: `ohm` of `Ω`.
fn names(name: &str, unit: &UnitExpr, span: Span) -> bool {
    // a product can be put together in two ways and still be written as one text
    value::unit(Text::new(name, name, span))
        .is_ok_and(|named| named.expr == *unit || named.expr.to_string() == unit.to_string())
}

/// The string of an entry with its place.
fn text_of(set: &FactSet, file: FileIndex, entry: &KdlEntry) -> Option<Text> {
    let span = value_span(file, entry);
    let written = &set.file(span).text[span.range()];
    Some(Text::new(entry.value().as_string()?, written, span))
}

/// An element's node in a fresh parse.
struct Place<'d> {
    node: &'d KdlNode,
    /// The group or table around it.
    outer: Option<&'d KdlNode>,
}

/// What a field takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FieldKind<'d> {
    /// A number of a fact: a quantity with its unit.
    Number,
    /// A cell of a value column, with the column's node.
    Quantity(&'d KdlNode),
    /// A cell of an integer column.
    Integer,
    /// Text in quotes.
    Text,
    /// One of a few fixed words.
    Word,
    /// `#true` or `#false`.
    Flag,
}

impl<'d> Place<'d> {
    /// The node whose id is written at `id`.
    fn find(document: &'d KdlDocument, id: Span) -> Option<Self> {
        let named = |node: &KdlNode| {
            let mut arguments = node.entries().iter().filter(|e| e.name().is_none());
            arguments.any(|e| value_range(e) == id.range())
        };
        document.nodes().iter().find_map(|top| {
            if named(top) {
                return Some(Self {
                    node: top,
                    outer: None,
                });
            }
            let node = children(top).iter().find(|n| named(n))?;
            Some(Self {
                node,
                outer: Some(top),
            })
        })
    }

    /// What the field takes; `None` when the node has no such field.
    fn field(&self, field: &str) -> Option<FieldKind<'d>> {
        match (self.node.name().value(), field) {
            (_, "status") => Some(FieldKind::Word),
            ("group" | "table" | "fact", "label") | ("fact", "text" | "unit") => {
                Some(FieldKind::Text)
            }
            ("fact", "min" | "typ" | "max" | "value") => Some(FieldKind::Number),
            ("fact", "unsettled") => Some(FieldKind::Flag),
            ("row", _) => {
                let column = self.columns().find(|c| column_name(c) == Some(field))?;
                if property(column, "one-of").is_some() {
                    return Some(FieldKind::Word);
                }
                let kind = property(column, "type").and_then(|e| e.value().as_string());
                Some(match kind {
                    Some("integer") => FieldKind::Integer,
                    Some("value") => FieldKind::Quantity(column),
                    _ => FieldKind::Text,
                })
            }
            _ => None,
        }
    }

    /// The order in which the node's properties are written.
    fn order(&self) -> Vec<&'d str> {
        if self.node.name().value() == "row" {
            self.columns()
                .filter_map(column_name)
                .chain(["status"])
                .collect()
        } else {
            FACT_ORDER.to_vec()
        }
    }

    /// The columns of the table around a row.
    fn columns(&self) -> impl Iterator<Item = &'d KdlNode> + use<'d> {
        self.outer
            .map_or(&[][..], children)
            .iter()
            .filter(|n| n.name().value() == "column")
    }
}

impl FieldKind<'_> {
    /// `value` as this field writes it. What does not fit the field is written as text, for the reader to refuse.
    fn literal(self, value: &str) -> Literal {
        let text = |written: String, value: &str| Literal {
            value: KdlValue::String(value.to_owned()),
            written,
        };
        if self != Self::Flag && value.trim() == OWED {
            return text(OWED.to_owned(), OWED);
        }
        match self {
            Self::Number | Self::Quantity(_) if owed(value).is_some() => {
                text(OWED.to_owned(), OWED)
            }
            Self::Integer => value.trim().parse::<i64>().map_or_else(
                |_| text(quoted(value), value),
                |number| Literal {
                    value: KdlValue::Integer(number.into()),
                    written: number.to_string(),
                },
            ),
            Self::Flag => flag(value).map_or_else(
                || text(quoted(value), value),
                |flag| Literal {
                    value: KdlValue::Bool(flag),
                    written: format!("#{flag}"),
                },
            ),
            Self::Word => text(word(value), value),
            Self::Number | Self::Quantity(_) | Self::Text => text(quoted(value), value),
        }
    }
}

/// A value and how it is written in KDL.
struct Literal {
    value: KdlValue,
    written: String,
}

/// `tbd` or `tbd V`.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
struct Owed<'v> {
    unit: Option<&'v str>,
}

/// Whether a number is owed, and in which unit.
fn owed(value: &str) -> Option<Owed<'_>> {
    let rest = value.trim().strip_prefix(OWED)?;
    if rest.is_empty() {
        return Some(Owed { unit: None });
    }
    rest.starts_with(char::is_whitespace).then(|| Owed {
        unit: Some(rest.trim_start()),
    })
}

fn flag(value: &str) -> Option<bool> {
    match value.trim() {
        "true" | "#true" => Some(true),
        "false" | "#false" => Some(false),
        _ => None,
    }
}

/// A word without quotes, where KDL reads it back as the same text.
fn word(text: &str) -> String {
    let bare = text.starts_with(|c: char| c.is_ascii_alphabetic())
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        && !["true", "false", "null", "inf", "nan"].contains(&text);
    if bare { text.to_owned() } else { quoted(text) }
}

/// A KDL string on one line. What KDL does not allow in a string, or takes for a line break, is escaped.
fn quoted(text: &str) -> String {
    let mut written = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => written.push_str("\\\""),
            '\\' => written.push_str("\\\\"),
            '\n' => written.push_str("\\n"),
            '\r' => written.push_str("\\r"),
            '\t' => written.push_str("\\t"),
            '\u{200e}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}'
            | '\u{2066}'..='\u{2069}'
            | '\u{feff}' => written.extend(c.escape_unicode()),
            c if c.is_control() => written.extend(c.escape_unicode()),
            c => written.push(c),
        }
    }
    written.push('"');
    written
}

fn children(node: &KdlNode) -> &[KdlNode] {
    node.children().map_or(&[][..], KdlDocument::nodes)
}

fn column_name(column: &KdlNode) -> Option<&str> {
    let mut entries = column.entries().iter();
    entries.find(|e| e.name().is_none())?.value().as_string()
}

fn property<'n>(node: &'n KdlNode, key: &str) -> Option<&'n KdlEntry> {
    let named = |e: &&KdlEntry| e.name().is_some_and(|name| name.value() == key);
    node.entries().iter().find(named)
}

/// Where an entry's value stands, without its key.
fn value_range(entry: &KdlEntry) -> Range<usize> {
    let whole = entry.span();
    let end = whole.offset() + whole.len();
    let len = entry.format().map_or(whole.len(), |f| f.value_repr.len());
    end - len..end
}

fn value_span(file: FileIndex, entry: &KdlEntry) -> Span {
    let Range { start, end } = value_range(entry);
    Span { file, start, end }
}

/// Text to put in place of a range; an empty range is an insertion.
struct Splice {
    range: Range<usize>,
    with: String,
}

/// The changes to one file's text.
struct Change<'t> {
    text: &'t str,
    splices: Vec<Splice>,
}

impl Change<'_> {
    /// Writes a property: in place of its value, or else after the ones that come before it in `order`.
    fn put(&mut self, node: &KdlNode, order: &[&str], key: &str, literal: &Literal) {
        if let Some(entry) = property(node, key) {
            if *entry.value() != literal.value {
                self.splices.push(Splice {
                    range: value_range(entry),
                    with: literal.written.clone(),
                });
            }
            return;
        }
        let rank = |key: &str| order.iter().position(|o| *o == key);
        let before = |entry: &&KdlEntry| {
            entry
                .name()
                .is_none_or(|name| rank(name.value()).is_some_and(|r| Some(r) < rank(key)))
        };
        let last = node
            .entries()
            .iter()
            .rfind(before)
            .map_or(node.name().span(), KdlEntry::span);
        let at = last.offset() + last.len();
        self.splices.push(Splice {
            range: at..at,
            with: format!(" {}={}", word(key), literal.written),
        });
    }

    /// Removes a property with the spaces before it, each time it is given: the second one would hold without the
    /// first.
    fn remove(&mut self, node: &KdlNode, key: &str) {
        let named = |e: &&KdlEntry| e.name().is_some_and(|name| name.value() == key);
        for entry in node.entries().iter().filter(named) {
            let (start, len) = (entry.span().offset(), entry.span().len());
            let kept = self.text[..start].trim_end_matches([' ', '\t']).len();
            self.splices.push(Splice {
                range: kept..start + len,
                with: String::new(),
            });
        }
    }

    /// The text with the changes, which are sorted and do not overlap.
    fn apply(&self) -> String {
        let mut changed = String::with_capacity(self.text.len());
        let mut at = 0;
        for splice in &self.splices {
            changed.push_str(&self.text[at..splice.range.start]);
            changed.push_str(&splice.with);
            at = splice.range.end;
        }
        changed.push_str(&self.text[at..]);
        changed
    }
}

/// Where a byte of the changed text stood before; `None` for one that is new.
fn old_place(splices: &[Splice], at: usize) -> Option<usize> {
    let (mut old_end, mut new_end) = (0, 0);
    for splice in splices {
        let start = new_end + (splice.range.start - old_end);
        if at < start {
            break;
        }
        let end = start + splice.with.len();
        if at < end {
            return None;
        }
        (old_end, new_end) = (splice.range.end, end);
    }
    Some(old_end + (at - new_end))
}

/// Whether two lists of nodes say the same, however they are laid out.
fn same_nodes(a: &[KdlNode], b: &[KdlNode]) -> bool {
    let word = |name: Option<&KdlIdentifier>| name.map(|n| n.value().to_owned());
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| {
            a.name().value() == b.name().value()
                && word(a.ty()) == word(b.ty())
                && a.entries().len() == b.entries().len()
                && a.entries().iter().zip(b.entries()).all(|(a, b)| {
                    a.value() == b.value()
                        && word(a.name()) == word(b.name())
                        && word(a.ty()) == word(b.ty())
                })
                && a.children().is_some() == b.children().is_some()
                && same_nodes(children(a), children(b))
        })
}

/// A piece of KDL text; spaces are left out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Token<'t> {
    /// A line break.
    Newline,
    /// `;`
    End,
    /// `\`, which lets a node go on after the line break.
    Continue,
    /// `/-`, which takes out what follows.
    SlashDash,
    Open,
    Close,
    Equals,
    TypeOpen,
    TypeClose,
    /// `// ...`, without the line break and the spaces before it.
    LineComment(&'t str),
    BlockComment(&'t str),
    /// A string, number, keyword or name as written.
    Word(&'t str),
}

/// The tokens that are not layout.
fn content<'a, 't>(tokens: &'a [Token<'t>]) -> impl Iterator<Item = &'a Token<'t>> {
    tokens
        .iter()
        .filter(|t| !matches!(t, Token::Newline | Token::End | Token::Continue))
}

/// The tokens of a text the KDL parser takes.
fn tokens(text: &str) -> Vec<Token<'_>> {
    let mut found = Vec::new();
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        let (len, token) = match first {
            '\r' if rest.starts_with("\r\n") => (2, Some(Token::Newline)),
            c if is_newline(c) => (c.len_utf8(), Some(Token::Newline)),
            c if is_space(c) => (c.len_utf8(), None),
            ';' => (1, Some(Token::End)),
            '\\' => (1, Some(Token::Continue)),
            '{' => (1, Some(Token::Open)),
            '}' => (1, Some(Token::Close)),
            '=' => (1, Some(Token::Equals)),
            '(' => (1, Some(Token::TypeOpen)),
            ')' => (1, Some(Token::TypeClose)),
            '/' if rest.starts_with("/-") => (2, Some(Token::SlashDash)),
            '/' if rest.starts_with("//") => {
                let len = rest.find(is_newline).unwrap_or(rest.len());
                (len, Some(Token::LineComment(rest[..len].trim_end())))
            }
            '/' if rest.starts_with("/*") => {
                let len = scan::comment(rest, 0).unwrap_or(rest.len());
                (len, Some(Token::BlockComment(&rest[..len])))
            }
            _ => {
                let len = word_len(rest);
                (len, Some(Token::Word(&rest[..len])))
            }
        };
        found.extend(token);
        rest = &rest[len..];
    }
    found
}

/// Length of the string, number, keyword or name `rest` starts with; at least one character.
fn word_len(rest: &str) -> usize {
    if rest.starts_with('"') {
        return scan::quoted(rest).unwrap_or(rest.len());
    }
    let marks = rest.len() - rest.trim_start_matches('#').len();
    if marks > 0 {
        let raw = scan::raw(rest).unwrap_or(rest.len());
        if raw > marks {
            return raw;
        }
    }
    let ends = |c: char| is_newline(c) || is_space(c) || "\\/(){};\"#=".contains(c);
    let first = rest.chars().next().map_or(0, char::len_utf8);
    let from = marks.max(first);
    rest[from..].find(ends).map_or(rest.len(), |at| from + at)
}

const fn is_newline(c: char) -> bool {
    matches!(
        c,
        '\n' | '\r' | '\u{b}' | '\u{c}' | '\u{85}' | '\u{2028}' | '\u{2029}'
    )
}

/// White space inside a line; a byte order mark, which only starts a file, counts as such.
fn is_space(c: char) -> bool {
    c == '\u{feff}' || (c.is_whitespace() && !is_newline(c))
}

/// Writes tokens in the canonical layout.
#[derive(Default)]
struct Layout {
    out: String,
    /// Blocks around the place.
    depth: usize,
    /// What the place stands in.
    within: Within,
    /// The next token stands right against the last one.
    glued: bool,
    /// Why the next line break does not end the node.
    held: Held,
    gap: Gap,
    /// Length of `out` right after the last `{`.
    opened: usize,
}

/// What keeps a node of a [`Layout`] going over a line break.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Held {
    #[default]
    No,
    /// A `\`, up to the line break.
    Continued,
    /// A `/-`, until what it takes out has come.
    Slashed,
}

/// What comes before the next line of a [`Layout`].
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Gap {
    /// Nothing, not even a blank line that was written: the block or file begins here.
    #[default]
    Begin,
    No,
    /// One blank line.
    Blank,
}

/// Where the next token of a [`Layout`] falls.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Within {
    /// Between nodes.
    #[default]
    Block,
    /// Between nodes, on a line where only a `//` comment may still follow: after `{` or `;`.
    LineEnd,
    /// In a node.
    Node,
}

impl Layout {
    /// The canonical form of `text`, which has these tokens.
    fn of(text: &str, tokens: &[Token<'_>]) -> String {
        let mut layout = Self::default();
        for token in tokens {
            layout.token(*token);
        }
        layout.break_line();
        let mark = if text.starts_with('\u{feff}') {
            "\u{feff}"
        } else {
            ""
        };
        format!("{mark}{}", layout.out)
    }

    fn token(&mut self, token: Token<'_>) {
        match token {
            Token::Newline => self.newline(),
            Token::End => {
                self.blank_line();
                self.within = Within::LineEnd;
            }
            Token::Continue => {
                // between nodes and after `/-` a line break needs no `\`
                if self.within == Within::Node && self.held == Held::No {
                    self.glued = false;
                    self.place("\\");
                    self.held = Held::Continued;
                }
            }
            Token::LineComment(comment) => self.line_comment(comment),
            Token::BlockComment(comment) => {
                self.leave_line();
                self.place(comment);
            }
            Token::SlashDash => {
                self.in_node("/-");
                self.glued = true;
                self.held = Held::Slashed;
            }
            Token::Word(word) => {
                self.in_node(word);
                self.held = Held::No;
            }
            Token::TypeOpen => {
                self.in_node("(");
                self.glued = true;
                self.held = Held::No;
            }
            Token::TypeClose | Token::Equals => {
                self.glued = true;
                self.place(if token == Token::Equals { "=" } else { ")" });
                self.glued = true;
            }
            Token::Open => self.open(),
            Token::Close => self.close(),
        }
    }

    fn newline(&mut self) {
        match self.held {
            Held::Continued => {
                self.held = Held::No;
                self.out.push('\n');
            }
            Held::Slashed => {}
            Held::No => {
                self.blank_line();
                self.break_line();
                self.within = Within::Block;
                self.glued = false;
            }
        }
    }

    /// Asks for a blank line where the last line is ended already.
    fn blank_line(&mut self) {
        if self.at_line_start() && self.gap == Gap::No {
            self.gap = Gap::Blank;
        }
    }

    fn line_comment(&mut self, comment: &str) {
        // after `{ // comment` the block still begins: a blank line there goes
        let begins = self.gap == Gap::Begin && self.within == Within::LineEnd;
        self.glued = false;
        self.place(comment);
        if begins {
            self.gap = Gap::Begin;
        }
        if self.held == Held::Slashed {
            // the line break after it does not end a node, as after `\`
            self.break_line();
        }
    }

    fn open(&mut self) {
        self.place("{");
        self.depth += 1;
        self.within = Within::LineEnd;
        self.held = Held::No;
        self.gap = Gap::Begin;
        self.opened = self.out.len();
    }

    fn close(&mut self) {
        self.depth = self.depth.saturating_sub(1);
        self.gap = Gap::No;
        if self.out[self.opened..].trim().is_empty() {
            // an empty block is `{}`
            self.out.truncate(self.opened);
            self.glued = true;
        } else {
            self.break_line();
            self.within = Within::Block;
            self.glued = false;
        }
        self.place("}");
        self.within = Within::Node;
        self.glued = false;
    }

    /// Places a token that belongs to a node, the one at hand or a new one.
    fn in_node(&mut self, token: &str) {
        self.leave_line();
        self.place(token);
        self.within = Within::Node;
    }

    /// Goes to a new line where nothing more fits on this one.
    fn leave_line(&mut self) {
        if self.within == Within::LineEnd {
            self.break_line();
            self.within = Within::Block;
            self.glued = false;
        }
    }

    /// Writes a token with what comes before it: a blank line, the indentation or a space.
    fn place(&mut self, token: &str) {
        if self.at_line_start() {
            if self.gap == Gap::Blank {
                self.out.push('\n');
            }
            // the lines a node goes on over stand one step deeper
            let steps = self.depth + usize::from(self.within == Within::Node);
            self.out.push_str(&INDENT.repeat(steps));
        } else if !self.glued {
            self.out.push(' ');
        }
        self.out.push_str(token);
        self.gap = Gap::No;
        self.glued = false;
    }

    fn break_line(&mut self) {
        if !self.at_line_start() {
            self.out.push('\n');
        }
    }

    fn at_line_start(&self) -> bool {
        self.out.is_empty() || self.out.ends_with('\n')
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_is_quoted_where_kdl_needs_it() {
        for (text, written) in [
            ("part-limit", "part-limit"),
            ("3v3", "\"3v3\""),
            ("true", "\"true\""),
            ("a b", "\"a b\""),
            ("", "\"\""),
        ] {
            assert_eq!(word(text), written);
        }
    }

    #[test]
    fn a_quoted_string_reads_back_as_the_same_text() {
        for text in [
            "plain",
            "a \"b\" \\ c",
            "a\nb\r\tc",
            "\u{0}\u{7f}\u{85}\u{200e}\u{2028}\u{202e}\u{2069}\u{feff}",
            "±6 kV, 25 °C",
        ] {
            let document = KdlDocument::parse_v2(&format!("a {}", quoted(text))).unwrap();
            let value = document.nodes()[0].entries()[0].value();
            assert_eq!(value.as_string(), Some(text));
        }
    }

    #[test]
    fn owed_takes_a_unit_after_a_space() {
        assert_eq!(owed("tbd"), Some(Owed { unit: None }));
        assert_eq!(owed(" tbd  mV/K "), Some(Owed { unit: Some("mV/K") }));
        assert_eq!(owed("tbdV"), None);
        assert_eq!(owed("3 V"), None);
    }

    #[test]
    fn a_byte_is_found_where_it_stood_before_the_change() {
        let change = Change {
            text: "0123456789",
            splices: vec![
                Splice {
                    range: 2..4,
                    with: "abc".to_owned(),
                },
                Splice {
                    range: 4..4,
                    with: "d".to_owned(),
                },
                Splice {
                    range: 6..8,
                    with: String::new(),
                },
            ],
        };
        let changed = change.apply();
        assert_eq!(changed, "01abcd4589");
        for (at, c) in changed.char_indices() {
            let digit = c.to_digit(10).map(|d| usize::try_from(d).unwrap());
            assert_eq!(old_place(&change.splices, at), digit);
        }
    }
}
