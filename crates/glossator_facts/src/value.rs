//! Quantities, units and conditions: the only module that calls `si_dynamic`.
//!
//! The types a caller meets in the model are re-exported here. Whatever is wrong with a text comes back as a fault
//! at its place in the file.

pub use si_dynamic::{Condition, Decimal, Interval, Num, Ranges, UnitExpr, Value};

use si_dynamic::{BaseUnit, Dim, Part, Registry, ValueError, ValueErrorKind};

use crate::{ProblemKind, Span, Text};

/// Siemens per time: s²·m⁻²·kg⁻¹·A².
const SIEMENS_PER_TIME: Dim = Dim::new(2, -2, -1, 2, 0, 0, 0);

/// A quantity as written and as read.
#[derive(Clone, Debug)]
pub struct Quantity {
    /// `"-0.3 V"`, as written.
    pub text: Text,
    /// The exact value with its unit.
    pub value: Box<Value>,
}

/// The unit of something that is owed.
#[derive(Clone, Debug)]
pub struct Unit {
    /// As written.
    pub text: Text,
    /// As read.
    pub expr: UnitExpr,
}

/// What is wrong with a quantity, a unit or a condition, and where.
#[derive(Debug)]
pub(crate) struct Fault {
    pub(crate) kind: ProblemKind,
    pub(crate) span: Span,
    pub(crate) message: String,
}

/// Reads a quantity, a range or a tolerance.
pub(crate) fn quantity(text: Text) -> Result<Quantity, Fault> {
    let value = Value::parse(&text.value).map_err(|e| in_text(&e, &text))?;
    no_siemens_per_time(&value, &text)?;
    Ok(Quantity {
        text,
        value: Box::new(value),
    })
}

/// Reads a unit without a number.
pub(crate) fn unit(text: Text) -> Result<Unit, Fault> {
    let wrong = |message: String| Fault {
        kind: ProblemKind::Value,
        span: text.span,
        message,
    };
    let expr = match Registry::electronics().parse_unit(&text.value) {
        Ok(expr) if expr.dim().is_some() => expr,
        read => match (unit_after_one(&text.value), read) {
            (Some(expr), _) => expr,
            (None, Ok(_)) => return Err(wrong(format!("`{}` is not a known unit", text.value))),
            (None, Err(e)) => {
                return Err(wrong(format!("`{}` is not a unit: {e}", text.value)));
            }
        },
    };
    if is_siemens_per_time(&expr) {
        return Err(wrong(sample_rate_hint()));
    }
    Ok(Unit { text, expr })
}

/// The unit as a quantity reads it, which also knows the ASCII spellings `ohm` and `degC`; `None` when the text is
/// more than a unit.
fn unit_after_one(text: &str) -> Option<UnitExpr> {
    let one = Value::parse(&format!("1 {text}")).ok()?;
    let unit = one.unit_text();
    (!unit.is_empty() && one.to_string() == format!("1 {unit}")).then(|| one.unit().clone())
}

/// Reads a condition, `T_amb = 25 °C`.
pub(crate) fn condition(text: &Text) -> Result<Condition, Fault> {
    let condition = Condition::parse_with(&text.value, Registry::electronics())
        .map_err(|e| in_text(&e, text))?;
    if let Some(value) = value_of(&condition) {
        no_siemens_per_time(value, text)?;
    }
    Ok(condition)
}

/// Joins min, typ and max to one value; `None` when none of them is given. A fault that is about none of the three
/// is placed at `fact`.
pub(crate) fn joined(limits: [Option<&Quantity>; 3], fact: Span) -> Result<Option<Value>, Fault> {
    if limits.iter().all(Option::is_none) {
        return Ok(None);
    }
    let [min, typ, max] = limits.map(|l| l.map(|q| &*q.value));
    Value::from_min_typ_max(min, typ, max)
        .map(Some)
        .map_err(|error| {
            let wrong = match error.part() {
                Some(Part::Min) => limits[0],
                Some(Part::Typ) => limits[1],
                Some(Part::Max) => limits[2],
                None => None,
            };
            let message = match error.kind() {
                ValueErrorKind::EmptyRange => "min is above max".to_owned(),
                ValueErrorKind::TypOutside => "typ is not between min and max".to_owned(),
                ValueErrorKind::NotOneQuantity => {
                    "min, typ and max are one quantity each; a range or tolerance is a `value`"
                        .to_owned()
                }
                kind => kind.to_string(),
            };
            Fault {
                kind: problem_kind(error.kind()),
                span: wrong.map_or(fact, |q| q.text.span),
                message,
            }
        })
}

/// Whether a quantity can be given in a unit.
pub(crate) fn fits(quantity: &Quantity, unit: &Unit) -> Result<(), Fault> {
    quantity
        .value
        .min_in(&unit.expr)
        .map(|_| ())
        .map_err(|e| Fault {
            kind: problem_kind(e.kind()),
            span: quantity.text.span,
            message: format!("the column is in `{}`: {}", unit.text.value, e.kind()),
        })
}

/// Whether two conditions are about the same thing, so that one replaces the other: the same name, or the same axis
/// of states. States without an axis share the only one there is.
#[must_use]
pub fn same_name(a: &Condition, b: &Condition) -> bool {
    match (a, b) {
        (Condition::When { axis: a, .. }, Condition::When { axis: b, .. }) => a == b,
        (Condition::When { .. }, _) | (_, Condition::When { .. }) => false,
        _ => a.name() == b.name(),
    }
}

fn value_of(condition: &Condition) -> Option<&Value> {
    match condition {
        Condition::Equals { value, .. } | Condition::In { value, .. } => Some(value),
        _ => None,
    }
}

/// An error of parsing `text`, at the part of the file it is about.
fn in_text(error: &ValueError, text: &Text) -> Fault {
    Fault {
        kind: problem_kind(error.kind()),
        span: error.span().map_or(text.span, |range| text.part(range)),
        message: format!("`{}`: {}", text.value, error.kind()),
    }
}

const fn problem_kind(kind: &ValueErrorKind) -> ProblemKind {
    match kind {
        ValueErrorKind::Mismatch { .. } => ProblemKind::Dimension,
        ValueErrorKind::EmptyRange | ValueErrorKind::TypOutside => ProblemKind::Order,
        ValueErrorKind::DuplicateCondition { .. } => ProblemKind::Repeated,
        _ => ProblemKind::Value,
    }
}

/// Refuses `2.5 MS/s`, in the value and in its conditions.
fn no_siemens_per_time(value: &Value, text: &Text) -> Result<(), Fault> {
    if is_siemens_per_time(value.unit()) {
        return Err(Fault {
            kind: ProblemKind::Value,
            span: text.span,
            message: sample_rate_hint(),
        });
    }
    value
        .conditions()
        .iter()
        .filter_map(value_of)
        .try_for_each(|inner| no_siemens_per_time(inner, text))
}

fn sample_rate_hint() -> String {
    "`S` is siemens; samples are `Sa`, so a sample rate is written as `MSa/s`".to_owned()
}

/// Whether a unit is siemens per time and is written with siemens: 1/H has the same dimension and is meant.
fn is_siemens_per_time(unit: &UnitExpr) -> bool {
    unit.dim() == Some(SIEMENS_PER_TIME) && has_siemens(unit)
}

fn has_siemens(unit: &UnitExpr) -> bool {
    match unit {
        UnitExpr::Unit(unit) => unit.base == BaseUnit::Siemens,
        UnitExpr::Mul(a, b) | UnitExpr::Div(a, b) => has_siemens(a) || has_siemens(b),
        UnitExpr::Pow(a, _) => has_siemens(a),
    }
}
