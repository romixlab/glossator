//! Groups and their facts.

use kdl::KdlNode;

use super::FileReader;
use super::details::Outer;
use super::node::{Node, OWED};
use crate::ProblemKind::{self, Missing};
use crate::Text;
use crate::model::{Fact, Form, Group, Item, Stated};
use crate::value::{self, Quantity, Unit, Value};

const FACT_PROPS: [&str; 9] = [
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
const LIMITS: [&str; 3] = ["min", "typ", "max"];

impl FileReader<'_> {
    pub(super) fn group(&mut self, node: &KdlNode) {
        let read = self.node(node, Some(&["label", "status"]));
        let id = self.id(&read);
        let label = self.required_text(&read, "label");
        let own = self.details(&read, node, &["fact"]);
        let item = self.next_item();
        if let Some(id) = &id {
            let target = label.is_some().then_some((item, None));
            self.declare(id.value.clone(), id.span, target);
        }
        let outer = Outer {
            id: id.as_ref(),
            read: &own,
        };
        let mut facts = Vec::new();
        for child in node.children().map_or(&[][..], |c| c.nodes()) {
            if child.name().value() != "fact" {
                continue;
            }
            if !self.count_fact(child) {
                break;
            }
            let (name, fact) = self.fact(child, &outer);
            if let Some(name) = name
                && let Some(id) = outer.id_of(&name)
            {
                // a fact is only reachable when its group is in the model too
                let target =
                    (fact.is_some() && label.is_some()).then_some((item, Some(facts.len())));
                self.declare(id, name.span, target);
            }
            facts.extend(fact);
        }
        if let (Some(id), Some(label)) = (id, label) {
            self.push(Item::Group(Group {
                span: read.span,
                id,
                label,
                own: own.details,
                facts,
            }));
        }
    }

    /// The fact's name, and the fact when nothing it needs is missing.
    fn fact(&mut self, node: &KdlNode, outer: &Outer<'_>) -> (Option<Text>, Option<Fact>) {
        let read = self.node(node, Some(&FACT_PROPS));
        let name = self.id(&read);
        let label = self.required_text(&read, "label");
        let form = self.form(&read);
        let unit = self.unit(&read);
        let unsettled = self.flag(&read, "unsettled");
        let own = self.details(&read, node, &[]);
        let has_number = LIMITS
            .iter()
            .chain(&["value"])
            .any(|k| read.prop(k).is_some());
        self.proven(&read, &own, outer, has_number);

        let value = form.as_ref().and_then(|form| self.value(&read, form));
        self.conditions_apart(&own.details, value.iter());

        let id = name.as_ref().and_then(|name| outer.id_of(name));
        let fact = match (id, &name, label, form) {
            (Some(id), Some(name), Some(label), Some(form)) => Some(Fact {
                span: read.span,
                id,
                name: name.clone(),
                label,
                form,
                value,
                unit,
                unsettled,
                own: own.details,
            }),
            _ => None,
        };
        (name, fact)
    }

    /// The one form a fact has.
    fn form(&mut self, node: &Node<'_>) -> Option<Form> {
        let form_of = |key: &str| match key {
            "min" | "typ" | "max" => Some("min, typ and max"),
            "value" => Some("value"),
            "text" => Some("text"),
            _ => None,
        };
        let mut forms = node.props.iter().filter_map(|p| Some((form_of(p.key)?, p)));
        let Some((first, _)) = forms.next() else {
            let message = "a fact needs `min`, `typ` or `max`, or `value`, or `text`";
            self.report(Missing, node.name_span, message);
            return None;
        };
        if let Some((_, other)) = forms.find(|(form, _)| *form != first) {
            let message = format!(
                "`{}` does not go with {first}: a fact has one form",
                other.key
            );
            self.report(ProblemKind::Form, other.span, message);
            return None;
        }
        if let Some(prop) = node.prop("text") {
            return self.stated(prop).map(Form::Text);
        }
        if let Some(prop) = node.prop("value") {
            return self.quantity(prop).map(Form::Value);
        }
        // all three are read before a wrong one drops the fact, so that each is reported
        let [min, typ, max] = LIMITS.map(|key| self.limit(node, key));
        Some(Form::Limits {
            min: min.ok()?,
            typ: typ.ok()?,
            max: max.ok()?,
        })
    }

    /// What a fact states as one value; limits that do not fit together are reported.
    fn value(&mut self, node: &Node<'_>, form: &Form) -> Option<Value> {
        match form {
            Form::Text(_) => None,
            Form::Value(number) => number.given().map(|q| (*q.value).clone()),
            Form::Limits { min, typ, max } => {
                let limits = [min, typ, max].map(|l| l.as_ref().and_then(Stated::given));
                match value::joined(limits, node.name_span) {
                    Ok(value) => value,
                    Err(fault) => {
                        self.fault(fault);
                        None
                    }
                }
            }
        }
    }

    /// One of min, typ and max, if it is there; `Err` when it is written wrongly, which is reported.
    fn limit(&mut self, node: &Node<'_>, key: &str) -> Result<Option<Stated<Quantity>>, ()> {
        node.prop(key)
            .map(|prop| self.quantity(prop).ok_or(()))
            .transpose()
    }

    /// `unit` stands exactly where a number is owed and no other bound says the unit.
    fn unit(&mut self, node: &Node<'_>) -> Option<Unit> {
        let numbers = LIMITS.iter().chain(&["value"]).filter_map(|k| node.prop(k));
        let (owed, given): (Vec<_>, Vec<_>) = numbers.partition(|p| p.is(OWED));
        match (owed.first(), given.first(), node.prop("unit")) {
            (Some(owed), None, None) => {
                let message = format!("`{}` is tbd, so the fact needs `unit`", owed.key);
                self.report(Missing, owed.span, message);
                None
            }
            (_, Some(given), Some(unit)) => {
                let message = format!("`{}` has the unit already; leave `unit` out", given.key);
                self.report(ProblemKind::Form, unit.span, message);
                None
            }
            (None, None, Some(unit)) => {
                let message = "`unit` is only for a number that is tbd";
                self.report(ProblemKind::Form, unit.span, message);
                None
            }
            _ => self.unit_prop(node),
        }
    }
}
