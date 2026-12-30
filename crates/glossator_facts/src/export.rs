//! The export: checked facts as one JSON document for the programs that print them.
//!
//! [`export`] turns a [`Checked`] set without problems into a [`Document`], and [`Document::to_json`] writes it. The
//! same files give the same bytes: there is no time and no absolute path in it. `docs/export.md` describes every
//! field for those who read the JSON; a change of its shape needs a new [`VERSION`].

use std::fmt::{self, Write as _};
use std::path::Component;

use serde::Serialize;
use sha2::{Digest as _, Sha256};

use crate::check::Checked;
use crate::markup::{self, Piece, Target, Unresolved};
use crate::model::{self, ColumnKind, Element, FactFile, FactSet, Form, Header, Origin};
use crate::value::{self, Decimal, Num, Unit, UnitExpr, Value};
use crate::{FileIndex, Problem, ProblemKind, Text};

/// The version of the document's shape, its field `version`.
pub const VERSION: u32 = 1;

/// How many texts may insert each other in a row. A circle of references ends here too, if no check found it before.
const REFERENCE_DEPTH_MAX: usize = 32;
/// The most text all references together may insert, in bytes: a few short texts that insert each other several
/// times would otherwise grow without end.
// spirit-level: allow(C0033) compared with `str::len` alone, which is a plain usize of bytes
const INSERTED_BYTES_MAX: usize = 16 * 1024 * 1024;

/// All facts, ready to be written as JSON.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Document {
    /// [`VERSION`].
    pub version: u32,
    /// The product the facts are about.
    pub product: String,
    /// Its revision.
    pub rev: String,
    /// What the document was made from.
    pub inputs: Inputs,
    /// Groups and tables, by file in the order given, then by place.
    pub items: Vec<Item>,
}

/// The fact files a document was made from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Inputs {
    /// SHA-256 over the names and bytes of the files, in hex.
    pub sha256: String,
    /// The files, named from the folder they have in common.
    pub files: Vec<String>,
}

/// A group or a table.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Item {
    /// Facts under one heading.
    Group(Group),
    /// Rows with the same columns.
    Table(Table),
}

/// Facts under one heading.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Group {
    /// Its id, `abs`.
    pub id: String,
    /// The heading.
    pub label: String,
    /// Status, conditions, sources and notes.
    #[serde(flatten)]
    pub details: Details,
    /// The facts, in file order.
    pub facts: Vec<Fact>,
}

/// A table with its columns and rows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Table {
    /// Its id, `j701`.
    pub id: String,
    /// The heading.
    pub label: String,
    /// Status, conditions, sources and notes.
    #[serde(flatten)]
    pub details: Details,
    /// The columns, in file order.
    pub columns: Vec<Column>,
    /// The rows, in file order.
    pub rows: Vec<Row>,
}

/// One fact.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Fact {
    /// Its whole id, `abs.vbus`.
    pub id: String,
    /// The last part of the id.
    pub name: String,
    /// What the fact is called.
    pub label: String,
    /// Which of the fields below the fact uses.
    pub form: FactForm,
    /// The unit all numbers of the fact are given in; empty for a plain number, `None` for a text.
    pub unit: Option<String>,
    /// The number is written but not decided.
    pub unsettled: bool,
    /// The lowest value; `None` is an empty table cell.
    pub min: Option<Stated<Limit>>,
    /// The usual value.
    pub typ: Option<Stated<Limit>>,
    /// The highest value.
    pub max: Option<Stated<Limit>>,
    /// The one value of the form `value`.
    pub value: Option<Stated<Quantity>>,
    /// The text of the form `text`.
    pub text: Option<Stated<Prose>>,
    /// Status, conditions, sources and notes.
    #[serde(flatten)]
    pub details: Details,
}

/// The three forms of a fact.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum FactForm {
    /// Any of `min`, `typ` and `max`.
    Limits,
    /// `value`.
    Value,
    /// `text`.
    Text,
}

/// Something that is written, or still owed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "kebab-case")]
pub enum Stated<T> {
    /// It is written.
    Given(Box<T>),
    /// `tbd`.
    Tbd {
        /// The unit it will have, where it is a number.
        unit: Option<String>,
    },
}

/// What groups, tables, facts and rows all have.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Details {
    /// How far the numbers are proven.
    pub status: Status,
    /// Where the numbers hold.
    pub conditions: Conditions,
    /// Where the numbers come from.
    pub sources: Vec<Source>,
    /// The notes, each with its marks taken apart.
    pub notes: Vec<Prose>,
}

/// The status that holds, on the side it comes from: at most one of the two is there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Status {
    /// Written on the element.
    pub own: Option<&'static str>,
    /// From the group or table around it.
    pub inherited: Option<&'static str>,
}

/// The `at` conditions that hold, by where they are written.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Conditions {
    /// Written on the element.
    pub own: Vec<Condition>,
    /// From the group or table around it, without those the element replaces.
    pub inherited: Vec<Condition>,
}

/// One condition.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Condition {
    /// The canonical text, `T_amb = 25 °C`.
    pub text: String,
    /// The same text with the name's subscript taken apart, by the rule of notes.
    pub spans: Vec<TextSpan>,
    /// How the name and the value belong together.
    pub kind: ConditionKind,
    /// The name, or the axis of a state; `None` for a state without an axis.
    pub name: Option<String>,
    /// The value; `None` for a state.
    pub value: Option<Quantity>,
    /// The state, `charging`.
    pub state: Option<String>,
}

/// The kinds of a condition.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ConditionKind {
    /// `NAME = value`.
    Equals,
    /// `NAME in value`.
    In,
    /// `when AXIS = STATE`.
    When,
}

/// Where a number comes from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Source {
    /// What kind of source.
    pub kind: SourceKind,
    /// The part, simulation, report or calculation.
    pub name: String,
    /// The document of a part.
    pub doc: Option<String>,
    /// The place in it.
    pub at: Option<String>,
}

/// The kinds of a source, with the words of the fact file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum SourceKind {
    /// A part's document.
    Part,
    /// A simulation.
    Sim,
    /// A test report.
    Report,
    /// A calculation.
    Calc,
}

/// One of `min`, `typ` and `max`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Limit {
    /// The number.
    #[serde(flatten)]
    pub number: Number,
    /// The conditions written in the number itself.
    pub conditions: Vec<Condition>,
}

/// One number.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Number {
    /// Decimal text in `unit`, with `-` for minus.
    pub decimal: String,
    /// Whether `decimal` is rounded, because no finite decimal exists.
    pub rounded: bool,
    /// The unit's text; empty for a plain number.
    pub unit: String,
    /// The exact value in coherent SI: a decimal, or a fraction `1/3` where no finite decimal exists.
    pub si: String,
}

/// A quantity in any notation: a number, a range, a tolerance, a limit, a union.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Quantity {
    /// The canonical text without the conditions, `±6 kV`.
    pub text: String,
    /// The unit the numbers are given in; empty for a plain number.
    pub unit: String,
    /// How it is written, and its ends.
    #[serde(flatten)]
    pub range: Range,
    /// The typical value.
    pub typ: Option<Number>,
    /// The ranges of a union as written; empty for anything else.
    pub alternatives: Vec<Range>,
    /// The conditions written in the quantity itself.
    pub conditions: Vec<Condition>,
}

/// A range with the way it is written.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Range {
    /// The notation.
    pub written: Written,
    /// The lower end; `None` is unbounded.
    pub min: Option<Number>,
    /// The upper end; `None` is unbounded.
    pub max: Option<Number>,
    /// The middle of a tolerance.
    pub nominal: Option<Number>,
    /// How far a tolerance goes below the middle.
    pub minus: Option<Width>,
    /// How far a tolerance goes above the middle.
    pub plus: Option<Width>,
}

/// One side of a tolerance as written: a difference, or a share of the middle.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Width {
    /// Decimal text without a sign.
    pub decimal: String,
    /// The unit's text: `%`, or a unit like that of the middle.
    pub unit: String,
}

/// The notations of a quantity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Written {
    /// `22 V`.
    Single,
    /// `9..36 V`.
    Range,
    /// `1 A ±10 %` or `10 V −20 % +80 %`.
    Tolerance,
    /// `±6 kV`.
    Symmetric,
    /// `≥ 1 kΩ`.
    AtLeast,
    /// `≤ 5 A`.
    AtMost,
    /// `3.3 V or 5 V`.
    Union,
    /// `typ 5 V`, without any limit.
    Typical,
}

/// A text with its marks taken apart.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Prose {
    /// The whole text without formatting.
    pub text: String,
    /// The same text in pieces.
    pub spans: Vec<TextSpan>,
}

/// A piece of a text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum TextSpan {
    /// Plain text.
    Text {
        /// The text.
        text: String,
    },
    /// Code, written in backticks.
    Code {
        /// The code without the backticks.
        text: String,
    },
    /// A name with a subscript, `V_IH`.
    Subscript {
        /// `V`.
        base: String,
        /// `IH`.
        sub: String,
    },
    /// Another fact, inserted.
    Reference {
        /// The id of the fact or row.
        id: String,
        /// Its field or column.
        field: String,
        /// Whether it is written or owed.
        state: ReferenceState,
        /// What it says, without formatting; `tbd` where it is owed.
        text: String,
        /// What it says, in pieces.
        spans: Vec<Self>,
    },
}

/// Whether what a reference inserts is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReferenceState {
    /// It is written.
    Given,
    /// `tbd`.
    Tbd,
}

/// A column of a table.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Column {
    /// Its name in the rows.
    pub name: String,
    /// The header text.
    pub heading: String,
    /// What its cells hold.
    #[serde(rename = "type")]
    pub kind: ColumnType,
    /// The words of a one-of column; empty for any other.
    pub words: Vec<String>,
    /// Whether a row may leave it out.
    pub optional: bool,
    /// The unit of the cells that are owed.
    pub unit: Option<String>,
}

/// The types of a column.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ColumnType {
    /// Any text.
    Text,
    /// A whole number.
    Integer,
    /// A quantity.
    Value,
    /// One of the column's words.
    OneOf,
}

/// A row of a table.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Row {
    /// Its whole id, `j701.h0`.
    pub id: String,
    /// The last part of the id.
    pub name: String,
    /// One entry per column, in the order of the columns; `None` where an optional one is left out.
    pub cells: Vec<Option<Stated<Cell>>>,
    /// Status, conditions, sources and notes.
    #[serde(flatten)]
    pub details: Details,
}

/// A cell of a row.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Cell {
    /// Of a text column.
    Text(Prose),
    /// Of an integer column.
    Integer {
        /// The number.
        value: i64,
    },
    /// Of a value column.
    Value(Box<Quantity>),
    /// Of a one-of column.
    OneOf {
        /// The word.
        word: String,
    },
}

/// Why there is no document.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ExportError {
    /// The facts have problems; there is at least one.
    Problems(Vec<Problem>),
    /// There is no fact file.
    NoFiles,
    /// Some files are named by an absolute path and others are not below the same folder, so they have no names that
    /// are the same on every machine.
    NoCommonFolder,
}

impl fmt::Display for ExportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Problems(problems) => {
                f.write_str("the facts have problems, so they are not exported")?;
                problems.iter().try_for_each(|p| write!(f, "\n{p}"))
            }
            Self::NoFiles => f.write_str("there is no fact file to export"),
            Self::NoCommonFolder => f.write_str(
                "the fact files have no folder in common; name all of them by a relative or all by an absolute path",
            ),
        }
    }
}

impl std::error::Error for ExportError {}

impl From<Problem> for ExportError {
    fn from(problem: Problem) -> Self {
        Self::Problems(vec![problem])
    }
}

/// Turns checked facts into the document.
///
/// # Errors
///
/// When the check found problems, when there is no file, and when the files are about different products or
/// revisions.
pub fn export(checked: &Checked) -> Result<Document, ExportError> {
    if !checked.problems.is_empty() {
        return Err(ExportError::Problems(checked.problems.clone()));
    }
    let set = &checked.set;
    let header = shared_header(set)?;
    let files = file_names(&set.files).ok_or(ExportError::NoCommonFolder)?;
    let mut exporter = Exporter {
        set,
        insertable: INSERTED_BYTES_MAX,
    };
    let items = set
        .files
        .iter()
        .flat_map(|file| &file.items)
        .map(|item| exporter.item(item))
        .collect::<Result<_, _>>()?;
    Ok(Document {
        version: VERSION,
        product: header.product.value.clone(),
        rev: header.rev.value.clone(),
        inputs: Inputs {
            sha256: digest(&set.files, &files),
            files,
        },
        items,
    })
}

impl Document {
    /// The document as indented JSON with a line break at its end.
    ///
    /// # Panics
    ///
    /// Never: every key is a string and every value has a JSON form.
    #[must_use]
    pub fn to_json(&self) -> String {
        let mut json = serde_json::to_string_pretty(self)
            .expect("every key is a string and every value has a JSON form");
        json.push('\n');
        json
    }
}

/// The header of the first file, when all files have the same product and revision.
fn shared_header(set: &FactSet) -> Result<&Header, ExportError> {
    let mut shared: Option<&Header> = None;
    for (index, file) in set.files.iter().enumerate() {
        let Some(header) = &file.header else {
            let start = crate::Span {
                file: FileIndex(index),
                start: 0,
                end: 0,
            };
            let message = "the file has no `facts` node";
            return Err(set.problem(ProblemKind::Missing, start, message).into());
        };
        let Some(first) = shared else {
            shared = Some(header);
            continue;
        };
        for (name, here, there) in [
            ("product", &header.product, &first.product),
            ("rev", &header.rev, &first.rev),
        ] {
            if here.value != there.value {
                let message = format!(
                    "`{name}` is `{}` in {}; one export is about one product and revision",
                    there.value,
                    set.file(there.span).path.display()
                );
                return Err(set.problem(ProblemKind::Form, here.span, message).into());
            }
        }
    }
    shared.ok_or(ExportError::NoFiles)
}

/// The files named from the folder they have in common, with `/` between the parts, so that a name says nothing
/// about where that folder is. `None` when they have none and a name would be an absolute path.
fn file_names(files: &[FactFile]) -> Option<Vec<String>> {
    let paths: Vec<Vec<String>> = files
        .iter()
        .map(|file| {
            let parts = file.path.components();
            parts
                .filter(|part| !matches!(part, Component::CurDir))
                .map(|part| part.as_os_str().to_string_lossy().into_owned())
                .collect()
        })
        .collect();
    let folders = |path: &Vec<String>| path.len().saturating_sub(1);
    let (first, others) = paths.split_first()?;
    let shared = others.iter().fold(folders(first), |shared, other| {
        first
            .iter()
            .zip(other)
            .take(shared.min(folders(other)))
            .take_while(|(a, b)| a == b)
            .count()
    });
    if shared == 0 && files.iter().any(|file| file.path.is_absolute()) {
        return None;
    }
    Some(paths.iter().map(|path| path[shared..].join("/")).collect())
}

/// SHA-256 over each file's name and text. The length stands before each of them, so that no two sets of files give
/// the same bytes.
fn digest(files: &[FactFile], names: &[String]) -> String {
    let mut hasher = Sha256::new();
    for (file, name) in files.iter().zip(names) {
        for part in [name, &file.text] {
            hasher.update(format!("{}:", part.len()).as_bytes());
            hasher.update(part.as_bytes());
        }
    }
    hasher
        .finalize()
        .iter()
        .fold(String::new(), |mut hex, byte| {
            write!(hex, "{byte:02x}").expect("a string takes all text");
            hex
        })
}

/// Which number of a value.
#[derive(Clone, Copy)]
enum End {
    Min,
    Typ,
    Max,
}

/// The unit numbers are given in.
struct Shown<'v> {
    expr: &'v UnitExpr,
    text: String,
}

impl<'v> Shown<'v> {
    fn of(value: &'v Value) -> Self {
        Self {
            expr: value.unit(),
            text: value.unit_text(),
        }
    }
}

/// Turns elements of the model into those of the document.
struct Exporter<'s> {
    set: &'s FactSet,
    /// How many bytes references may still insert.
    insertable: usize,
}

impl Exporter<'_> {
    fn item(&mut self, item: &model::Item) -> Result<Item, Problem> {
        Ok(match item {
            model::Item::Group(group) => Item::Group(Group {
                id: group.id.value.clone(),
                label: group.label.value.clone(),
                details: self.details(Element::Group(group))?,
                facts: group
                    .facts
                    .iter()
                    .map(|fact| self.fact(group, fact))
                    .collect::<Result<_, _>>()?,
            }),
            model::Item::Table(table) => Item::Table(Table {
                id: table.id.value.clone(),
                label: table.label.value.clone(),
                details: self.details(Element::Table(table))?,
                columns: table
                    .columns
                    .iter()
                    .map(|column| self.column(column))
                    .collect::<Result<_, _>>()?,
                rows: table
                    .rows
                    .iter()
                    .map(|row| self.row(table, row))
                    .collect::<Result<_, _>>()?,
            }),
        })
    }

    fn details(&mut self, element: Element<'_>) -> Result<Details, Problem> {
        let own = element.own();
        let word = |mark: model::StatusMark| mark.status.word();
        let status = Status {
            own: own.status.map(word),
            inherited: element.status().filter(|_| own.status.is_none()).map(word),
        };
        // the element's own conditions are the last ones
        let held = element.conditions();
        let (inherited, own_conditions) = held.split_at(held.len() - own.conditions.len());
        let conditions = |all: &[&model::Condition]| {
            all.iter()
                .map(|c| self.condition(&c.condition, c.text.span))
                .collect::<Result<Vec<_>, Problem>>()
        };
        let conditions = Conditions {
            own: conditions(own_conditions)?,
            inherited: conditions(inherited)?,
        };
        Ok(Details {
            status,
            conditions,
            sources: own.sources.iter().map(source).collect(),
            notes: own
                .notes
                .iter()
                .map(|note| self.prose(&note.text, 0))
                .collect::<Result<_, _>>()?,
        })
    }

    fn fact(&mut self, group: &model::Group, fact: &model::Fact) -> Result<Fact, Problem> {
        let unit = match (&fact.value, &fact.unit) {
            (Some(value), _) => Some(value.unit_text()),
            (None, Some(unit)) => Some(self.owed_unit(unit)?),
            (None, None) => None,
        };
        let mut exported = Fact {
            id: fact.id.clone(),
            name: fact.name.value.clone(),
            label: fact.label.value.clone(),
            form: FactForm::Limits,
            unit,
            unsettled: fact.unsettled,
            min: None,
            typ: None,
            max: None,
            value: None,
            text: None,
            details: self.details(Element::Fact(group, fact))?,
        };
        let owed = Stated::Tbd {
            unit: exported.unit.clone(),
        };
        match &fact.form {
            Form::Limits { min, typ, max } => {
                exported.min = self.limit(fact, min.as_ref(), &owed)?;
                exported.typ = self.limit(fact, typ.as_ref(), &owed)?;
                exported.max = self.limit(fact, max.as_ref(), &owed)?;
            }
            Form::Value(number) => {
                exported.form = FactForm::Value;
                exported.value = Some(match number {
                    model::Stated::Given(quantity) => {
                        let quantity = self.quantity(&quantity.value, quantity.text.span)?;
                        Stated::Given(Box::new(quantity))
                    }
                    model::Stated::Owed(_) => Stated::Tbd {
                        unit: exported.unit.clone(),
                    },
                });
            }
            Form::Text(text) => {
                exported.form = FactForm::Text;
                exported.text = Some(match text {
                    model::Stated::Given(text) => Stated::Given(Box::new(self.prose(text, 0)?)),
                    model::Stated::Owed(_) => Stated::Tbd { unit: None },
                });
            }
        }
        Ok(exported)
    }

    /// One of min, typ and max, in the unit of the whole fact.
    fn limit(
        &self,
        fact: &model::Fact,
        stated: Option<&model::Stated<value::Quantity>>,
        owed: &Stated<Limit>,
    ) -> Result<Option<Stated<Limit>>, Problem> {
        let quantity = match stated {
            None => return Ok(None),
            Some(model::Stated::Owed(_)) => return Ok(Some(owed.clone())),
            Some(model::Stated::Given(quantity)) => quantity,
        };
        let at = quantity.text.span;
        let whole = fact.value.as_ref();
        let whole = whole.ok_or_else(|| self.wrong(at, "min, typ and max do not fit together"))?;
        // a limit is one quantity, so both of its ends are that number
        let number = self
            .number(&quantity.value, End::Min, &Shown::of(whole), at)?
            .ok_or_else(|| self.wrong(at, "a limit is one quantity"))?;
        Ok(Some(Stated::Given(Box::new(Limit {
            number,
            conditions: self.conditions(&quantity.value, at)?,
        }))))
    }

    fn column(&self, column: &model::Column) -> Result<Column, Problem> {
        let (kind, words) = match &column.kind {
            ColumnKind::Text => (ColumnType::Text, Vec::new()),
            ColumnKind::Integer => (ColumnType::Integer, Vec::new()),
            ColumnKind::Value => (ColumnType::Value, Vec::new()),
            ColumnKind::OneOf(words) => (ColumnType::OneOf, words.clone()),
        };
        Ok(Column {
            name: column.name.value.clone(),
            heading: column.heading().to_owned(),
            kind,
            words,
            optional: column.optional,
            unit: self.column_unit(column)?,
        })
    }

    fn column_unit(&self, column: &model::Column) -> Result<Option<String>, Problem> {
        let unit = column.unit.as_ref();
        unit.map(|unit| self.owed_unit(unit)).transpose()
    }

    fn row(&mut self, table: &model::Table, row: &model::Row) -> Result<Row, Problem> {
        let mut cells = Vec::with_capacity(row.cells.len());
        for (cell, column) in row.cells.iter().zip(&table.columns) {
            cells.push(match cell {
                None => None,
                Some(model::Stated::Owed(_)) => Some(Stated::Tbd {
                    unit: self.column_unit(column)?,
                }),
                Some(model::Stated::Given(cell)) => Some(Stated::Given(Box::new(self.cell(cell)?))),
            });
        }
        Ok(Row {
            id: row.id.clone(),
            name: row.name.value.clone(),
            cells,
            details: self.details(Element::Row(table, row))?,
        })
    }

    fn cell(&mut self, cell: &model::Cell) -> Result<Cell, Problem> {
        Ok(match cell {
            model::Cell::Text(text) => Cell::Text(self.prose(text, 0)?),
            model::Cell::Integer(value, _) => Cell::Integer { value: *value },
            model::Cell::Value(quantity) => {
                let quantity = self.quantity(&quantity.value, quantity.text.span)?;
                Cell::Value(Box::new(quantity))
            }
            model::Cell::Word(word) => Cell::OneOf {
                word: word.value.clone(),
            },
        })
    }

    /// A text with its marks taken apart; `depth` counts the references that led here.
    fn prose(&mut self, text: &Text, depth: usize) -> Result<Prose, Problem> {
        let pieces = markup::pieces(text).map_err(|errors| {
            let first = errors.into_iter().next();
            let (span, message) =
                first.unwrap_or_else(|| (text.span, "the marks do not parse".to_owned()));
            self.set.problem(ProblemKind::Syntax, span, message)
        })?;
        let mut spans = Vec::with_capacity(pieces.len());
        for piece in pieces {
            let span = match piece {
                Piece::Text(text) => TextSpan::Text { text },
                Piece::Code(text) => TextSpan::Code { text },
                Piece::Subscript { base, sub } => TextSpan::Subscript { base, sub },
                Piece::Reference(reference) => self.reference(reference, depth)?,
            };
            push(&mut spans, span);
        }
        Ok(Prose {
            text: plain(&spans),
            spans,
        })
    }

    /// What a reference inserts.
    fn reference(
        &mut self,
        reference: markup::Reference,
        depth: usize,
    ) -> Result<TextSpan, Problem> {
        let at = reference.span;
        let name = format!("{}.{}", reference.id, reference.field);
        if depth >= REFERENCE_DEPTH_MAX {
            let message = format!(
                "`{name}` is inserted through more than {REFERENCE_DEPTH_MAX} texts, or in a circle"
            );
            return Err(self.set.problem(ProblemKind::Limit, at, message));
        }
        let target = markup::resolve(self.set, &reference).map_err(|unresolved| {
            let message = match unresolved {
                Unresolved::NoElement => format!("there is no fact or row `{}`", reference.id),
                Unresolved::NoField => {
                    format!("`{}` has no field `{}`", reference.id, reference.field)
                }
                Unresolved::EmptyField => format!("`{name}` is empty"),
            };
            self.set.problem(ProblemKind::Unknown, at, message)
        })?;
        let mut state = ReferenceState::Given;
        let spans = match target {
            Target::Quantity(quantity) => quantity_spans(&quantity.value),
            Target::Text(text) if self.has_marks(&reference) => self.prose(text, depth + 1)?.spans,
            Target::Text(text) => vec![TextSpan::Text {
                text: text.value.clone(),
            }],
            Target::Integer(number) => vec![TextSpan::Text {
                text: number.to_string(),
            }],
            Target::Owed(_) => {
                state = ReferenceState::Tbd;
                vec![TextSpan::Text {
                    text: "tbd".to_owned(),
                }]
            }
        };
        let text = plain(&spans);
        // one more than the text, so that nothing is inserted for free
        let Some(left) = self.insertable.checked_sub(text.len() + 1) else {
            let message = format!(
                "the references insert more than {} MiB of text",
                INSERTED_BYTES_MAX / (1024 * 1024)
            );
            return Err(self.set.problem(ProblemKind::Limit, at, message));
        };
        self.insertable = left;
        Ok(TextSpan::Reference {
            id: reference.id,
            field: reference.field,
            state,
            text,
            spans,
        })
    }

    /// Whether the text a reference points at has marks: a text fact and the cell of a text column do, a word of a
    /// one-of column is taken as it is.
    fn has_marks(&self, reference: &markup::Reference) -> bool {
        match self.set.get(&reference.id) {
            Some(Element::Fact(..)) => reference.field == "text",
            Some(Element::Row(table, _)) => table
                .columns
                .iter()
                .any(|c| c.name.value == reference.field && c.kind == ColumnKind::Text),
            Some(Element::Group(_) | Element::Table(_)) | None => false,
        }
    }

    /// A quantity, with the way it is written read back from its canonical text: the value itself holds only its
    /// ends. That text is the notation `si_dynamic` parses, so each part of it is a value again.
    fn quantity(&self, value: &Value, at: crate::Span) -> Result<Quantity, Problem> {
        let shown = Shown::of(value);
        let text = without_conditions(value);
        let before_typ = text.split_once("typ ").filter(|_| value.typ().is_some());
        let limits = before_typ.map_or(text.as_str(), |(before, _)| before.trim_end());
        let mut alternatives = Vec::new();
        let range = if limits.is_empty() {
            self.ends(value, Written::Typical, &shown, at)?
        } else if limits.contains(" or ") {
            alternatives = limits
                .split(" or ")
                .map(|part| self.range(part, &shown, at))
                .collect::<Result<_, _>>()?;
            self.ends(value, Written::Union, &shown, at)?
        } else {
            self.range(limits, &shown, at)?
        };
        Ok(Quantity {
            range,
            typ: self.number(value, End::Typ, &shown, at)?,
            alternatives,
            conditions: self.conditions(value, at)?,
            unit: shown.text,
            text,
        })
    }

    /// One alternative, from its canonical text.
    fn range(&self, text: &str, shown: &Shown<'_>, at: crate::Span) -> Result<Range, Problem> {
        let value = self.parsed(text, at)?;
        let tolerance = text
            .split_once(" ±")
            .map(|(nominal, both)| (nominal, both, both))
            .or_else(|| {
                let (nominal, sides) = text.split_once(" \u{2212}")?;
                let (minus, plus) = sides.split_once(" +")?;
                Some((nominal, minus, plus))
            });
        if let Some((nominal, minus, plus)) = tolerance {
            let mut range = self.ends(&value, Written::Tolerance, shown, at)?;
            range.nominal = self.number(&self.parsed(nominal, at)?, End::Min, shown, at)?;
            range.minus = self.width(minus, at)?;
            range.plus = self.width(plus, at)?;
            return Ok(range);
        }
        let written = match text.chars().next() {
            Some('±') => Written::Symmetric,
            Some('≥') => Written::AtLeast,
            Some('≤') => Written::AtMost,
            _ if text.contains("..") => Written::Range,
            _ => Written::Single,
        };
        self.ends(&value, written, shown, at)
    }

    /// The lowest and the highest end of a value.
    fn ends(
        &self,
        value: &Value,
        written: Written,
        shown: &Shown<'_>,
        at: crate::Span,
    ) -> Result<Range, Problem> {
        Ok(Range {
            written,
            min: self.number(value, End::Min, shown, at)?,
            max: self.number(value, End::Max, shown, at)?,
            nominal: None,
            minus: None,
            plus: None,
        })
    }

    /// One side of a tolerance. It has no SI value: 5 °C as a difference is 5 K, not 278.15 K.
    fn width(&self, text: &str, at: crate::Span) -> Result<Option<Width>, Problem> {
        let value = self.parsed(text, at)?;
        let number = self.number(&value, End::Min, &Shown::of(&value), at)?;
        Ok(number.map(|number| Width {
            decimal: number.decimal,
            unit: number.unit,
        }))
    }

    /// One number of a value in the unit shown; `None` where the value has none.
    fn number(
        &self,
        value: &Value,
        end: End,
        shown: &Shown<'_>,
        at: crate::Span,
    ) -> Result<Option<Number>, Problem> {
        let hull = value.ranges().hull();
        let (si, in_unit) = match end {
            End::Min => (hull.min(), value.min_in(shown.expr)),
            End::Typ => (value.typ(), value.typ_in(shown.expr)),
            End::Max => (hull.max(), value.max_in(shown.expr)),
        };
        let in_unit = in_unit.map_err(|e| self.wrong(at, e.to_string()))?;
        let (Some(si), Some(in_unit)) = (si, in_unit) else {
            return Ok(None);
        };
        let (decimal, rounded) = match in_unit.to_decimal() {
            Decimal::Exact(text) => (text, false),
            Decimal::Rounded(nearest) => (nearest.to_string(), true),
        };
        let si = match (si.to_decimal(), si) {
            (Decimal::Exact(text), _) => text,
            (Decimal::Rounded(_), Num::Exact(fraction)) => fraction.to_string(),
            _ => return Err(self.wrong(at, "this number has no exact text")),
        };
        Ok(Some(Number {
            decimal,
            rounded,
            unit: shown.text.clone(),
            si,
        }))
    }

    /// The conditions written in a quantity.
    fn conditions(&self, value: &Value, at: crate::Span) -> Result<Vec<Condition>, Problem> {
        value
            .conditions()
            .iter()
            .map(|condition| self.condition(condition, at))
            .collect()
    }

    fn condition(
        &self,
        condition: &value::Condition,
        at: crate::Span,
    ) -> Result<Condition, Problem> {
        let (kind, value, state) = match condition {
            value::Condition::Equals { value, .. } => (ConditionKind::Equals, Some(value), None),
            value::Condition::In { value, .. } => (ConditionKind::In, Some(value), None),
            value::Condition::When { state, .. } => (ConditionKind::When, None, Some(state)),
            _ => return Err(self.wrong(at, "the export has no form for this condition")),
        };
        let mut spans = Vec::new();
        if kind == ConditionKind::When {
            let text = "when ".to_owned();
            spans.push(TextSpan::Text { text });
        }
        push_condition(&mut spans, condition);
        Ok(Condition {
            text: condition.to_string(),
            spans,
            kind,
            name: name_of(condition).map(str::to_owned),
            value: value.map(|value| self.quantity(value, at)).transpose()?,
            state: state.cloned(),
        })
    }

    /// The canonical text of the unit of something that is owed.
    fn owed_unit(&self, unit: &Unit) -> Result<String, Problem> {
        // only a value gives the canonical text of a unit
        let one = self.parsed(&format!("1 {}", unit.expr), unit.text.span)?;
        Ok(one.unit_text())
    }

    /// Reads a text this module put together from a value.
    fn parsed(&self, text: &str, at: crate::Span) -> Result<Value, Problem> {
        Value::parse(text).map_err(|e| self.wrong(at, format!("`{text}`: {e}")))
    }

    fn wrong(&self, at: crate::Span, message: impl Into<String>) -> Problem {
        self.set.problem(ProblemKind::Value, at, message)
    }
}

fn source(source: &model::SourceRef) -> Source {
    let (kind, name, doc) = match &source.origin {
        Origin::Part { part, doc } => (SourceKind::Part, part, doc.as_ref()),
        Origin::Simulation(name) => (SourceKind::Sim, name, None),
        Origin::Report(name) => (SourceKind::Report, name, None),
        Origin::Calculation(name) => (SourceKind::Calc, name, None),
    };
    let text = |text: &Text| text.value.clone();
    Source {
        kind,
        name: text(name),
        doc: doc.map(text),
        at: source.at.as_ref().map(text),
    }
}

/// A value's canonical text up to its conditions.
fn without_conditions(value: &Value) -> String {
    let mut text = value.to_string();
    if !value.conditions().is_empty() {
        let starts = [" at ", " when "].map(|word| text.find(word));
        if let Some(start) = starts.into_iter().flatten().min() {
            text.truncate(start);
        }
    }
    text
}

/// A value's canonical text, with the subscripts in the names of its conditions taken apart.
fn quantity_spans(value: &Value) -> Vec<TextSpan> {
    let mut spans = vec![TextSpan::Text {
        text: without_conditions(value),
    }];
    let (mut at, mut when) = (" at ", " when ");
    for condition in value.conditions() {
        let joint = match condition {
            value::Condition::When { .. } => &mut when,
            _ => &mut at,
        };
        let text = std::mem::replace(joint, ", ").to_owned();
        push(&mut spans, TextSpan::Text { text });
        push_condition(&mut spans, condition);
    }
    spans
}

/// Adds a condition without the word `when`, its name taken apart.
fn push_condition(spans: &mut Vec<TextSpan>, condition: &value::Condition) {
    let text = condition.to_string();
    let text = text.strip_prefix("when ").unwrap_or(&text);
    let named = name_of(condition).and_then(|name| Some((name, text.strip_prefix(name)?)));
    let Some((name, rest)) = named else {
        push(
            spans,
            TextSpan::Text {
                text: text.to_owned(),
            },
        );
        return;
    };
    // a dot ends a word, in notes too: `u3.V_OUT` has the subscript `OUT`
    for (index, word) in name.split('.').enumerate() {
        if index > 0 {
            let text = ".".to_owned();
            push(spans, TextSpan::Text { text });
        }
        let word = match markup::subscript(word) {
            Some((base, sub)) => TextSpan::Subscript {
                base: base.to_owned(),
                sub: sub.to_owned(),
            },
            None => TextSpan::Text {
                text: word.to_owned(),
            },
        };
        push(spans, word);
    }
    let text = rest.to_owned();
    push(spans, TextSpan::Text { text });
}

/// The name of a condition, or the axis of a state.
fn name_of(condition: &value::Condition) -> Option<&str> {
    match condition {
        value::Condition::Equals { name, .. } | value::Condition::In { name, .. } => Some(name),
        value::Condition::When { axis, .. } => axis.as_deref(),
        _ => None,
    }
}

/// Adds a span; plain text joins the plain text before it.
fn push(spans: &mut Vec<TextSpan>, span: TextSpan) {
    if let TextSpan::Text { text } = &span
        && let Some(TextSpan::Text { text: last }) = spans.last_mut()
    {
        last.push_str(text);
        return;
    }
    spans.push(span);
}

/// The text of spans without formatting.
fn plain(spans: &[TextSpan]) -> String {
    spans.iter().fold(String::new(), |mut all, span| {
        match span {
            TextSpan::Text { text }
            | TextSpan::Code { text }
            | TextSpan::Reference { text, .. } => all.push_str(text),
            TextSpan::Subscript { base, sub } => {
                all.push_str(base);
                all.push('_');
                all.push_str(sub);
            }
        }
        all
    })
}
