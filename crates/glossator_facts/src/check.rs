//! What needs the facts beside each other: references, circles of them, and what is still open.

use std::collections::{BTreeMap, BTreeSet};

use crate::markup::{self, Piece, Reference, Target, Unresolved};
use crate::model::{Cell, Details, Fact, Form, Item, Row, Stated};
use crate::{FactSet, Problem, ProblemKind, Reading, Span, Text};

/// The most steps of circles that are listed. Many long circles through the same texts would fill the memory.
const CIRCLE_STEPS_MAX: usize = 100_000;

/// What happens to facts that are `tbd` or unsettled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenFacts {
    /// They are listed in [`Checked::open`].
    Listed,
    /// Each is a problem instead, for a final release: `--no-tbd`.
    Refused,
}

/// Why a fact is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum OpenKind {
    /// A value or text is `tbd`.
    Owed,
    /// The number is written but not decided: `unsettled=#true`.
    Unsettled,
}

/// Something that is not final yet. An element with two `tbd` is listed twice, once for each place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Open {
    /// The fact or row, `abs.j702`.
    pub id: String,
    /// What is open about it.
    pub kind: OpenKind,
    /// The word `tbd`, or the whole fact that is unsettled.
    pub span: Span,
}

/// Fact files after every check.
#[derive(Clone, Debug)]
pub struct Checked {
    /// The model.
    pub set: FactSet,
    /// Every problem of reading and checking, by file in the order given, then by place.
    pub problems: Vec<Problem>,
    /// What is still open, in the same order; empty with [`OpenFacts::Refused`], where it is in `problems`.
    pub open: Vec<Open>,
}

/// Checks what was read: marks, references and circles of them, and lists what is open.
///
/// What reading reported already is not reported again: a reference to an element that has problems is left alone,
/// and so is one to an unknown id when a part of the files could not be read.
#[must_use]
pub fn check(reading: Reading, open: OpenFacts) -> Checked {
    let Reading { set, mut problems } = reading;
    // over the limit of facts the rest of the ids is not declared, although every file is parsed
    let all_ids_known = set.is_whole() && problems.iter().all(|p| p.kind != ProblemKind::Limit);
    check_references(&set, all_ids_known, &mut problems);
    let mut still_open = open_places(&set);
    if open == OpenFacts::Refused {
        problems.extend(still_open.drain(..).map(|open| {
            let message = match open.kind {
                OpenKind::Owed => format!("`{}` is still tbd", open.id),
                OpenKind::Unsettled => format!("`{}` is still unsettled", open.id),
            };
            set.problem(ProblemKind::Open, open.span, message)
        }));
    }
    problems.sort_by_key(|p| (p.span.file, p.span.start));
    Checked {
        set,
        problems,
        open: still_open,
    }
}

/// A text that can have marks.
struct Marked<'a> {
    /// The id and field a reference names it by; a note has none.
    name: Option<(&'a str, &'a str)>,
    text: &'a Text,
}

/// A reference from one marked text to another.
struct Link {
    /// The other text, as an index into the marked texts.
    target: usize,
    span: Span,
}

fn check_references(set: &FactSet, all_ids_known: bool, problems: &mut Vec<Problem>) {
    let texts = marked_texts(set);
    let mut by_name = BTreeMap::new();
    for (index, text) in texts.iter().enumerate() {
        if let Some(name) = text.name {
            // of an id declared twice the first counts, as in `FactSet::get`
            by_name.entry(name).or_insert(index);
        }
    }
    let mut links = Vec::with_capacity(texts.len());
    let mut refers = Vec::with_capacity(texts.len());
    for marked in &texts {
        let mut linked = BTreeSet::new();
        let mut own = Vec::new();
        let mut any = None;
        for reference in references(set, marked.text, problems) {
            any = any.or(Some(reference.span));
            match markup::resolve(set, &reference) {
                Ok(Target::Text(_)) => {
                    let name = (reference.id.as_str(), reference.field.as_str());
                    if let Some(&target) = by_name.get(&name)
                        && linked.insert(target)
                    {
                        own.push(Link {
                            target,
                            span: reference.span,
                        });
                    }
                }
                Ok(Target::Quantity(_) | Target::Integer(_) | Target::Owed(_)) => {}
                Err(Unresolved::NoElement)
                    if !all_ids_known || set.declared(&reference.id).is_some() => {}
                Err(why) => {
                    let message = unresolved(set, &reference, why);
                    problems.push(set.problem(ProblemKind::Reference, reference.span, message));
                }
            }
        }
        links.push(own);
        refers.push(any);
    }
    let circles = circles(&links);
    for circle in &circles.listed {
        problems.extend(circle_problem(set, &texts, circle));
    }
    if let Some(span) = circles.more {
        let message =
            "more circles of references than can be listed; the rest shows once these are mended";
        problems.push(set.problem(ProblemKind::Limit, span, message));
    }
    if circles.listed.is_empty() {
        for span in too_deep(&links, &refers, &circles.finished) {
            let message = format!(
                "this reference leads through more than {} texts",
                markup::REFERENCE_DEPTH_MAX
            );
            problems.push(set.problem(ProblemKind::Limit, span, message));
        }
    }
}

/// The references with which a chain of texts gets longer than an export follows. `refers` holds the first reference
/// of each text, and `finished` the texts in an order that has each one after all it refers to.
fn too_deep(links: &[Vec<Link>], refers: &[Option<Span>], finished: &[usize]) -> Vec<Span> {
    let mut depths = vec![0_usize; links.len()];
    let mut found = Vec::new();
    for &text in finished {
        let Some(first) = refers[text] else { continue };
        let (below, span) = links[text]
            .iter()
            .map(|link| (depths[link.target], link.span))
            .max_by_key(|(depth, _)| *depth)
            .unwrap_or((0, first));
        depths[text] = below + 1;
        // the texts above it are too deep because of it: one problem is enough
        if below == markup::REFERENCE_DEPTH_MAX {
            found.push(span);
        }
    }
    found
}

/// The references in a text; marks that are wrong are reported, and do not hide the references beside them.
fn references(set: &FactSet, text: &Text, problems: &mut Vec<Problem>) -> Vec<Reference> {
    let split = markup::split(text);
    problems.extend(
        split
            .wrong
            .into_iter()
            .map(|(span, message)| set.problem(ProblemKind::Syntax, span, message)),
    );
    split
        .pieces
        .into_iter()
        .filter_map(|piece| match piece {
            Piece::Reference(reference) => Some(reference),
            Piece::Text(_) | Piece::Code(_) | Piece::Subscript { .. } => None,
        })
        .collect()
}

fn unresolved(set: &FactSet, reference: &Reference, why: Unresolved) -> String {
    let Reference { id, field, .. } = reference;
    match (why, set.get(id)) {
        (Unresolved::NoElement, _) | (_, None) => format!("there is no `{id}`"),
        (Unresolved::EmptyField, Some(_)) => {
            format!("`{field}` of `{id}` is empty; there is nothing to insert")
        }
        (Unresolved::NoField, Some(element)) => {
            let fields = markup::fields(element);
            if fields.is_empty() {
                format!(
                    "`{id}` is a group or table; name a fact or row in it and a field, as {{abs.vbus.max}}"
                )
            } else {
                format!("`{id}` has no `{field}`; it has {}", fields.join(", "))
            }
        }
    }
}

/// Every text with marks, in file order.
fn marked_texts(set: &FactSet) -> Vec<Marked<'_>> {
    let mut texts = Vec::new();
    for item in set.files.iter().flat_map(|f| &f.items) {
        match item {
            Item::Group(group) => {
                notes(&group.own, &mut texts);
                for fact in &group.facts {
                    if let Form::Text(Stated::Given(text)) = &fact.form {
                        let name = Some((fact.id.as_str(), "text"));
                        texts.push(Marked { name, text });
                    }
                    notes(&fact.own, &mut texts);
                }
            }
            Item::Table(table) => {
                notes(&table.own, &mut texts);
                for row in &table.rows {
                    for (column, cell) in table.columns.iter().zip(&row.cells) {
                        if let Some(Stated::Given(Cell::Text(text))) = cell {
                            let name = Some((row.id.as_str(), column.name.value.as_str()));
                            texts.push(Marked { name, text });
                        }
                    }
                    notes(&row.own, &mut texts);
                }
            }
        }
    }
    texts
}

fn notes<'a>(own: &'a Details, texts: &mut Vec<Marked<'a>>) {
    texts.extend(own.notes.iter().map(|note| Marked {
        name: None,
        text: &note.text,
    }));
}

/// How far the search for circles is with a text.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Visit {
    New,
    /// On the path that is followed now.
    OnPath,
    Done,
}

/// The circles among the texts.
struct Circles {
    listed: Vec<Vec<(usize, Span)>>,
    /// The reference that closes the first circle over [`CIRCLE_STEPS_MAX`].
    more: Option<Span>,
    /// The texts in the order the search left them; without a circle, each after all it refers to.
    finished: Vec<usize>,
}

/// The circles among the texts: each is the texts on it with the reference that leads to the next one, the first
/// text of the files first.
///
/// Every circle shares a text with a reported one, and none is reported twice; of circles that share a reference
/// one may stand for the others. The path is a list and not a recursion, so a long chain of references costs no stack.
fn circles(links: &[Vec<Link>]) -> Circles {
    let mut visits = vec![Visit::New; links.len()];
    let mut found = Circles {
        listed: Vec::new(),
        more: None,
        finished: Vec::with_capacity(links.len()),
    };
    let mut steps = 0;
    for start in 0..links.len() {
        if visits[start] != Visit::New {
            continue;
        }
        visits[start] = Visit::OnPath;
        // each text with how many of its links were followed
        let mut path = vec![(start, 0_usize)];
        while let Some((text, followed)) = path.last_mut() {
            let Some(link) = links[*text].get(*followed) else {
                visits[*text] = Visit::Done;
                found.finished.push(*text);
                path.pop();
                continue;
            };
            *followed += 1;
            match visits[link.target] {
                Visit::New => {
                    visits[link.target] = Visit::OnPath;
                    path.push((link.target, 0));
                }
                Visit::OnPath if steps < CIRCLE_STEPS_MAX => {
                    let circle = circle(&path, links, link.target);
                    steps += circle.len();
                    found.listed.push(circle);
                }
                Visit::OnPath => found.more = found.more.or(Some(link.span)),
                Visit::Done => {}
            }
        }
    }
    found
}

/// The end of `path` from `first` on, whose last reference leads back to `first`.
fn circle(path: &[(usize, usize)], links: &[Vec<Link>], first: usize) -> Vec<(usize, Span)> {
    let mut steps: Vec<_> = path
        .iter()
        .skip_while(|(text, _)| *text != first)
        .map(|&(text, followed)| (text, links[text][followed - 1].span))
        .collect();
    if let Some(earliest) = (0..steps.len()).min_by_key(|&at| steps[at].0) {
        steps.rotate_left(earliest);
    }
    steps
}

/// The problem of a circle, at the reference in its first text.
fn circle_problem(
    set: &FactSet,
    texts: &[Marked<'_>],
    circle: &[(usize, Span)],
) -> Option<Problem> {
    let (_, span) = circle.first()?;
    // only texts with a name are referred to, so each one on a circle has one
    let path: Vec<_> = circle
        .iter()
        .chain(circle.first())
        .filter_map(|(text, _)| texts[*text].name)
        .map(|(id, field)| format!("{id}.{field}"))
        .collect();
    let message = format!("a circle of references: {}", path.join(" -> "));
    Some(set.problem(ProblemKind::Circle, *span, message))
}

/// Everything that is `tbd` or unsettled, by place.
fn open_places(set: &FactSet) -> Vec<Open> {
    let mut open = Vec::new();
    for item in set.files.iter().flat_map(|f| &f.items) {
        match item {
            Item::Group(group) => {
                for fact in &group.facts {
                    open_fact(fact, &mut open);
                }
            }
            Item::Table(table) => {
                for row in &table.rows {
                    open_row(row, &mut open);
                }
            }
        }
    }
    // properties stand in any order
    open.sort_by_key(|o| (o.span.file, o.span.start));
    open
}

fn open_fact(fact: &Fact, open: &mut Vec<Open>) {
    let owed = match &fact.form {
        Form::Limits { min, typ, max } => [min, typ, max].map(|l| l.as_ref().and_then(owed_at)),
        Form::Value(number) => [owed_at(number), None, None],
        Form::Text(text) => [owed_at(text), None, None],
    };
    let owed = owed.into_iter().flatten().map(|s| (OpenKind::Owed, s));
    let unsettled = fact.unsettled.then_some((OpenKind::Unsettled, fact.span));
    open.extend(unsettled.into_iter().chain(owed).map(|(kind, span)| Open {
        id: fact.id.clone(),
        kind,
        span,
    }));
}

fn open_row(row: &Row, open: &mut Vec<Open>) {
    let owed = row.cells.iter().flatten().filter_map(owed_at);
    open.extend(owed.map(|span| Open {
        id: row.id.clone(),
        kind: OpenKind::Owed,
        span,
    }));
}

/// The place of the word `tbd`.
const fn owed_at<T>(stated: &Stated<T>) -> Option<Span> {
    match stated {
        Stated::Owed(span) => Some(*span),
        Stated::Given(_) => None,
    }
}
