//! The model: files, groups with facts, tables with rows. Each element has the [`Span`] it was read from.

use std::collections::BTreeMap;
use std::ops::RangeInclusive;
use std::path::PathBuf;

use crate::place::line_column;
use crate::value::{self, Quantity, Unit, Value};
use crate::{Problem, ProblemKind, Span, Text};

/// All fact files of a repository, in the order they were given.
#[derive(Clone, Debug, Default)]
pub struct FactSet {
    /// The files; a [`FileIndex`](crate::FileIndex) points into this.
    pub files: Vec<FactFile>,
    /// Every id a file declares.
    pub(crate) ids: BTreeMap<String, Declared>,
}

/// An id's first declaration.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Declared {
    pub(crate) span: Span,
    /// The item in its file, and the fact or row in it; `None` where the element was too broken for the model.
    pub(crate) target: Option<(usize, Option<usize>)>,
}

/// An element found by its id.
#[derive(Clone, Copy, Debug)]
pub enum Element<'a> {
    /// A group, `abs`.
    Group(&'a Group),
    /// A fact, `abs.vbus`, with its group.
    Fact(&'a Group, &'a Fact),
    /// A table, `j701`.
    Table(&'a Table),
    /// A row, `j701.h0`, with its table.
    Row(&'a Table, &'a Row),
}

impl<'a> Element<'a> {
    /// What the element says for itself.
    #[must_use]
    pub const fn own(self) -> &'a Details {
        match self {
            Self::Group(group) => &group.own,
            Self::Fact(_, fact) => &fact.own,
            Self::Table(table) => &table.own,
            Self::Row(_, row) => &row.own,
        }
    }

    /// What the group or table around it hands on; nothing for a group or table.
    #[must_use]
    pub const fn outer(self) -> Option<&'a Details> {
        match self {
            Self::Group(_) | Self::Table(_) => None,
            Self::Fact(group, _) => Some(&group.own),
            Self::Row(table, _) => Some(&table.own),
        }
    }

    /// The status that holds for it: its own, or else that of its group or table.
    #[must_use]
    pub fn status(self) -> Option<StatusMark> {
        self.own()
            .status
            .or_else(|| self.outer().and_then(|outer| outer.status))
    }

    /// The `at` conditions that hold for it: those of its group or table, then its own. An inherited one is left out
    /// where the element has an `at` child of the same name, or where each of its numbers has such a condition. Where
    /// only some have, it still holds for the others: a number's own condition goes before one listed here. The
    /// conditions inside its quantities are not listed: they are part of the values.
    #[must_use]
    pub fn conditions(self) -> Vec<&'a Condition> {
        let own = &self.own().conditions;
        // the conditions of each number; an owed one has none yet
        let numbers: Vec<&[value::Condition]> = match self {
            Self::Group(_) | Self::Table(_) => Vec::new(),
            Self::Fact(_, fact) => fact.numbers().map(inside).collect(),
            Self::Row(_, row) => row.values().map(|q| q.value.conditions()).collect(),
        };
        let replaced = |outer: &Condition| {
            let same = |c: &value::Condition| value::same_name(c, &outer.condition);
            own.iter().any(|c| same(&c.condition))
                || (!numbers.is_empty() && numbers.iter().all(|held| held.iter().any(same)))
        };
        let inherited = self.outer().map_or(&[][..], |outer| &outer.conditions);
        inherited
            .iter()
            .filter(|c| !replaced(c))
            .chain(own)
            .collect()
    }
}

impl FactSet {
    /// The element with this id: `abs`, `abs.vbus`, `j701.h0`. Of an id declared twice it is the first.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<Element<'_>> {
        let declared = self.ids.get(id)?;
        let (item, child) = declared.target?;
        match (self.file(declared.span).items.get(item)?, child) {
            (Item::Group(group), None) => Some(Element::Group(group)),
            (Item::Group(group), Some(fact)) => {
                group.facts.get(fact).map(|f| Element::Fact(group, f))
            }
            (Item::Table(table), None) => Some(Element::Table(table)),
            (Item::Table(table), Some(row)) => table.rows.get(row).map(|r| Element::Row(table, r)),
        }
    }

    /// Where an id is declared. It also answers for an element that has problems and is therefore not in the model,
    /// so that a reference to it is not reported as a second error.
    #[must_use]
    pub fn declared(&self, id: &str) -> Option<Span> {
        self.ids.get(id).map(|d| d.span)
    }

    /// Every declared id with its place, sorted by id.
    pub fn ids(&self) -> impl Iterator<Item = (&str, Span)> {
        self.ids.iter().map(|(id, d)| (id.as_str(), d.span))
    }

    /// Whether every file was parsed. If not, an id that is not declared may stand in a file that could not be read.
    #[must_use]
    pub fn is_whole(&self) -> bool {
        self.files.iter().all(|f| f.parsed)
    }

    /// The file a span lies in.
    ///
    /// # Panics
    ///
    /// When the span comes from another set.
    #[must_use]
    pub fn file(&self, span: Span) -> &FactFile {
        self.files
            .get(span.file.0)
            .expect("a span is only used with the set it was read into")
    }

    /// The lines a span covers, from 1: the range a proofread stamp takes.
    ///
    /// # Panics
    ///
    /// When the span comes from another set.
    #[must_use]
    pub fn lines(&self, span: Span) -> RangeInclusive<usize> {
        let text = &self.file(span).text;
        line_column(text, span.start).0..=line_column(text, span.end).0
    }

    /// A problem at `span`, with its line and column worked out.
    ///
    /// # Panics
    ///
    /// When the span comes from another set.
    #[must_use]
    pub fn problem(&self, kind: ProblemKind, span: Span, message: impl Into<String>) -> Problem {
        self.file(span).problem(kind, span, message)
    }
}

/// One fact file.
#[derive(Clone, Debug)]
pub struct FactFile {
    /// The path as it was given to the reader.
    pub path: PathBuf,
    /// The text the spans point into; empty when the file could not be read.
    pub text: String,
    /// Whether the text is KDL and its nodes were looked at.
    pub parsed: bool,
    /// The `facts` node.
    pub header: Option<Header>,
    /// Groups and tables in file order, without those that have no usable id or label.
    pub items: Vec<Item>,
}

impl FactFile {
    pub(crate) fn problem(
        &self,
        kind: ProblemKind,
        span: Span,
        message: impl Into<String>,
    ) -> Problem {
        let (line, column) = line_column(&self.text, span.start);
        Problem {
            kind,
            path: self.path.clone(),
            line,
            column,
            span,
            message: message.into(),
        }
    }
}

/// The first node of a file: `facts version=1 product="Portwright" rev="B"`.
#[derive(Clone, Debug)]
pub struct Header {
    /// The whole node.
    pub span: Span,
    /// The product the facts are about.
    pub product: Text,
    /// Its revision.
    pub rev: Text,
}

/// What stands at the top level of a file, after the header.
#[derive(Clone, Debug)]
pub enum Item {
    /// Facts under one heading.
    Group(Group),
    /// Rows with the same columns.
    Table(Table),
}

/// `group abs label="Absolute maximum ratings" { ... }`
#[derive(Clone, Debug)]
pub struct Group {
    /// The whole node.
    pub span: Span,
    /// Its id.
    pub id: Text,
    /// The heading.
    pub label: Text,
    /// What it says for itself and hands on to its facts.
    pub own: Details,
    /// The facts, in file order.
    pub facts: Vec<Fact>,
}

/// `fact vbus label="VBUS, either port" min="-0.3 V" max="22 V" status=target { ... }`
#[derive(Clone, Debug)]
pub struct Fact {
    /// The whole node, comments before and after it not included.
    pub span: Span,
    /// The last part of its id, as written.
    pub name: Text,
    /// Its id, `abs.vbus`.
    pub id: String,
    /// What the fact is called.
    pub label: Text,
    /// What it states, as written.
    pub form: Form,
    /// What it states, as one value: `min`, `typ` and `max` joined, without what is owed. `None` for a text and when
    /// everything is owed.
    pub value: Option<Value>,
    /// The unit of what is owed; there exactly when a number is owed and no other bound is written.
    pub unit: Option<Unit>,
    /// The number is written but not decided.
    pub unsettled: bool,
    /// What the fact says for itself; [`Element::outer`] is what its group adds.
    pub own: Details,
}

/// The conditions written in a number.
fn inside(number: &Stated<Quantity>) -> &[value::Condition] {
    match number {
        Stated::Given(quantity) => quantity.value.conditions(),
        Stated::Owed(_) => &[],
    }
}

impl Fact {
    /// Its numbers, given or owed: the bounds, or the one value.
    fn numbers(&self) -> impl Iterator<Item = &Stated<Quantity>> {
        match &self.form {
            Form::Limits { min, typ, max } => [min.as_ref(), typ.as_ref(), max.as_ref()],
            Form::Value(number) => [Some(number), None, None],
            Form::Text(_) => [None, None, None],
        }
        .into_iter()
        .flatten()
    }

    /// Whether something of the fact is still `tbd`.
    #[must_use]
    pub fn is_owed(&self) -> bool {
        match &self.form {
            Form::Limits { min, typ, max } => {
                [min, typ, max].into_iter().flatten().any(Stated::is_owed)
            }
            Form::Value(number) => number.is_owed(),
            Form::Text(text) => text.is_owed(),
        }
    }
}

/// What an element says for itself: on a group, a table, a fact or a row.
///
/// The status and the conditions of a group or table also hold for what is in it, unless that says its own. This
/// holds only what is written on the element; [`Element::status`] and [`Element::conditions`] put both together.
#[derive(Clone, Debug, Default)]
pub struct Details {
    /// How far the numbers are proven.
    pub status: Option<StatusMark>,
    /// The `at` children.
    pub conditions: Vec<Condition>,
    /// The `source` children; never inherited.
    pub sources: Vec<SourceRef>,
    /// The `note` children; never inherited.
    pub notes: Vec<Note>,
}

/// `status=target`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatusMark {
    /// The status.
    pub status: Status,
    /// The word's place.
    pub span: Span,
}

/// Something a fact or cell states, or still owes.
#[derive(Clone, Debug)]
pub enum Stated<T> {
    /// It is written.
    Given(T),
    /// `tbd`. The span is the word's.
    Owed(Span),
}

impl<T> Stated<T> {
    /// Whether it is `tbd`.
    pub const fn is_owed(&self) -> bool {
        matches!(self, Self::Owed(_))
    }

    /// What is written, if anything is.
    pub const fn given(&self) -> Option<&T> {
        match self {
            Self::Given(given) => Some(given),
            Self::Owed(_) => None,
        }
    }
}

/// The three forms of a fact.
#[derive(Clone, Debug)]
pub enum Form {
    /// Any of `min`, `typ` and `max`. One that is `None` is an empty table cell, not a value that is owed.
    Limits {
        /// The lowest value.
        min: Option<Stated<Quantity>>,
        /// The usual value.
        typ: Option<Stated<Quantity>>,
        /// The highest value.
        max: Option<Stated<Quantity>>,
    },
    /// One `value`: a quantity, a tolerance or a symmetric limit.
    Value(Stated<Quantity>),
    /// `text`, for a fact without a number.
    Text(Stated<Text>),
}

/// How far a number is proven.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Status {
    /// What the design aims for.
    Target,
    /// A considered guess.
    Estimate,
    /// From a calculation.
    Calculated,
    /// From a simulation.
    Simulated,
    /// From a measurement; needs a source.
    Measured,
    /// The limit of a part that is used.
    PartLimit,
}

impl Status {
    /// Every status, in the order they are listed to people.
    pub const ALL: [Self; 6] = [
        Self::Target,
        Self::Estimate,
        Self::Calculated,
        Self::Simulated,
        Self::Measured,
        Self::PartLimit,
    ];

    /// The word in the file.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Target => "target",
            Self::Estimate => "estimate",
            Self::Calculated => "calculated",
            Self::Simulated => "simulated",
            Self::Measured => "measured",
            Self::PartLimit => "part-limit",
        }
    }
}

/// `at "T_amb = 25 °C"`
#[derive(Clone, Debug)]
pub struct Condition {
    /// The whole node.
    pub span: Span,
    /// The condition as written.
    pub text: Text,
    /// Its name with a value or a state.
    pub condition: value::Condition,
}

/// `note "steady; see {abs.vbus.max}"`
#[derive(Clone, Debug)]
pub struct Note {
    /// The whole node.
    pub span: Span,
    /// The note with its marks as written.
    pub text: Text,
}

/// `source part=AOZ1375DI doc="Rev 2.1" at="absolute maximum ratings"`
#[derive(Clone, Debug)]
pub struct SourceRef {
    /// The whole node.
    pub span: Span,
    /// What the number comes from.
    pub origin: Origin,
    /// The place in it.
    pub at: Option<Text>,
}

/// What a source points at.
#[derive(Clone, Debug)]
pub enum Origin {
    /// `part=`, with the revision or name of its document.
    Part {
        /// The part number.
        part: Text,
        /// The document.
        doc: Option<Text>,
    },
    /// `sim=`: a simulation.
    Simulation(Text),
    /// `report=`: a test report.
    Report(Text),
    /// `calc=`: a calculation.
    Calculation(Text),
}

/// `table j701 label="J701 pinout" { ... }`
#[derive(Clone, Debug)]
pub struct Table {
    /// The whole node.
    pub span: Span,
    /// Its id.
    pub id: Text,
    /// The heading.
    pub label: Text,
    /// What it says for itself and hands on to its rows.
    pub own: Details,
    /// The columns, in file order.
    pub columns: Vec<Column>,
    /// The rows, in file order.
    pub rows: Vec<Row>,
}

/// `column kind one-of="io power gnd"`
#[derive(Clone, Debug)]
pub struct Column {
    /// The whole node.
    pub span: Span,
    /// Its name, which rows use as a property.
    pub name: Text,
    /// Its header text, where that is not the name.
    pub label: Option<Text>,
    /// What its cells hold.
    pub kind: ColumnKind,
    /// Whether a row may leave it out.
    pub optional: bool,
    /// The unit of the cells that are owed; only a value column has one.
    pub unit: Option<Unit>,
}

impl Column {
    /// The header text: the label, or else the name.
    #[must_use]
    pub fn heading(&self) -> &str {
        &self.label.as_ref().unwrap_or(&self.name).value
    }
}

/// What the cells of a column hold.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ColumnKind {
    /// Any text; the default.
    Text,
    /// A whole number.
    Integer,
    /// A quantity, `"3.3 V"`.
    Value,
    /// One of these words.
    OneOf(Vec<String>),
}

/// `row h0 pin=1 name="H0" kind=io`
#[derive(Clone, Debug)]
pub struct Row {
    /// The whole node.
    pub span: Span,
    /// The last part of its id, as written.
    pub name: Text,
    /// Its id, `j701.h0`.
    pub id: String,
    /// What the row says for itself.
    pub own: Details,
    /// One entry per column of the table, in the order of the columns; `None` where an optional one is left out.
    pub cells: Vec<Option<Stated<Cell>>>,
}

impl Row {
    /// The quantities in its value cells.
    pub fn values(&self) -> impl Iterator<Item = &Quantity> {
        self.cells.iter().filter_map(|cell| match cell {
            Some(Stated::Given(Cell::Value(quantity))) => Some(quantity),
            _ => None,
        })
    }
}

/// A cell of a row; which one it is follows from its [`ColumnKind`].
#[derive(Clone, Debug)]
pub enum Cell {
    /// Of a text column.
    Text(Text),
    /// Of an integer column, with its place.
    Integer(i64, Span),
    /// Of a value column.
    Value(Quantity),
    /// Of a one-of column: one of its words.
    Word(Text),
}
