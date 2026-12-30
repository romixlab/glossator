//! Marks in texts, and what references find.

use std::fmt::Write as _;

use glossator_facts::FactSet;
use glossator_facts::markup::{Piece, Reference, Target, Unresolved, pieces, resolve};
use glossator_facts::model::{Element, Form, Item, Stated};

use crate::support::facts;

/// The text of a text fact.
fn text_of(form: &Form) -> &glossator_facts::Text {
    match form {
        Form::Text(Stated::Given(text)) => text,
        other => panic!("{other:?}"),
    }
}

/// The set with one text fact, `g.a`; `text` is written as a raw string.
fn one(text: &str) -> FactSet {
    facts(&format!(
        "group g label=\"G\" {{\n  fact a label=\"A\" text=#\"{text}\"#\n}}\n"
    ))
}

fn split(text: &str) -> Vec<Piece> {
    let set = one(text);
    let Some(Element::Fact(_, fact)) = set.get("g.a") else {
        panic!("no fact")
    };
    pieces(text_of(&fact.form)).unwrap_or_else(|wrong| panic!("{text}: {wrong:?}"))
}

fn plain(text: &str) -> Piece {
    Piece::Text(text.to_owned())
}

fn code(text: &str) -> Piece {
    Piece::Code(text.to_owned())
}

fn subscript(base: &str, sub: &str) -> Piece {
    Piece::Subscript {
        base: base.to_owned(),
        sub: sub.to_owned(),
    }
}

/// The text a piece was read from.
fn written(piece: &Piece) -> String {
    match piece {
        Piece::Text(text) => text.clone(),
        Piece::Code(code) => format!("`{code}`"),
        Piece::Subscript { base, sub } => format!("{base}_{sub}"),
        Piece::Reference(Reference { id, field, .. }) => format!("{{{id}.{field}}}"),
    }
}

#[test]
fn a_text_is_split_at_its_marks() {
    let set = one("above V_IH set `EN_{x}`, up to {abs.vbus.max}.");
    let Some(Element::Fact(_, fact)) = set.get("g.a") else {
        panic!("no fact")
    };
    let found = pieces(text_of(&fact.form)).unwrap();
    let Some(Piece::Reference(reference)) = found.get(5) else {
        panic!("{found:?}")
    };
    assert_eq!(
        (reference.id.as_str(), reference.field.as_str()),
        ("abs.vbus", "max")
    );
    assert_eq!(&set.files[0].text[reference.span.range()], "{abs.vbus.max}");
    assert_eq!(
        found,
        [
            plain("above "),
            subscript("V", "IH"),
            plain(" set "),
            code("EN_{x}"),
            plain(", up to "),
            Piece::Reference(reference.clone()),
            plain("."),
        ]
    );
}

#[test]
fn a_subscript_is_one_letter_with_one_underscore() {
    for (word, base, sub) in [
        ("V_IH", "V", "IH"),
        ("T_amb", "T", "amb"),
        ("t_1", "t", "1"),
        ("θ_JA", "θ", "JA"),
        ("ΔV_OUT", "ΔV", "OUT"),
        ("Δ_max", "Δ", "max"),
    ] {
        assert_eq!(split(word), [subscript(base, sub)], "{word}");
        assert_eq!(
            split(&format!("({word}-{word})")),
            [
                plain("("),
                subscript(base, sub),
                plain("-"),
                subscript(base, sub),
                plain(")"),
            ],
            "{word}"
        );
    }
    for word in [
        "max_packet",
        "max_packet_size",
        "V_IN_MAX",
        "USB_DP",
        "FDCAN2_TX",
        "V_",
        "_V",
        "V__IH",
        "1_000",
        "a _ b",
    ] {
        assert_eq!(split(word), [plain(word)], "{word}");
    }
    assert_eq!(split("`V_IH`"), [code("V_IH")]);
}

/// Every short text of marks and letters: what is accepted is kept letter for letter, what is refused says where.
#[test]
fn no_part_of_a_text_is_lost() {
    let signs = ["`", "{", "}", ".", "_", "V", "é"];
    let mut texts: Vec<String> = vec![String::new()];
    let mut from = 0;
    for _ in 0..4 {
        let until = texts.len();
        for at in from..until {
            for sign in signs {
                texts.push(format!("{}{sign}", texts[at]));
            }
        }
        from = until;
    }
    let body = texts[1..]
        .iter()
        .enumerate()
        .fold(String::new(), |mut body, (n, text)| {
            writeln!(body, "  fact f{n} label=\"F\" text=#\"{text}\"#").unwrap();
            body
        });
    let set = facts(&format!("group g label=\"G\" {{\n{body}}}\n"));
    let Item::Group(group) = &set.files[0].items[0] else {
        panic!("no group")
    };
    assert_eq!(group.facts.len(), 7 + 49 + 343 + 2401);
    for (fact, text) in group.facts.iter().zip(&texts[1..]) {
        let read = text_of(&fact.form);
        assert_eq!(&read.value, text);
        match pieces(read) {
            Ok(found) => {
                let back: String = found.iter().map(written).collect();
                assert_eq!(&back, text);
            }
            Err(wrong) => {
                assert!(!wrong.is_empty(), "{text}");
                for (span, message) in wrong {
                    let at = &set.files[0].text[span.range()];
                    assert!(at.starts_with(['`', '{', '}']), "{text}: {at}: {message}");
                }
            }
        }
    }
}

#[test]
fn a_reference_finds_each_kind_of_field() {
    let set = facts(
        "group g label=\"G\" status=target {\n  fact a label=\"A\" min=\"1 V\" max=tbd\n  fact b label=\"B\" value=\"±6 kV\"\n  fact c label=\"C\" text=yes\n  fact d label=\"D\" text=tbd\n}\ntable t label=\"T\" status=target {\n  column n type=integer\n  column w one-of=\"io gnd\"\n  column x\n  column v type=value unit=V\n  column o optional=#true\n  row r n=7 w=io x=free v=\"3.3 V\"\n  row s n=tbd w=tbd x=tbd v=tbd\n}\n",
    );
    let span = set.declared("g").unwrap();
    let find = |id: &str, field: &str| {
        let reference = Reference {
            id: id.to_owned(),
            field: field.to_owned(),
            span,
        };
        match resolve(&set, &reference) {
            Ok(Target::Quantity(quantity)) => format!("quantity {}", quantity.text.value),
            Ok(Target::Text(text)) => format!("text {}", text.value),
            Ok(Target::Integer(number)) => format!("integer {number}"),
            Ok(Target::Owed(span)) => format!("owed {}", &set.files[0].text[span.range()]),
            Err(Unresolved::NoElement) => "no element".to_owned(),
            Err(Unresolved::NoField) => "no field".to_owned(),
            Err(Unresolved::EmptyField) => "empty".to_owned(),
        }
    };
    for (id, field, expected) in [
        ("g.a", "min", "quantity 1 V"),
        ("g.a", "typ", "empty"),
        ("g.a", "max", "owed tbd"),
        ("g.a", "value", "no field"),
        ("g.a", "label", "no field"),
        ("g.b", "value", "quantity ±6 kV"),
        ("g.b", "max", "no field"),
        ("g.c", "text", "text yes"),
        ("g.d", "text", "owed tbd"),
        ("g.e", "text", "no element"),
        ("g", "label", "no field"),
        ("t", "n", "no field"),
        ("t.r", "n", "integer 7"),
        ("t.r", "w", "text io"),
        ("t.r", "x", "text free"),
        ("t.r", "v", "quantity 3.3 V"),
        ("t.r", "o", "empty"),
        ("t.r", "p", "no field"),
        ("t.s", "n", "owed tbd"),
        ("t.s", "w", "owed tbd"),
        ("t.s", "x", "owed tbd"),
        ("t.s", "v", "owed tbd"),
    ] {
        assert_eq!(find(id, field), expected, "{id}.{field}");
    }
}
