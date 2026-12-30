//! The `facts` commands: check, list, show, export, edit and format the fact files, and stamp a fact by its id.
//!
//! The fact files are read with the repository root as the current folder, so that every path in the output, in a
//! problem and in the export is relative to the root, wherever the command was started.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;

use clap::Subcommand;
use clap_complete::engine::ValueCompleter as _;
use clap_complete::{ArgValueCompleter, CompletionCandidate, PathCompleter};
use glossator::Error;
use glossator_facts::check::{Checked, OpenFacts, OpenKind, check};
use glossator_facts::edit::{self, EditError};
use glossator_facts::export::{ExportError, export};
use glossator_facts::markup::{self, Piece, Reference, Target};
use glossator_facts::model::{
    Cell, ColumnKind, Condition, Details, Element, Fact, Form, Item, Origin, Row, SourceRef,
    Stated, Status, Table,
};
use glossator_facts::value::{Quantity, Unit, Value};
use glossator_facts::{FactSet, FileIndex, Problem, Reading, Span, Text, read_files};

use crate::{DIM, ERROR, Fail, ID, Lines, READ, STALE, open_cwd, paint, stamp_lines};

/// The word for a value that is owed.
const OWED: &str = "tbd";

/// The field that every element has, with what it is.
const STATUS_FIELD: (&str, &str) = ("status", "how far the number is proven");

/// The fields of a fact, with what each is.
const FACT_FIELDS: [(&str, &str); 9] = [
    ("label", "what the fact is called"),
    ("min", "the lowest value"),
    ("typ", "the usual value"),
    ("max", "the highest value"),
    ("value", "one quantity, tolerance or symmetric limit"),
    ("text", "what a fact without a number states"),
    ("unit", "the unit of a value that is tbd"),
    STATUS_FIELD,
    ("unsettled", "the number is written but not decided"),
];

/// The fields of a group or table.
const OUTER_FIELDS: [(&str, &str); 2] = [("label", "the heading"), STATUS_FIELD];

#[derive(Subcommand)]
pub(crate) enum FactsCmd {
    /// Check all fact files: every problem with its place, and every fact that is still open.
    ///
    /// Exit code 1 when there are problems. A fact that is `tbd` or `unsettled` is listed, and is no problem unless
    /// `--no-tbd` is given.
    #[command(
        after_long_help = "Examples:\n  glossator facts check\n  glossator facts check --no-tbd    before a final release"
    )]
    Check {
        /// Make every `tbd` and `unsettled` fact a problem.
        #[arg(long)]
        no_tbd: bool,
    },
    /// List the facts and table rows: id, status, label and value.
    #[command(
        after_long_help = "Examples:\n  glossator facts ls\n  glossator facts ls --tbd    only what is still open"
    )]
    Ls {
        /// Only facts with something `tbd` or `unsettled`.
        #[arg(long)]
        tbd: bool,
    },
    /// Show one fact whole: values, status, conditions, notes, sources, and what refers to it.
    #[command(
        after_long_help = "Examples:\n  glossator facts show abs.vbus    a fact\n  glossator facts show j701.h0     a table row\n  glossator facts show abs         a group with its facts"
    )]
    Show {
        /// The id: `abs.vbus`, or `abs` for a whole group or table.
        #[arg(add = ArgValueCompleter::new(vc_complete::values(ids)))]
        id: String,
    },
    /// Write all facts as one JSON document; refused while there are problems.
    #[command(
        after_long_help = "Examples:\n  glossator facts export > facts.json\n  glossator facts export --out docs/facts.json    an unchanged file is left untouched"
    )]
    Export {
        /// Write to this file instead of stdout; a file that would not change is not written.
        #[arg(long, value_name = "FILE", value_hint = clap::ValueHint::FilePath)]
        out: Option<PathBuf>,
    },
    /// Change one field of a fact in its file; comments and layout stay.
    ///
    /// An empty value removes the field. Refused when the change brings a problem that was not there before.
    #[command(
        after_long_help = "Examples:\n  glossator facts set abs.vbus max \"24 V\"\n  glossator facts set abs.vbus min \"-0.3 V\"\n  glossator facts set abs.vbus status measured\n  glossator facts set j701.h0 name H0"
    )]
    Set {
        /// The id: `abs.vbus`.
        #[arg(add = ArgValueCompleter::new(vc_complete::values(ids)))]
        id: String,
        /// The field: `max`, `status`, or a column of the table.
        #[arg(add = ArgValueCompleter::new(vc_complete::values(typed_fields)))]
        field: String,
        /// The new value, in quotes for the shell when it has spaces.
        #[arg(
            allow_hyphen_values = true,
            add = ArgValueCompleter::new(vc_complete::values(typed_values))
        )]
        value: String,
    },
    /// Bring the fact files into the canonical layout; comments stay.
    #[command(
        after_long_help = "Examples:\n  glossator facts fmt\n  glossator facts fmt --check    only say which files would change"
    )]
    Fmt {
        /// Write nothing; exit code 1 when a file is not in the canonical layout.
        #[arg(long)]
        check: bool,
    },
}

/// Why a request about facts cannot be met.
#[derive(Debug)]
pub(crate) enum Refusal {
    /// `[facts] files` is not set.
    NotConfigured,
    /// A pattern of `[facts] files` does not parse.
    Pattern {
        pattern: String,
        source: glob::PatternError,
    },
    /// A pattern of `[facts] files` leaves the repository.
    Outside(String),
    /// A pattern of `[facts] files` names no file.
    NoFile(String),
    /// A folder could not be listed.
    Walk(glob::GlobError),
    /// No element has this id; the second holds ids that end in it.
    NoFact(String, Vec<String>),
    /// The element has no such field; the last holds the ones it can have.
    NoField(String, String, Vec<String>),
    /// `stamp FILE` without lines.
    NeedsLines(PathBuf),
    /// The export refused.
    Export(Box<ExportError>),
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotConfigured => write!(
                f,
                "no fact files are configured; add this to .glossator/config.toml:\n\n[facts]\nfiles = [\"spec/*.kdl\"]"
            ),
            Self::Pattern { pattern, source } => {
                write!(
                    f,
                    ".glossator/config.toml: `{pattern}` in [facts] files: {source}"
                )
            }
            Self::Outside(pattern) => write!(
                f,
                ".glossator/config.toml: `{pattern}` in [facts] files is not a path inside the repository"
            ),
            Self::NoFile(pattern) => write!(
                f,
                ".glossator/config.toml: `{pattern}` in [facts] files matches no file"
            ),
            Self::Walk(source) => source.fmt(f),
            Self::NoFact(id, near) if near.is_empty() => write!(
                f,
                "there is no fact `{id}`; `glossator facts ls` lists the ids"
            ),
            Self::NoFact(id, near) => write!(
                f,
                "there is no fact `{id}`; is it `{}`?",
                near.join("` or `")
            ),
            // nothing is known of an element that is too broken for the model
            Self::NoField(id, field, known) if known.is_empty() => {
                write!(f, "`{id}` has no field `{field}`")
            }
            Self::NoField(id, field, known) => {
                write!(
                    f,
                    "`{id}` has no field `{field}`; it can have {}",
                    known.join(", ")
                )
            }
            Self::NeedsLines(file) => {
                let file = file.display();
                write!(
                    f,
                    "{file} needs lines: glossator stamp {file} 12-40; only the id of a fact goes without"
                )
            }
            Self::Export(source) => source.fmt(f),
        }
    }
}

pub(crate) fn run(out: &mut impl Write, cmd: FactsCmd) -> Result<ExitCode, Fail> {
    match cmd {
        FactsCmd::Check { no_tbd: true } => check_all(out, OpenFacts::Refused),
        FactsCmd::Check { no_tbd: false } => check_all(out, OpenFacts::Listed),
        FactsCmd::Ls { tbd } => list(out, tbd),
        FactsCmd::Show { id } => show(out, &id),
        FactsCmd::Export { out: file } => export_all(out, file.as_deref()),
        FactsCmd::Set { id, field, value } => set(out, &id, &field, &value),
        FactsCmd::Fmt { check } => format_all(out, check),
    }
}

/// Reads the configured fact files; from here on the current folder is the repository root.
fn read() -> Result<Reading, Fail> {
    let (repo, config) = open_cwd()?;
    if config.fact_files.is_empty() {
        return Err(Refusal::NotConfigured.into());
    }
    std::env::set_current_dir(repo.root()).map_err(|e| io_error(repo.root(), e))?;
    Ok(read_files(&files(&config.fact_files)?))
}

/// The files the patterns name, relative to the current folder: by pattern as configured, then by name, each once.
fn files(patterns: &[String]) -> Result<Vec<PathBuf>, Refusal> {
    let options = glob::MatchOptions {
        case_sensitive: true,
        require_literal_separator: true,
        require_literal_leading_dot: true,
    };
    let mut files: Vec<PathBuf> = Vec::new();
    for pattern in patterns {
        let inside = Path::new(pattern)
            .components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
        if !inside {
            return Err(Refusal::Outside(pattern.clone()));
        }
        let found = glob::glob_with(pattern, options).map_err(|source| Refusal::Pattern {
            pattern: pattern.clone(),
            source,
        })?;
        let mut none = true;
        for path in found {
            let path = path.map_err(Refusal::Walk)?;
            // a link to nothing goes on to the reader, which says that the file cannot be read
            if path.exists() && !path.is_file() {
                continue;
            }
            none = false;
            // `./spec/a.kdl` and `spec/a.kdl` are one file
            let path: PathBuf = path
                .components()
                .filter(|c| *c != Component::CurDir)
                .collect();
            if !files.contains(&path) {
                files.push(path);
            }
        }
        if none {
            return Err(Refusal::NoFile(pattern.clone()));
        }
    }
    Ok(files)
}

fn io_error(path: &Path, source: std::io::Error) -> Fail {
    Fail::Glossator(Error::Io {
        path: path.to_path_buf(),
        source,
    })
}

// ---------------------------------------------------------------------------------------------------------------
// check
// ---------------------------------------------------------------------------------------------------------------

fn check_all(out: &mut impl Write, open: OpenFacts) -> Result<ExitCode, Fail> {
    // with --no-tbd what is open is among the problems already
    let list_open = matches!(open, OpenFacts::Listed);
    let checked = check(read()?, open);
    report(out, &checked.set, &checked.problems)?;
    if list_open && !checked.open.is_empty() {
        if !checked.problems.is_empty() {
            writeln!(out)?;
        }
        write_open(out, &checked)?;
    }
    let facts = elements(&checked.set)
        .filter(|e| matches!(e, Element::Fact(..) | Element::Row(..)))
        .count();
    let problems = counted(checked.problems.len(), "problem");
    let problems = if checked.problems.is_empty() {
        paint(READ, problems)
    } else {
        paint(ERROR, problems)
    };
    let mut summary = format!(
        "{} in {}: {problems}",
        counted(facts, "fact"),
        counted(checked.set.files.len(), "file")
    );
    if list_open {
        summary = format!("{summary}, {} open", checked.open.len());
    }
    writeln!(out, "{summary}")?;
    Ok(outcome(&checked.problems))
}

fn write_open(out: &mut impl Write, checked: &Checked) -> Result<(), Fail> {
    writeln!(out, "{}", paint(DIM, "still open:"))?;
    let width = widest(checked.open.iter().map(|o| o.id.as_str()));
    for open in &checked.open {
        let word = match open.kind {
            OpenKind::Owed => OWED,
            OpenKind::Unsettled => "unsettled",
        };
        let label = checked.set.get(&open.id).map_or_else(String::new, title);
        writeln!(
            out,
            "  {}  {}  {}  {label}",
            paint(ID, format!("{:width$}", open.id)),
            paint(STALE, format!("{word:9}")),
            place(&checked.set, open.span),
        )?;
    }
    Ok(())
}

/// Exit code 1 when there are problems.
fn outcome(problems: &[Problem]) -> ExitCode {
    if problems.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// Prints each problem as `file:line:column: message`, with its line and a mark under the place.
fn report(out: &mut impl Write, set: &FactSet, problems: &[Problem]) -> Result<(), Fail> {
    for problem in problems {
        writeln!(
            out,
            "{}: {}",
            paint(
                ERROR,
                printable(&format!(
                    "{}:{}:{}",
                    problem.path.display(),
                    problem.line,
                    problem.column
                ))
            ),
            printable(&problem.message)
        )?;
        let text = set
            .files
            .get(problem.span.file.0)
            .map_or("", |file| &file.text);
        if let Some((line, mark)) = excerpt(text, problem.span) {
            let number = problem.line.to_string();
            let gutter = " ".repeat(number.len());
            writeln!(out, "  {} {line}", paint(DIM, format!("{number} |")))?;
            writeln!(
                out,
                "  {} {}",
                paint(DIM, format!("{gutter} |")),
                paint(ERROR, mark)
            )?;
        }
    }
    Ok(())
}

/// The line a span starts on, and what goes under it: white space up to the place, then a `^` per character of the
/// span on that line. `None` where there is no text to show.
fn excerpt(text: &str, span: Span) -> Option<(String, String)> {
    let start = text.get(..span.start)?.rfind('\n').map_or(0, |at| at + 1);
    let line = text.get(start..)?.lines().next()?;
    if line.trim().is_empty() {
        return None;
    }
    let bom = '\u{feff}';
    let before = text.get(start..span.start)?.trim_start_matches(bom);
    let end = span.end.min(start + line.len());
    let marked = text.get(span.start..end).map_or(0, |t| t.chars().count());
    let mut mark: String = before
        .chars()
        .map(|c| if c == '\t' { '\t' } else { ' ' })
        .collect();
    mark.push_str(&"^".repeat(marked.max(1)));
    let line = line
        .trim_start_matches(bom)
        .chars()
        .map(|c| if c == '\t' { c } else { visible(c) })
        .collect();
    Some((line, mark))
}

/// Text of a fact file on one line. Control characters are replaced: they could steer the terminal.
fn printable(text: &str) -> String {
    text.chars()
        .map(|c| {
            if matches!(c, '\n' | '\t') {
                ' '
            } else {
                visible(c)
            }
        })
        .collect()
}

fn visible(c: char) -> char {
    if c.is_control() {
        char::REPLACEMENT_CHARACTER
    } else {
        c
    }
}

/// `1 problem`, `2 problems`.
fn counted(count: usize, what: &str) -> String {
    let plural = if count == 1 { "" } else { "s" };
    format!("{count} {what}{plural}")
}

/// `spec/power.kdl:12`
fn place(set: &FactSet, span: Span) -> String {
    let path = printable(&set.file(span).path.display().to_string());
    format!("{path}:{}", set.lines(span).start())
}

fn widest<'a>(texts: impl Iterator<Item = &'a str>) -> usize {
    texts.map(|t| t.chars().count()).max().unwrap_or(0)
}

// ---------------------------------------------------------------------------------------------------------------
// elements as text
// ---------------------------------------------------------------------------------------------------------------

/// Every group, fact, table and row, in file order.
fn elements(set: &FactSet) -> impl Iterator<Item = Element<'_>> {
    set.files
        .iter()
        .flat_map(|file| &file.items)
        .flat_map(|item| {
            let (outer, inner) = match item {
                Item::Group(group) => (Element::Group(group), facts_of(Element::Group(group))),
                Item::Table(table) => (Element::Table(table), facts_of(Element::Table(table))),
            };
            std::iter::once(outer).chain(inner)
        })
}

/// The facts of a group, the rows of a table.
fn facts_of(element: Element<'_>) -> Vec<Element<'_>> {
    match element {
        Element::Group(group) => group
            .facts
            .iter()
            .map(|f| Element::Fact(group, f))
            .collect(),
        Element::Table(table) => table.rows.iter().map(|r| Element::Row(table, r)).collect(),
        Element::Fact(..) | Element::Row(..) => Vec::new(),
    }
}

fn id_of(element: Element<'_>) -> &str {
    match element {
        Element::Group(group) => &group.id.value,
        Element::Fact(_, fact) => &fact.id,
        Element::Table(table) => &table.id.value,
        Element::Row(_, row) => &row.id,
    }
}

const fn span_of(element: Element<'_>) -> Span {
    match element {
        Element::Group(group) => group.span,
        Element::Fact(_, fact) => fact.span,
        Element::Table(table) => table.span,
        Element::Row(_, row) => row.span,
    }
}

/// The label; for a row, which has none, its cells.
fn title(element: Element<'_>) -> String {
    match element {
        Element::Group(group) => printable(&group.label.value),
        Element::Fact(_, fact) => printable(&fact.label.value),
        Element::Table(table) => printable(&table.label.value),
        Element::Row(..) => summary(element),
    }
}

/// What the element states on one line: `min −0.3 V, max 22 V`. Nothing for a group or table.
fn summary(element: Element<'_>) -> String {
    let stated = stated(element);
    match (element, &stated[..]) {
        (Element::Fact(..), [("value" | "text", only)]) => only.clone(),
        _ => stated
            .iter()
            .map(|(name, text)| format!("{name} {text}"))
            .collect::<Vec<_>>()
            .join(", "),
    }
}

/// Each bound, value, text or cell with its name.
fn stated(element: Element<'_>) -> Vec<(&str, String)> {
    match element {
        Element::Group(_) | Element::Table(_) => Vec::new(),
        Element::Fact(_, fact) => stated_by_fact(fact),
        Element::Row(table, row) => cells(table, row),
    }
}

fn stated_by_fact(fact: &Fact) -> Vec<(&'static str, String)> {
    let unit = fact.unit.as_ref().map_or_else(
        || {
            fact.value
                .as_ref()
                .map_or_else(String::new, Value::unit_text)
        },
        |unit| printable(&unit.text.value),
    );
    let number = |stated: &Stated<Quantity>| match stated {
        Stated::Given(quantity) => quantity.value.to_string(),
        Stated::Owed(_) => owed(&unit),
    };
    match &fact.form {
        Form::Limits { min, typ, max } => [("min", min), ("typ", typ), ("max", max)]
            .into_iter()
            .filter_map(|(name, limit)| limit.as_ref().map(|l| (name, number(l))))
            .collect(),
        Form::Value(value) => vec![("value", number(value))],
        Form::Text(Stated::Given(text)) => vec![("text", printable(&text.value))],
        Form::Text(Stated::Owed(_)) => vec![("text", OWED.to_owned())],
    }
}

fn cells<'a>(table: &'a Table, row: &'a Row) -> Vec<(&'a str, String)> {
    table
        .columns
        .iter()
        .zip(&row.cells)
        .filter_map(|(column, cell)| {
            let text = match cell.as_ref()? {
                Stated::Given(Cell::Text(text) | Cell::Word(text)) => printable(&text.value),
                Stated::Given(Cell::Integer(number, _)) => number.to_string(),
                Stated::Given(Cell::Value(quantity)) => quantity.value.to_string(),
                Stated::Owed(_) => {
                    let unit = column.unit.as_ref().map(|u: &Unit| u.text.value.as_str());
                    owed(&printable(unit.unwrap_or_default()))
                }
            };
            Some((column.name.value.as_str(), text))
        })
        .collect()
}

/// `tbd V`, or `tbd` where nothing gives the unit.
fn owed(unit: &str) -> String {
    format!("{OWED} {unit}").trim_end().to_owned()
}

// ---------------------------------------------------------------------------------------------------------------
// ls and show
// ---------------------------------------------------------------------------------------------------------------

fn list(out: &mut impl Write, only_open: bool) -> Result<ExitCode, Fail> {
    let checked = check(read()?, OpenFacts::Listed);
    let rows: Vec<Element<'_>> = elements(&checked.set)
        .filter(|e| matches!(e, Element::Fact(..) | Element::Row(..)))
        .filter(|e| !only_open || checked.open.iter().any(|o| o.id == id_of(*e)))
        .collect();
    if rows.is_empty() {
        let none = if only_open {
            "nothing is tbd or unsettled"
        } else {
            "no facts"
        };
        writeln!(out, "{}", paint(DIM, none))?;
    }
    write_rows(out, &rows, "")?;
    // what has problems is missing in the list, so they are never left unsaid
    report(&mut anstream::stderr(), &checked.set, &checked.problems)?;
    Ok(outcome(&checked.problems))
}

/// One line per fact or row: id, status, label and value.
fn write_rows(out: &mut impl Write, rows: &[Element<'_>], indent: &str) -> Result<(), Fail> {
    let statuses: Vec<String> = rows.iter().map(|e| status_words(*e)).collect();
    let labels: Vec<String> = rows
        .iter()
        .map(|e| match e {
            Element::Row(..) => String::new(),
            _ => title(*e),
        })
        .collect();
    let ids = widest(rows.iter().map(|e| id_of(*e)));
    let status_width = widest(statuses.iter().map(String::as_str));
    let label_width = widest(labels.iter().map(String::as_str));
    for ((element, status), label) in rows.iter().zip(&statuses).zip(&labels) {
        let status = format!("{status:status_width$}");
        let status = if is_unsettled(*element) {
            paint(STALE, status)
        } else {
            paint(DIM, status)
        };
        writeln!(
            out,
            "{indent}{}  {status}  {label:label_width$}  {}",
            paint(ID, format!("{:ids$}", id_of(*element))),
            summary(*element)
        )?;
    }
    Ok(())
}

const fn is_unsettled(element: Element<'_>) -> bool {
    matches!(element, Element::Fact(_, fact) if fact.unsettled)
}

/// `target`, `target, unsettled`, or `-` for a fact without a number.
fn status_words(element: Element<'_>) -> String {
    let status = element.status().map_or("-", |mark| mark.status.word());
    if is_unsettled(element) {
        format!("{status}, unsettled")
    } else {
        status.to_owned()
    }
}

fn show(out: &mut impl Write, id: &str) -> Result<ExitCode, Fail> {
    let checked = check(read()?, OpenFacts::Listed);
    let set = &checked.set;
    match set.get(id) {
        Some(element) => show_element(out, set, element)?,
        // it is there, but too broken for the model: the problems below say why
        None if set.declared(id).is_some() => {}
        None => {
            report(&mut anstream::stderr(), set, &checked.problems)?;
            return Err(no_fact(set, id).into());
        }
    }
    report(&mut anstream::stderr(), set, &checked.problems)?;
    Ok(outcome(&checked.problems))
}

fn show_element(out: &mut impl Write, set: &FactSet, element: Element<'_>) -> Result<(), Fail> {
    let id = id_of(element);
    let label = match element {
        Element::Row(..) => String::new(),
        _ => title(element),
    };
    let head = format!("{}  {label}", paint(ID, id));
    writeln!(out, "{}", head.trim_end())?;
    let outer = match element {
        Element::Fact(group, _) => Some(Element::Group(group)),
        Element::Row(table, _) => Some(Element::Table(table)),
        Element::Group(_) | Element::Table(_) => None,
    };
    let from = outer.map_or_else(String::new, |o| format!(" (from `{}`)", id_of(o)));
    if let Some(outer) = outer {
        let text = format!("{}, {}", id_of(outer), title(outer));
        field(out, "in", &text)?;
    }
    for (name, text) in stated(element) {
        field(out, name, &text)?;
    }
    if element.status().is_some() || is_unsettled(element) {
        let inherited = element.own().status.is_none() && element.status().is_some();
        let from = if inherited { from.as_str() } else { "" };
        field(out, "status", &format!("{}{from}", status_words(element)))?;
    }
    for at in element.conditions() {
        let own = is_own(element.own(), at);
        let from = if own { "" } else { from.as_str() };
        field(out, "at", &format!("{}{from}", at.condition))?;
    }
    for note in &element.own().notes {
        field(out, "note", &printable(&note.text.value))?;
    }
    for source in &element.own().sources {
        field(out, "source", &source_text(source))?;
    }
    show_references(out, set, element)?;
    let lines = set.lines(span_of(element));
    let end = lines.end();
    field(
        out,
        "lines",
        &format!("{}-{end}", place(set, span_of(element))),
    )?;
    write_rows(out, &facts_of(element), "  ")
}

fn field(out: &mut impl Write, name: &str, text: &str) -> Result<(), Fail> {
    writeln!(out, "  {}  {text}", paint(DIM, format!("{name:11}")))?;
    Ok(())
}

fn is_own(own: &Details, condition: &Condition) -> bool {
    own.conditions.iter().any(|c| std::ptr::eq(c, condition))
}

/// `part AOZ1375DI, doc Rev 2.1, at absolute maximum ratings`
fn source_text(source: &SourceRef) -> String {
    let mut parts = match &source.origin {
        Origin::Part { part, doc } => {
            let doc = doc.iter().map(|doc| ("doc", doc));
            std::iter::once(("part", part)).chain(doc).collect()
        }
        Origin::Simulation(text) => vec![("sim", text)],
        Origin::Report(text) => vec![("report", text)],
        Origin::Calculation(text) => vec![("calc", text)],
    };
    parts.extend(source.at.iter().map(|at| ("at", at)));
    parts
        .iter()
        .map(|(name, text)| format!("{name} {}", printable(&text.value)))
        .collect::<Vec<_>>()
        .join(", ")
}

/// What the element refers to, with the value that stands there, and what refers to it.
fn show_references(out: &mut impl Write, set: &FactSet, element: Element<'_>) -> Result<(), Fail> {
    for reference in references(element) {
        let target = markup::resolve(set, &reference)
            .map_or_else(|_| "not found".to_owned(), |target| target_text(&target));
        field(
            out,
            "refers to",
            &format!("{} = {target}", reference_text(&reference)),
        )?;
    }
    if matches!(element, Element::Group(_) | Element::Table(_)) {
        // a reference names a fact or a row, never what is around it
        return Ok(());
    }
    let id = id_of(element);
    let mut none = true;
    for other in elements(set) {
        for reference in references(other).iter().filter(|r| r.id == id) {
            none = false;
            let text = format!(
                "{} by {}, {}",
                reference_text(reference),
                paint(ID, id_of(other)),
                place(set, reference.span)
            );
            field(out, "referred to", &text)?;
        }
    }
    if none {
        field(out, "referred to", "nowhere")?;
    }
    Ok(())
}

fn reference_text(reference: &Reference) -> String {
    printable(&format!("{{{}.{}}}", reference.id, reference.field))
}

fn target_text(target: &Target<'_>) -> String {
    match target {
        Target::Quantity(quantity) => quantity.value.to_string(),
        Target::Text(text) => printable(&text.value),
        Target::Integer(number) => number.to_string(),
        Target::Owed(_) => OWED.to_owned(),
    }
}

/// The references in an element's own notes and texts. A text whose marks are broken gives none: `check` reports it.
fn references(element: Element<'_>) -> Vec<Reference> {
    let mut texts: Vec<&Text> = element.own().notes.iter().map(|note| &note.text).collect();
    match element {
        Element::Fact(_, fact) => {
            if let Form::Text(Stated::Given(text)) = &fact.form {
                texts.push(text);
            }
        }
        Element::Row(_, row) => texts.extend(row.cells.iter().filter_map(|cell| match cell {
            Some(Stated::Given(Cell::Text(text))) => Some(text),
            _ => None,
        })),
        Element::Group(_) | Element::Table(_) => {}
    }
    texts
        .into_iter()
        .filter_map(|text| markup::pieces(text).ok())
        .flatten()
        .filter_map(|piece| match piece {
            Piece::Reference(reference) => Some(reference),
            _ => None,
        })
        .collect()
}

fn no_fact(set: &FactSet, id: &str) -> Refusal {
    let near = set
        .ids()
        .filter(|(known, _)| known.rsplit_once('.').is_some_and(|(_, name)| name == id))
        .map(|(known, _)| known.to_owned())
        .collect();
    Refusal::NoFact(id.to_owned(), near)
}

// ---------------------------------------------------------------------------------------------------------------
// export, set and fmt
// ---------------------------------------------------------------------------------------------------------------

fn export_all(out: &mut impl Write, file: Option<&Path>) -> Result<ExitCode, Fail> {
    // the name is meant from where the command was started; reading moves to the repository root
    let target = file
        .map(|file| std::path::absolute(file).map_err(|e| io_error(file, e)))
        .transpose()?;
    let checked = check(read()?, OpenFacts::Listed);
    if !checked.problems.is_empty() {
        let mut err = anstream::stderr();
        report(&mut err, &checked.set, &checked.problems)?;
        writeln!(err, "{}: nothing is exported", paint(ERROR, "error"))?;
        return Ok(ExitCode::FAILURE);
    }
    let document = export(&checked).map_err(|e| Refusal::Export(Box::new(e)))?;
    // the output stream drops a bare U+007F, which JSON allows in a string: escaped, it arrives on stdout too
    let json = format!("{}\n", document.to_json().trim_end()).replace('\u{7f}', "\\u007f");
    let (Some(file), Some(target)) = (file, target) else {
        out.write_all(json.as_bytes())?;
        return Ok(ExitCode::SUCCESS);
    };
    let unchanged = match std::fs::read(&target) {
        Ok(old) => old == json.as_bytes(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(e) => return Err(io_error(file, e)),
    };
    if unchanged {
        writeln!(out, "{} is up to date", file.display())?;
    } else {
        replace(&target, &json)?;
        writeln!(out, "wrote {}", file.display())?;
    }
    Ok(ExitCode::SUCCESS)
}

fn set(out: &mut impl Write, id: &str, field: &str, value: &str) -> Result<ExitCode, Fail> {
    let reading = read()?;
    let set = &reading.set;
    let mut err = anstream::stderr();
    if !set.is_whole() {
        report(&mut err, set, &reading.problems)?;
        writeln!(err, "{}: nothing is changed", paint(ERROR, "error"))?;
        return Ok(ExitCode::FAILURE);
    }
    let edit = match edit::set(set, id, field, value) {
        Ok(edit) => edit,
        Err(EditError::NoElement) => return Err(no_fact(set, id).into()),
        Err(EditError::NoField) => {
            let known = set.get(id).map(fields).unwrap_or_default();
            let known = known.into_iter().map(|(name, _)| name).collect();
            return Err(Refusal::NoField(id.to_owned(), field.to_owned(), known).into());
        }
        Err(EditError::Refused(problems)) => {
            // their places are in the text after the change, which is in no file: no line is shown
            for problem in &problems {
                writeln!(err, "{}", printable(&problem.to_string()))?;
            }
            writeln!(
                err,
                "{}: nothing is changed: `{id}` with this `{field}` does not pass the check",
                paint(ERROR, "error")
            )?;
            return Ok(ExitCode::FAILURE);
        }
        Err(EditError::NotKdl(problem)) => {
            report(&mut err, set, &[problem])?;
            return Ok(ExitCode::FAILURE);
        }
    };
    let file = &set.files[edit.file.0];
    let path = printable(&file.path.display().to_string());
    let (id, value) = (paint(ID, id), printable(value));
    // an empty value takes the field away
    let removes = value.trim().is_empty();
    if edit.text == file.text {
        let state = if removes {
            format!("{id} has no {field}")
        } else {
            format!("{id} {field} is that already")
        };
        writeln!(out, "{state}")?;
        return Ok(ExitCode::SUCCESS);
    }
    replace(&file.path, &edit.text)?;
    if removes {
        writeln!(out, "removed {field} of {id} in {path}")?;
    } else {
        writeln!(out, "set {id} {field} to {value} in {path}")?;
    }
    Ok(ExitCode::SUCCESS)
}

fn format_all(out: &mut impl Write, only_check: bool) -> Result<ExitCode, Fail> {
    let reading = read()?;
    let set = &reading.set;
    let mut failed = false;
    let mut changed = false;
    for (index, file) in set.files.iter().enumerate() {
        let text = match formatted(&reading, FileIndex(index)) {
            Ok(text) => text,
            Err(problems) => {
                failed = true;
                report(&mut anstream::stderr(), set, &problems)?;
                continue;
            }
        };
        if text == file.text {
            continue;
        }
        changed = true;
        let path = printable(&file.path.display().to_string());
        if only_check {
            writeln!(out, "{} {path}", paint(STALE, "not formatted:"))?;
        } else {
            replace(&file.path, &text)?;
            writeln!(out, "formatted {path}")?;
        }
    }
    if !changed && !failed {
        let files = counted(set.files.len(), "file");
        writeln!(out, "{}", paint(DIM, format!("{files} formatted already")))?;
    }
    Ok(if failed || (only_check && changed) {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}

/// A file's text in the canonical layout, or the problems that keep it from having one.
fn formatted(reading: &Reading, file: FileIndex) -> Result<String, Vec<Problem>> {
    if !reading.set.files[file.0].parsed {
        // not KDL, or not readable at all: the text in the set may then be empty and must never be written
        let own = reading.problems.iter().filter(|p| p.span.file == file);
        return Err(own.cloned().collect());
    }
    edit::format(&reading.set, file).map_err(|error| match error {
        EditError::Refused(problems) => problems,
        EditError::NotKdl(problem) => vec![problem],
        EditError::NoElement | EditError::NoField => {
            unreachable!("formatting a file names no element and no field")
        }
    })
}

/// Writes a file whole or not at all: to a temporary file beside it, which then takes its name. The permissions of
/// a file that is there stay, and so does a link to it.
fn replace(path: &Path, text: &str) -> Result<(), Fail> {
    let target = match std::fs::canonicalize(path) {
        Ok(real) => real,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => path.to_path_buf(),
        Err(e) => return Err(io_error(path, e)),
    };
    let Some(name) = target.file_name() else {
        return Err(io_error(path, std::io::Error::other("this names no file")));
    };
    let mut temporary = OsString::from(".");
    temporary.push(name);
    temporary.push(format!(".{}.tmp", std::process::id()));
    let temporary = target.with_file_name(temporary);
    write_new(&temporary, &target, text)
        .and_then(|()| std::fs::rename(&temporary, &target))
        .map_err(|e| {
            std::fs::remove_file(&temporary).ok();
            io_error(path, e)
        })
}

/// Writes a new file with the permissions of `like`, if that is there.
fn write_new(path: &Path, like: &Path, text: &str) -> std::io::Result<()> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    if let Ok(old) = std::fs::metadata(like) {
        file.set_permissions(old.permissions())?;
    }
    file.write_all(text.as_bytes())?;
    file.sync_all()
}

// ---------------------------------------------------------------------------------------------------------------
// stamp
// ---------------------------------------------------------------------------------------------------------------

/// Stamps the lines of the fact, group, table or row that `target` names.
pub(crate) fn stamp(out: &mut impl Write, target: &Path) -> Result<ExitCode, Fail> {
    let is_file = target.is_file();
    let needs_lines = || Refusal::NeedsLines(target.to_path_buf());
    let Some(id) = target.to_str() else {
        return Err(needs_lines().into());
    };
    let reading = match read() {
        // whatever is wrong with the settings of the fact files, this names another file
        Err(Fail::Facts(_)) if is_file => return Err(needs_lines().into()),
        reading => reading?,
    };
    let set = &reading.set;
    let Some(element) = set.get(id) else {
        if set.declared(id).is_none() && is_file {
            return Err(needs_lines().into());
        }
        // an element that is declared but not in the model has problems, and so may the file an id is missing from
        report(&mut anstream::stderr(), set, &reading.problems)?;
        if set.declared(id).is_none() {
            return Err(no_fact(set, id).into());
        }
        return Ok(ExitCode::FAILURE);
    };
    let span = span_of(element);
    let lines = set.lines(span);
    let lines = Lines {
        first: *lines.start(),
        last: *lines.end(),
    };
    stamp_lines(out, &set.file(span).path, lines)?;
    Ok(ExitCode::SUCCESS)
}

// ---------------------------------------------------------------------------------------------------------------
// completion
// ---------------------------------------------------------------------------------------------------------------

/// Values with a help text each, as the shell offers them.
type Offers = Vec<(String, String)>;

/// Every id with its label.
fn ids() -> Result<Offers, Fail> {
    let reading = read()?;
    Ok(elements(&reading.set)
        .map(|e| (id_of(e).to_owned(), title(e)))
        .collect())
}

/// The first argument of `stamp`: files, and the ids of facts.
pub(crate) fn stamp_targets(typed: &OsStr) -> Vec<CompletionCandidate> {
    // files first: listing the ids moves to the repository root
    let mut targets = PathCompleter::file().complete(typed);
    targets.extend(vc_complete::filtered(ids().unwrap_or_default(), typed));
    targets
}

/// The words after `set` on the line being completed.
fn set_words() -> Vec<String> {
    vc_complete::comp_words()
        .into_iter()
        .skip_while(|word| word != "set")
        .skip(1)
        .collect()
}

/// The fields of the element whose id is typed.
fn typed_fields() -> Result<Offers, Fail> {
    let reading = read()?;
    let words = set_words();
    let element = words.first().and_then(|id| reading.set.get(id));
    Ok(element.map(fields).unwrap_or_default())
}

/// What the typed field can be: the words of a status or a one-of column, else what stands there now, and `tbd`.
fn typed_values() -> Result<Offers, Fail> {
    let reading = read()?;
    let words = set_words();
    let [id, field, ..] = &words[..] else {
        return Ok(Offers::new());
    };
    Ok(reading
        .set
        .get(id)
        .map(|element| values(element, field))
        .unwrap_or_default())
}

/// The fields an element can have, each with what it is now, or else what it means.
fn fields(element: Element<'_>) -> Offers {
    let known: Vec<(&str, String)> = match element {
        Element::Group(_) | Element::Table(_) => described(&OUTER_FIELDS),
        Element::Fact(..) => described(&FACT_FIELDS),
        Element::Row(table, _) => table
            .columns
            .iter()
            .map(|c| (c.name.value.as_str(), printable(c.heading())))
            .chain(described(&[STATUS_FIELD]))
            .collect(),
    };
    known
        .into_iter()
        .map(|(name, meaning)| {
            let help = current(element, name).map_or(meaning, |now| format!("now {now}"));
            (name.to_owned(), help)
        })
        .collect()
}

fn described<'a>(fields: &[(&'a str, &'a str)]) -> Vec<(&'a str, String)> {
    fields
        .iter()
        .map(|(name, meaning)| (*name, (*meaning).to_owned()))
        .collect()
}

/// What a field holds now, if it is written on the element itself.
fn current(element: Element<'_>, field: &str) -> Option<String> {
    match (field, element) {
        ("status", _) => element
            .own()
            .status
            .map(|mark| mark.status.word().to_owned()),
        ("label", Element::Group(_) | Element::Table(_) | Element::Fact(..)) => {
            Some(title(element))
        }
        ("unit", Element::Fact(_, fact)) => fact.unit.as_ref().map(|u| printable(&u.text.value)),
        _ => stated(element)
            .into_iter()
            .find(|(name, _)| *name == field)
            .map(|(_, text)| text),
    }
}

fn values(element: Element<'_>, field: &str) -> Offers {
    if field == "status" {
        return Status::ALL
            .map(|status| (status.word().to_owned(), status_meaning(status).to_owned()))
            .to_vec();
    }
    if field == "unsettled" {
        return [
            ("true", "written but not decided"),
            ("false", "decided; removes the mark"),
        ]
        .map(|(word, meaning)| (word.to_owned(), meaning.to_owned()))
        .to_vec();
    }
    let owed = (OWED.to_owned(), "still owed".to_owned());
    if let Element::Row(table, _) = element
        && let Some(column) = table.columns.iter().find(|c| c.name.value == field)
        && let ColumnKind::OneOf(words) = &column.kind
    {
        let words = words.iter().map(|word| (word.clone(), String::new()));
        return words.chain([owed]).collect();
    }
    let now = current(element, field).filter(|now| !now.starts_with(OWED));
    let mut offers: Offers = now
        .into_iter()
        .map(|now| (now, "as it is now".to_owned()))
        .collect();
    if !matches!(field, "label" | "unit") {
        offers.push(owed);
    }
    offers
}

const fn status_meaning(status: Status) -> &'static str {
    match status {
        Status::Target => "what the design aims for",
        Status::Estimate => "a considered guess",
        Status::Calculated => "from a calculation",
        Status::Simulated => "from a simulation",
        Status::Measured => "from a measurement; needs a source",
        Status::PartLimit => "the limit of a part that is used",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marked(text: &str, start: usize, end: usize) -> Option<(String, String)> {
        let file = FileIndex(0);
        excerpt(text, Span { file, start, end })
    }

    fn pair(line: &str, mark: &str) -> (String, String) {
        (line.to_owned(), mark.to_owned())
    }

    #[test]
    fn the_mark_stands_under_the_place() {
        assert_eq!(
            marked("one\ntwo three\n", 8, 13),
            Some(pair("two three", "    ^^^^^"))
        );
        assert_eq!(marked("\tab\n", 2, 3), Some(pair("\tab", "\t ^")));
        assert_eq!(marked("é=x\n", 3, 4), Some(pair("é=x", "  ^")));
        assert_eq!(marked("\u{feff}ab\r\n", 4, 5), Some(pair("ab", " ^")));
    }

    #[test]
    fn a_mark_ends_with_its_line_and_is_never_empty() {
        assert_eq!(marked("ab {\n}\n", 3, 6), Some(pair("ab {", "   ^")));
        assert_eq!(marked("ab\n", 2, 2), Some(pair("ab", "  ^")));
        assert_eq!(marked("", 0, 0), None);
        assert_eq!(marked("a\n\nb", 2, 2), None);
    }

    #[test]
    fn control_characters_do_not_reach_the_terminal() {
        assert_eq!(printable("a\u{1b}[31m\nb"), "a\u{fffd}[31m b");
        assert_eq!(marked("a\u{1b}b", 0, 1), Some(pair("a\u{fffd}b", "^")));
    }
}
