//! What a group, a table, a fact and a row all have: status, conditions, sources, notes.

use kdl::KdlNode;

use super::FileReader;
use super::node::Node;
use crate::ProblemKind::{Form, Missing, Unknown};
use crate::model::{Condition, Details, Note, Origin, SourceRef, Status, StatusMark};
use crate::{Span, Text};

const SOURCE_PROPS: [&str; 6] = ["part", "doc", "sim", "report", "calc", "at"];
/// The properties of a source that say what it is; it has one of them.
const ORIGINS: [&str; 4] = ["part", "sim", "report", "calc"];

/// The [`Details`] of an element, and what is written of them even if wrongly: a wrong status is one problem, not
/// also a missing one.
#[derive(Default)]
pub(super) struct ReadDetails {
    pub(super) details: Details,
    status_written: bool,
    source_written: bool,
}

/// The group or table around a fact or row.
pub(super) struct Outer<'a> {
    pub(super) id: Option<&'a Text>,
    pub(super) read: &'a ReadDetails,
}

impl Outer<'_> {
    /// The id of an element in here.
    pub(super) fn id_of(&self, name: &Text) -> Option<String> {
        self.id
            .map(|outer| format!("{}.{}", outer.value, name.value))
    }
}

impl FileReader<'_> {
    /// Reads the status and the children all elements have. A child that is neither one of them nor in `others`,
    /// the ones the caller reads, is a problem.
    pub(super) fn details(
        &mut self,
        read: &Node<'_>,
        node: &KdlNode,
        others: &[&str],
    ) -> ReadDetails {
        let mut found = ReadDetails {
            status_written: read.prop("status").is_some(),
            ..ReadDetails::default()
        };
        found.details.status = self.status(read);
        for child in node.children().map_or(&[][..], |c| c.nodes()) {
            match child.name().value() {
                "note" => {
                    let written = self
                        .text_child(child)
                        .map(|(span, text)| Note { span, text });
                    found.details.notes.extend(written);
                }
                "at" => {
                    let condition = self
                        .text_child(child)
                        .map(|(span, text)| Condition { span, text });
                    found.details.conditions.extend(condition);
                }
                "source" => {
                    found.source_written = true;
                    found.details.sources.extend(self.source(child));
                }
                other if others.contains(&other) => {}
                _ => {
                    let known = [others, &["note", "source", "at"]].concat();
                    self.unknown_node(child, &format!("a {}", node.name().value()), &known);
                }
            }
        }
        found
    }

    /// Checks that a number has a status, its own or an inherited one, and that a measured one has a source of its
    /// own.
    pub(super) fn proven(
        &mut self,
        node: &Node<'_>,
        own: &ReadDetails,
        outer: &Outer<'_>,
        has_number: bool,
    ) {
        if has_number && !own.status_written && !outer.read.status_written {
            let message = format!("a number needs `status`: {}", status_words());
            self.report(Missing, node.name_span, message);
        }
        let inherited = outer
            .read
            .details
            .status
            .filter(|_| has_number && !own.status_written);
        let measured = |mark: &StatusMark| mark.status == Status::Measured;
        if own.source_written {
            return;
        }
        if let Some(mark) = own.details.status.filter(measured) {
            self.report(Missing, mark.span, "what is measured needs a `source`");
        } else if inherited.is_some_and(|mark| measured(&mark)) {
            let message =
                "this is measured, by the status around it, and needs a `source` of its own";
            self.report(Missing, node.name_span, message);
        }
    }

    fn status(&mut self, node: &Node<'_>) -> Option<StatusMark> {
        let word = self.text_prop(node, "status")?;
        let status = Status::ALL.into_iter().find(|s| s.word() == word.value);
        if status.is_none() {
            let message = format!(
                "`{}` is no status; there are {}",
                word.value,
                status_words()
            );
            self.report(Unknown, word.span, message);
        }
        status.map(|status| StatusMark {
            status,
            span: word.span,
        })
    }

    /// A child that is only text: `note` and `at`.
    fn text_child(&mut self, node: &KdlNode) -> Option<(Span, Text)> {
        let read = self.node(node, Some(&[]));
        self.no_children(node);
        self.only_text(&read).map(|text| (read.span, text))
    }

    fn source(&mut self, node: &KdlNode) -> Option<SourceRef> {
        let read = self.node(node, Some(&SOURCE_PROPS));
        self.no_arguments(&read);
        self.no_children(node);
        let at = self.text_prop(&read, "at");
        let doc = self.text_prop(&read, "doc");
        let mut origins = read.props.iter().filter(|p| ORIGINS.contains(&p.key));
        let Some(origin) = origins.next() else {
            let message = "a source needs `part`, `sim`, `report` or `calc`";
            self.report(Missing, read.name_span, message);
            return None;
        };
        if let Some(other) = origins.next() {
            let message = format!(
                "a source is one thing: `{}` does not go with `{}`; write two sources",
                other.key, origin.key
            );
            self.report(Form, other.span, message);
            return None;
        }
        if origin.key != "part"
            && let Some(doc) = read.prop("doc")
        {
            let message = format!(
                "`doc` is a part's document; it does not go with `{}`",
                origin.key
            );
            self.report(Form, doc.span, message);
        }
        let text = self.text_prop(&read, origin.key)?;
        Some(SourceRef {
            span: read.span,
            at,
            origin: match origin.key {
                "part" => Origin::Part { part: text, doc },
                "sim" => Origin::Simulation(text),
                "report" => Origin::Report(text),
                _ => Origin::Calculation(text),
            },
        })
    }
}

fn status_words() -> String {
    Status::ALL.map(Status::word).join(", ")
}
