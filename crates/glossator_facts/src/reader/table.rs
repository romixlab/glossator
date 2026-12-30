//! Tables: columns first, then the rows against them.

use kdl::KdlNode;

use super::FileReader;
use super::details::Outer;
use super::node::{Node, OWED, Prop};
use crate::ProblemKind::{Form, Missing, Repeated, Unknown};
use crate::Text;
use crate::model::{Cell, Column, ColumnKind, Item, Row, Stated, Table};
use crate::value;

const COLUMN_TYPES: &str = "text, integer, value";

/// The columns a table's rows are read against.
#[derive(Default)]
struct Columns {
    good: Vec<Column>,
    /// Names of columns that have problems of their own: rows may use them without a second report.
    broken: Vec<String>,
}

impl FileReader<'_> {
    pub(super) fn table(&mut self, node: &KdlNode) {
        let read = self.node(node, Some(&["label", "status"]));
        let id = self.id(&read);
        let label = self.required_text(&read, "label");
        let own = self.details(&read, node, &["column", "row"]);
        let item = self.next_item();
        if let Some(id) = &id {
            let target = label.is_some().then_some((item, None));
            self.declare(id.value.clone(), id.span, target);
        }
        let children = node.children().map_or(&[][..], |c| c.nodes());
        let mut columns = Columns::default();
        for child in children.iter().filter(|c| c.name().value() == "column") {
            self.column(child, &mut columns);
        }
        if columns.good.is_empty() && columns.broken.is_empty() {
            self.report(Missing, read.name_span, "a table needs a `column`");
        }
        let outer = Outer {
            id: id.as_ref(),
            read: &own,
        };
        let mut rows = Vec::new();
        for child in children.iter().filter(|c| c.name().value() == "row") {
            if !self.count_fact(child) {
                break;
            }
            let (name, row) = self.row(child, &outer, &columns);
            if let Some(name) = name
                && let Some(id) = outer.id_of(&name)
            {
                let target = (row.is_some() && label.is_some()).then_some((item, Some(rows.len())));
                self.declare(id, name.span, target);
            }
            rows.extend(row);
        }
        self.column_units(&columns, &rows);
        if let (Some(id), Some(label)) = (id, label) {
            self.push(Item::Table(Table {
                span: read.span,
                id,
                label,
                own: own.details,
                columns: columns.good,
                rows,
            }));
        }
    }

    /// A value column with a cell that is owed says in which unit it will be, and its other cells fit that unit.
    fn column_units(&mut self, columns: &Columns, rows: &[Row]) {
        for (index, column) in columns.good.iter().enumerate() {
            if column.kind != ColumnKind::Value {
                continue;
            }
            if let Some(unit) = &column.unit {
                for row in rows {
                    if let Some(Some(Stated::Given(Cell::Value(quantity)))) = row.cells.get(index)
                        && let Err(fault) = value::fits(quantity, unit)
                    {
                        self.fault(fault);
                    }
                }
                continue;
            }
            let owed = rows.iter().find_map(|r| match r.cells.get(index) {
                Some(Some(Stated::Owed(span))) => Some(*span),
                _ => None,
            });
            if let Some(owed) = owed {
                let message = format!(
                    "this is tbd, so the column `{}` needs `unit`",
                    column.name.value
                );
                self.report(Missing, owed, message);
            }
        }
    }

    fn column(&mut self, node: &KdlNode, columns: &mut Columns) {
        let read = self.node(node, Some(&["label", "type", "one-of", "optional", "unit"]));
        self.no_children(node);
        let kind = self.column_kind(&read);
        let optional = self.flag(&read, "optional");
        let label = self.text_prop(&read, "label");
        let unit = self.unit_prop(&read);
        if let Some(prop) = read.prop("unit")
            && kind.as_ref().is_some_and(|k| *k != ColumnKind::Value)
        {
            self.report(Form, prop.span, "only a column of type=value has a `unit`");
        }
        let Some(name) = self.id(&read) else {
            return;
        };
        if name.value == "status" {
            let message =
                "a column cannot be called `status`: on a row that is the status of its numbers";
            self.report(Form, name.span, message);
            columns.broken.push(name.value);
            return;
        }
        let taken = columns.good.iter().any(|c| c.name.value == name.value)
            || columns.broken.contains(&name.value);
        if taken {
            let message = format!("the table already has a column `{}`", name.value);
            self.report(Repeated, name.span, message);
            return;
        }
        match kind {
            Some(kind) => columns.good.push(Column {
                span: read.span,
                name,
                label,
                kind,
                optional,
                unit,
            }),
            None => columns.broken.push(name.value),
        }
    }

    fn column_kind(&mut self, node: &Node<'_>) -> Option<ColumnKind> {
        match (node.prop("type"), node.prop("one-of")) {
            (None, None) => Some(ColumnKind::Text),
            (Some(_), Some(one_of)) => {
                let message = "`one-of` is a column's type already; leave `type` out";
                self.report(Form, one_of.span, message);
                None
            }
            (Some(_), None) => {
                let word = self.text_prop(node, "type")?;
                match word.value.as_str() {
                    "text" => Some(ColumnKind::Text),
                    "integer" => Some(ColumnKind::Integer),
                    "value" => Some(ColumnKind::Value),
                    other => {
                        let message = format!(
                            "`{other}` is no column type; there are {COLUMN_TYPES}, and one-of=\"a b\" for fixed words"
                        );
                        self.report(Unknown, word.span, message);
                        None
                    }
                }
            }
            (None, Some(_)) => {
                let list = self.text_prop(node, "one-of")?;
                let mut words: Vec<String> = Vec::new();
                for word in list.value.split_whitespace() {
                    if word == OWED {
                        let message = "`tbd` is not a word of a list: every cell can be owed";
                        self.report(Form, list.span, message);
                    } else if words.iter().any(|w| w == word) {
                        let message = format!("`{word}` is in the list twice");
                        self.report(Repeated, list.span, message);
                    } else {
                        words.push(word.to_owned());
                    }
                }
                Some(ColumnKind::OneOf(words))
            }
        }
    }

    /// The row's name, and the row when each of its cells is right.
    fn row(
        &mut self,
        node: &KdlNode,
        outer: &Outer<'_>,
        columns: &Columns,
    ) -> (Option<Text>, Option<Row>) {
        let read = self.node(node, None);
        let name = self.id(&read);
        for prop in &read.props {
            let known = prop.key == "status"
                || columns.good.iter().any(|c| c.name.value == prop.key)
                || columns.broken.iter().any(|b| b == prop.key);
            if !known {
                let message = format!("the table has no column `{}`", prop.key);
                self.report(Unknown, prop.span, message);
            }
        }
        let mut whole = columns.broken.is_empty();
        let mut cells = Vec::with_capacity(columns.good.len());
        for column in &columns.good {
            let cell = if let Some(prop) = read.prop(&column.name.value) {
                let cell = self.cell(prop, &column.kind);
                whole &= cell.is_some();
                cell
            } else {
                if !column.optional {
                    whole = false;
                    let message = format!("the row needs `{}`", column.name.value);
                    self.report(Missing, read.name_span, message);
                }
                None
            };
            cells.push(cell);
        }
        let own = self.details(&read, node, &[]);
        let has_number = columns
            .good
            .iter()
            .any(|c| c.kind == ColumnKind::Value && read.prop(&c.name.value).is_some());
        self.proven(&read, &own, outer, has_number);
        let id = name.as_ref().and_then(|name| outer.id_of(name));
        let row = match (id, &name, whole) {
            (Some(id), Some(name), true) => Some(Row {
                span: read.span,
                id,
                name: name.clone(),
                own: own.details,
                cells,
            }),
            _ => None,
        };
        if let Some(row) = &row {
            self.conditions_apart(&row.own, row.values().map(|q| &*q.value));
        }
        (name, row)
    }

    fn cell(&mut self, prop: Prop<'_>, kind: &ColumnKind) -> Option<Stated<Cell>> {
        if *kind == ColumnKind::Integer && !prop.is(OWED) {
            let (number, span) = self.integer(prop)?;
            return Some(Stated::Given(Cell::Integer(number, span)));
        }
        if *kind == ColumnKind::Value {
            return Some(match self.quantity(prop)? {
                Stated::Given(quantity) => Stated::Given(Cell::Value(quantity)),
                Stated::Owed(span) => Stated::Owed(span),
            });
        }
        let text = match self.stated(prop)? {
            Stated::Given(text) => text,
            Stated::Owed(span) => return Some(Stated::Owed(span)),
        };
        Some(Stated::Given(match kind {
            ColumnKind::OneOf(words) if !words.contains(&text.value) => {
                let message = format!(
                    "`{}` is one of {}, not `{}`",
                    prop.key,
                    words.join(", "),
                    text.value
                );
                self.report(Unknown, text.span, message);
                return None;
            }
            ColumnKind::OneOf(_) => Cell::Word(text),
            ColumnKind::Text | ColumnKind::Integer | ColumnKind::Value => Cell::Text(text),
        }))
    }
}
