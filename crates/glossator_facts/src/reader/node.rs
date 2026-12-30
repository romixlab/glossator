//! One KDL node, read strictly: its id, its properties with their places, its children.

use kdl::{KdlEntry, KdlNode, KdlValue};

use super::FileReader;
use crate::ProblemKind::{Id, Missing, Repeated, Type, Unknown};
use crate::model::Stated;
use crate::value::{self, Quantity, Unit};
use crate::{Span, Text};

/// The word for something that is owed.
pub(super) const OWED: &str = "tbd";

/// A property of a node.
#[derive(Clone, Copy)]
pub(super) struct Prop<'n> {
    pub(super) key: &'n str,
    /// Key and value.
    pub(super) span: Span,
    entry: &'n KdlEntry,
}

/// A node whose properties were compared with the ones it may have.
pub(super) struct Node<'n> {
    pub(super) span: Span,
    /// The node's name, where a problem about the whole node points.
    pub(super) name_span: Span,
    kind: &'n str,
    args: Vec<&'n KdlEntry>,
    pub(super) props: Vec<Prop<'n>>,
}

impl FileReader<'_> {
    /// Reads the parts of `node`. A property twice, or not in `known`, is a problem and is left out; with `known`
    /// `None` the caller looks at the names itself.
    pub(super) fn node<'n>(&mut self, node: &'n KdlNode, known: Option<&[&str]>) -> Node<'n> {
        let kind = node.name().value();
        let name_span = self.span(node.name().span().offset(), node.name().span().len());
        if node.ty().is_some() {
            self.report(Unknown, name_span, "fact files have no type annotations");
        }
        let mut read = Node {
            span: self.node_span(node),
            name_span,
            kind,
            args: Vec::new(),
            props: Vec::new(),
        };
        for entry in node.entries() {
            let span = self.span(entry.span().offset(), entry.span().len());
            if entry.ty().is_some() {
                self.report(Unknown, span, "fact files have no type annotations");
            }
            let Some(key) = entry.name().map(kdl::KdlIdentifier::value) else {
                read.args.push(entry);
                continue;
            };
            if known.is_some_and(|k| !k.contains(&key)) {
                let known = known.unwrap_or_default().join(", ");
                let message = if known.is_empty() {
                    format!("`{kind}` has no properties, not `{key}`")
                } else {
                    format!("`{kind}` has no property `{key}`; it has {known}")
                };
                self.report(Unknown, span, message);
            } else if read.prop(key).is_some() {
                self.report(Repeated, span, format!("`{key}` is given twice"));
            } else {
                read.props.push(Prop { key, span, entry });
            }
        }
        read
    }

    /// The node without the white space and comments the parser counts to its end.
    fn node_span(&self, node: &KdlNode) -> Span {
        let start = node.span().offset();
        let whole = &self.text()[start..start + node.span().len()];
        let len = if node.children().is_some() {
            without_trailing_comments(whole).len()
        } else {
            let last = node
                .entries()
                .last()
                .map_or(node.name().span(), KdlEntry::span);
            last.offset() + last.len() - start
        };
        self.span(start, len)
    }

    /// The one argument of a node that takes text: `note "..."`.
    pub(super) fn only_text(&mut self, node: &Node<'_>) -> Option<Text> {
        let Some((first, more)) = node.args.split_first() else {
            let message = format!("`{}` needs its text", node.kind);
            self.report(Missing, node.name_span, message);
            return None;
        };
        self.no_more(node, more);
        self.string(first, node.kind)
    }

    /// The id of a node: its one argument.
    pub(super) fn id(&mut self, node: &Node<'_>) -> Option<Text> {
        let Some((first, more)) = node.args.split_first() else {
            let message = format!("`{}` needs an id", node.kind);
            self.report(Missing, node.name_span, message);
            return None;
        };
        self.no_more(node, more);
        let id = self.string(first, "an id")?;
        if is_id(&id.value) {
            return Some(id);
        }
        let message = format!(
            "`{}` is not an id: use lower case letters, digits and `-`, a letter or digit first",
            id.value
        );
        self.report(Id, id.span, message);
        None
    }

    /// Reports every argument of a node that takes none.
    pub(super) fn no_arguments(&mut self, node: &Node<'_>) {
        self.no_more(node, &node.args);
    }

    fn no_more(&mut self, node: &Node<'_>, args: &[&KdlEntry]) {
        for entry in args {
            let span = self.span(entry.span().offset(), entry.span().len());
            let message = format!(
                "`{}` takes no further value here; is a name and `=` missing?",
                node.kind
            );
            self.report(Unknown, span, message);
        }
    }

    /// Reports every child of a node that has none.
    pub(super) fn no_children(&mut self, node: &KdlNode) {
        for child in node.children().map_or(&[][..], |c| c.nodes()) {
            self.unknown_node(child, node.name().value(), &[]);
        }
    }

    /// Reports a node that does not belong where it stands.
    pub(super) fn unknown_node(&mut self, node: &KdlNode, parent: &str, known: &[&str]) {
        let name = node.name();
        let span = self.span(name.span().offset(), name.span().len());
        let message = if known.is_empty() {
            format!("`{parent}` has no nodes inside, not `{}`", name.value())
        } else {
            format!(
                "{parent} has no node `{}`; it has {}",
                name.value(),
                known.join(", ")
            )
        };
        self.report(Unknown, span, message);
    }

    /// Text of a property, if the node has it.
    pub(super) fn text_prop(&mut self, node: &Node<'_>, key: &str) -> Option<Text> {
        let prop = node.prop(key)?;
        self.string(prop.entry, key)
    }

    /// Text of a property that must be there.
    pub(super) fn required_text(&mut self, node: &Node<'_>, key: &str) -> Option<Text> {
        if node.prop(key).is_none() {
            let message = format!("`{}` needs `{key}`", node.kind);
            self.report(Missing, node.name_span, message);
        }
        self.text_prop(node, key)
    }

    /// `key=#true` or `key=#false`; false when it is not there.
    pub(super) fn flag(&mut self, node: &Node<'_>, key: &str) -> bool {
        let Some(prop) = node.prop(key) else {
            return false;
        };
        let KdlValue::Bool(flag) = prop.entry.value() else {
            let span = self.value_span(prop.entry);
            self.report(Type, span, format!("`{key}` is #true or #false"));
            return false;
        };
        *flag
    }

    /// The whole number of a property.
    pub(super) fn integer(&mut self, prop: Prop<'_>) -> Option<(i64, Span)> {
        let span = self.value_span(prop.entry);
        let number = prop
            .entry
            .value()
            .as_integer()
            .and_then(|n| i64::try_from(n).ok());
        if number.is_none() {
            let message = format!(
                "`{}` is a whole number of at most 64 bits, without quotes",
                prop.key
            );
            self.report(Type, span, message);
        }
        number.map(|n| (n, span))
    }

    /// The text of a property, or `tbd`.
    pub(super) fn stated(&mut self, prop: Prop<'_>) -> Option<Stated<Text>> {
        let text = self.string(prop.entry, prop.key)?;
        Some(if text.value == OWED {
            Stated::Owed(text.span)
        } else {
            Stated::Given(text)
        })
    }

    /// The quantity of a property, or `tbd`.
    pub(super) fn quantity(&mut self, prop: Prop<'_>) -> Option<Stated<Quantity>> {
        if matches!(
            prop.entry.value(),
            KdlValue::Integer(_) | KdlValue::Float(_)
        ) {
            let span = self.value_span(prop.entry);
            let message = format!(
                "`{}` is text with its unit, in quotes, as {}=\"22 V\"",
                prop.key, prop.key
            );
            self.report(Type, span, message);
            return None;
        }
        match self.stated(prop)? {
            Stated::Given(text) => match value::quantity(text) {
                Ok(quantity) => Some(Stated::Given(quantity)),
                Err(fault) => {
                    self.fault(fault);
                    None
                }
            },
            Stated::Owed(span) => Some(Stated::Owed(span)),
        }
    }

    /// The `unit` property.
    pub(super) fn unit_prop(&mut self, node: &Node<'_>) -> Option<Unit> {
        let text = self.text_prop(node, "unit")?;
        value::unit(text).map_err(|fault| self.fault(fault)).ok()
    }

    /// Reports what is wrong with a quantity, a unit or a condition.
    pub(super) fn fault(&mut self, fault: value::Fault) {
        self.report(fault.kind, fault.span, fault.message);
    }

    /// A string that says something; `what` names it in the message.
    fn string(&mut self, entry: &KdlEntry, what: &str) -> Option<Text> {
        let span = self.value_span(entry);
        let KdlValue::String(value) = entry.value() else {
            self.report(Type, span, format!("`{what}` is text; write it in quotes"));
            return None;
        };
        if value.trim().is_empty() {
            self.report(Type, span, format!("`{what}` is empty"));
            return None;
        }
        Some(Text::new(value, &self.text()[span.range()], span))
    }

    /// An entry's value as written, without its key.
    fn value_span(&self, entry: &KdlEntry) -> Span {
        let whole = entry.span();
        let len = entry.format().map_or(whole.len(), |f| f.value_repr.len());
        self.span(whole.offset() + whole.len() - len, len)
    }
}

impl Prop<'_> {
    /// Whether the value is this word.
    pub(super) fn is(&self, word: &str) -> bool {
        self.entry.value().as_string() == Some(word)
    }
}

impl<'n> Node<'n> {
    pub(super) fn prop(&self, key: &str) -> Option<Prop<'n>> {
        self.props.iter().find(|p| p.key == key).copied()
    }
}

fn is_id(text: &str) -> bool {
    text.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && text
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// `node` up to its last token: the parser counts block comments after a node to the node.
fn without_trailing_comments(node: &str) -> &str {
    let mut node = node.trim_end();
    while let Some(mut inner) = node.strip_suffix("*/") {
        let mut depth = 1_usize;
        while depth > 0 {
            let Some(at) = inner.rfind(['/', '*']) else {
                return node;
            };
            let head = &inner[..at];
            if inner[at..].starts_with('*') && head.ends_with('/') {
                depth -= 1;
                inner = &head[..head.len() - 1];
            } else if inner[at..].starts_with('/') && head.ends_with('*') {
                depth += 1;
                inner = &head[..head.len() - 1];
            } else {
                inner = head;
            }
        }
        node = inner.trim_end();
    }
    node
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_node_ends_before_the_comments_after_it() {
        for (node, own) in [
            ("a {} ", "a {}"),
            ("a {} /* } */ ", "a {}"),
            ("a {} /* x /* y */ */ /* z */", "a {}"),
            ("a { /* x */ }", "a { /* x */ }"),
        ] {
            assert_eq!(without_trailing_comments(node), own);
        }
    }

    #[test]
    fn ids_are_lower_case_digits_and_dashes() {
        for id in ["vbus", "esd-sbu", "3v3", "j701"] {
            assert!(is_id(id), "{id}");
        }
        for id in ["", "VBUS", "-a", "a.b", "a_b", "é"] {
            assert!(!is_id(id), "{id}");
        }
    }
}
