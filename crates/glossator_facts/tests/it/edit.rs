//! Setting one field in place, and the canonical layout.

use glossator_facts::edit::{Edit, EditError, format, set};
use glossator_facts::model::{Cell, Element, Form, Stated};
use glossator_facts::{
    FactSet, FileIndex, ProblemKind, Source, read_files, read_sources, read_text,
};

use crate::support::{HEADER, clean, facts, fixture, listed, read};

/// A file with every kind of field, comments in odd places and no regular layout.
fn loose() -> FactSet {
    clean(read_files(&[fixture("edit/loose.kdl")]))
}

fn text_of(set: &FactSet) -> &str {
    &set.files[0].text
}

fn refused(result: Result<Edit, EditError>) -> Vec<glossator_facts::Problem> {
    match result {
        Err(EditError::Refused(problems)) => problems,
        other => panic!("not refused: {other:?}"),
    }
}

/// What an element states, without places.
fn said(facts: &FactSet, id: &str) -> Vec<String> {
    match facts.get(id).expect("the id is in the file") {
        Element::Group(group) => vec![group.label.value.clone()],
        Element::Table(table) => vec![table.label.value.clone()],
        Element::Fact(_, fact) => {
            let mut all = vec![fact.label.value.clone(), fact.unsettled.to_string()];
            all.extend(fact.unit.iter().map(|u| u.text.value.clone()));
            match &fact.form {
                Form::Limits { min, typ, max } => all.extend([min, typ, max].map(|limit| {
                    limit.as_ref().map_or_else(String::new, |l| match l {
                        Stated::Given(q) => q.value.to_string(),
                        Stated::Owed(_) => "owed".to_owned(),
                    })
                })),
                Form::Value(value) => all.extend(value.given().map(|q| q.value.to_string())),
                Form::Text(text) => all.extend(text.given().map(|t| t.value.clone())),
            }
            all
        }
        Element::Row(_, row) => row
            .cells
            .iter()
            .map(|cell| match cell {
                None => String::new(),
                Some(Stated::Owed(_)) => "owed".to_owned(),
                Some(Stated::Given(Cell::Text(t) | Cell::Word(t))) => t.value.clone(),
                Some(Stated::Given(Cell::Integer(n, _))) => n.to_string(),
                Some(Stated::Given(Cell::Value(q))) => q.value.to_string(),
            })
            .collect(),
    }
}

/// Each change replaces exactly the bytes named here; the rest of the file is compared byte for byte.
#[test]
fn setting_a_field_changes_nothing_else() {
    let facts = loose();
    for (id, field, value, old, new) in [
        // a value in place of another
        ("abs.vin", "max", "24 V", "\"22 V\"", "\"24 V\""),
        ("abs.vin", "max", "tbd", "\"22 V\"", "tbd"),
        (
            "abs.vout",
            "label",
            "The \"out\"",
            "\"Output\"",
            "\"The \\\"out\\\"\"",
        ),
        ("abs", "label", "Ratings", "\"Limits\"", "\"Ratings\""),
        (
            "abs",
            "status",
            "estimate",
            "status=target",
            "status=estimate",
        ),
        ("j1.a", "pin", "tbd", "pin=1", "pin=tbd"),
        ("j1.b", "pin", "7", "0x2", "7"),
        ("j1.a", "kind", "gnd", "kind=io", "kind=gnd"),
        // a new property, at its place among the others
        (
            "abs.vin",
            "typ",
            "12 V",
            "min=\"-0.3 V\"",
            "min=\"-0.3 V\" typ=\"12 V\"",
        ),
        (
            "abs.vout",
            "status",
            "simulated",
            "\"5.5 V\"",
            "\"5.5 V\" status=simulated",
        ),
        (
            "abs.esd",
            "unsettled",
            "true",
            "=part-limit",
            "=part-limit unsettled=#true",
        ),
        (
            "j1.b",
            "use",
            "ground pin",
            "kind=gnd",
            "kind=gnd use=\"ground pin\"",
        ),
        ("j1.b", "v", "3.3 V", "kind=gnd", "kind=gnd v=\"3.3 V\""),
        // an optional one goes
        ("abs.vin", "min", "", "  min=\"-0.3 V\"", ""),
        ("abs.vin", "unsettled", "false", "  unsettled=#true", ""),
        ("j1.a", "use", " ", "   use=\"a \\\"b\\\"\"", ""),
        // `unit` comes and goes with what is owed
        ("abs.iin", "max", "3 A", "max=tbd unit=\"A\"", "max=\"3 A\""),
        ("abs.iin", "max", "tbd mA", "unit=\"A\"", "unit=\"mA\""),
        ("abs.esd", "value", "tbd kV", "\"±6 kV\"", "tbd unit=\"kV\""),
        // what is so already stays as it is written
        ("j1.b", "pin", "2", "0x2", "0x2"),
        ("abs.iin", "typ", "", "", ""),
        ("abs.iin", "unsettled", "false", "", ""),
    ] {
        let edit =
            set(&facts, id, field, value).unwrap_or_else(|e| panic!("{id} {field} {value:?}: {e}"));
        assert!(text_of(&facts).contains(old), "{old} is in the file");
        assert_eq!(
            edit,
            Edit {
                file: FileIndex(0),
                text: text_of(&facts).replacen(old, new, 1),
            },
            "{id} {field} {value:?}"
        );
    }
}

#[test]
fn an_owed_cell_gives_its_column_the_unit() {
    let facts = loose();
    let edit = set(&facts, "j1.a", "v", "tbd V").unwrap();
    let column = "column v type=value optional=#true";
    let cell = "use=\"a \\\"b\\\"\"";
    let expected = text_of(&facts)
        .replacen(column, &format!("{column} unit=\"V\""), 1)
        .replacen(cell, &format!("{cell} v=tbd"), 1);
    assert_eq!(edit.text, expected);

    // the unit holds for the whole column: the same one is not written again, another is refused
    let facts = clean(read_text("loose.kdl", &edit.text));
    let again = set(&facts, "j1.b", "v", "tbd V").unwrap();
    assert_eq!(
        again.text,
        expected.replacen("kind=gnd", "kind=gnd v=tbd", 1)
    );
    let ohms = clean(read_text(
        "loose.kdl",
        &expected.replacen("unit=\"V\"", "unit=\"Ω\"", 1),
    ));
    assert!(set(&ohms, "j1.b", "v", "tbd ohm").is_ok());
    let problems = refused(set(&facts, "j1.b", "v", "tbd A"));
    assert_eq!(problems[0].kind, ProblemKind::Form);
    // a cell that is given leaves the column's unit where it is
    let given = set(&facts, "j1.a", "v", "5 V").unwrap();
    assert_eq!(given.text, expected.replacen("v=tbd", "v=\"5 V\"", 1));
}

/// The one fact of a file, set once: its properties after `label` before and after.
fn changed(
    before: &str,
    field: &str,
    value: &str,
) -> Result<String, Vec<glossator_facts::Problem>> {
    let head = format!("{HEADER}group g label=\"G\" status=target {{ fact a label=\"A\" ");
    let reading = read_text("test.kdl", &format!("{head}{before}; }}\n"));
    match set(&reading.set, "g.a", field, value) {
        Ok(edit) => {
            clean(read_text("test.kdl", &edit.text));
            let rest = edit.text.strip_prefix(&head);
            Ok(rest
                .and_then(|r| r.strip_suffix("; }\n"))
                .expect("only the fact changes")
                .to_owned())
        }
        other => Err(refused(other)),
    }
}

/// `tbd V` writes `unit` only where no other number says it.
#[test]
fn a_fact_has_a_unit_only_while_no_number_says_it() {
    for (before, field, value, after) in [
        // another number has the unit, in whatever spelling
        (
            "min=\"-0.3 V\" max=\"22 V\"",
            "max",
            "tbd V",
            "min=\"-0.3 V\" max=tbd",
        ),
        ("min=\"-0.3 V\"", "max", "tbd V", "min=\"-0.3 V\" max=tbd"),
        ("min=\"1 Ω\"", "max", "tbd ohm", "min=\"1 Ω\" max=tbd"),
        (
            "min=\"1 MSa/s\"",
            "max",
            "tbd MSa/s",
            "min=\"1 MSa/s\" max=tbd",
        ),
        (
            "min=\"1 V\" typ=tbd",
            "max",
            "tbd V",
            "min=\"1 V\" typ=tbd max=tbd",
        ),
        // no other number is written
        ("max=\"22 V\"", "max", "tbd V", "max=tbd unit=\"V\""),
        (
            "min=tbd unit=\"Ω\"",
            "max",
            "tbd Ω",
            "min=tbd max=tbd unit=\"Ω\"",
        ),
        // the way back: the first number that is written says the unit
        ("max=tbd unit=\"V\"", "max", "22 V", "max=\"22 V\""),
        (
            "min=\"-0.3 V\" max=tbd",
            "max",
            "22 V",
            "min=\"-0.3 V\" max=\"22 V\"",
        ),
        (
            "min=tbd max=tbd unit=\"V\"",
            "max",
            "900 mV",
            "min=tbd max=\"900 mV\"",
        ),
        // a unit that is one too many goes with the change
        (
            "min=\"1 V\" max=\"2 V\" unit=\"V\"",
            "max",
            "tbd V",
            "min=\"1 V\" max=tbd",
        ),
    ] {
        assert_eq!(
            changed(before, field, value).as_deref(),
            Ok(after),
            "{before}: {field} {value}"
        );
    }
}

#[test]
fn a_unit_that_does_not_go_with_the_one_there_is_refused() {
    for (before, field, value, message) in [
        (
            "min=\"-0.3 V\" max=\"22 V\"",
            "max",
            "tbd A",
            "`min` is `-0.3 V`, not in `A`; write only `tbd`",
        ),
        (
            "min=\"-0.3 V\" max=\"22 V\"",
            "max",
            "tbd mV",
            "`min` is `-0.3 V`, not in `mV`; write only `tbd`",
        ),
        (
            "min=\"-0.3 V\"",
            "max",
            "tbd florins",
            "`min` is `-0.3 V`, not in `florins`; write only `tbd`",
        ),
        // what is owed beside it keeps its unit
        (
            "min=tbd max=tbd unit=\"V\"",
            "max",
            "tbd A",
            "`min` is tbd in this `unit`, not in `A`; write only `tbd`",
        ),
        (
            "min=tbd max=tbd unit=\"V\"",
            "max",
            "3 A",
            "`min` is tbd in this `unit`, which `3 A` does not fit",
        ),
    ] {
        let problems = changed(before, field, value).expect_err(before);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert_eq!(problems[0].kind, ProblemKind::Form);
        assert_eq!(problems[0].message, message);
    }
}

/// Of a property given twice the first one counts: without it the second would hold.
#[test]
fn a_property_given_twice_is_removed_twice() {
    assert_eq!(
        changed("min=\"1 V\" max=\"2 V\" max=\"3 V\"", "max", "").as_deref(),
        Ok("min=\"1 V\"")
    );
}

#[test]
fn a_change_that_brings_a_problem_is_refused() {
    let facts = loose();
    for (id, field, value, kind) in [
        ("abs.vin", "max", "-1 V", ProblemKind::Order),
        ("abs.vin", "max", "22 A", ProblemKind::Dimension),
        ("abs.vin", "max", "22 florins", ProblemKind::Value),
        ("abs.vin", "text", "some", ProblemKind::Form),
        ("abs.vin", "unit", "V", ProblemKind::Form),
        ("abs.vout", "max", "tbd A", ProblemKind::Form),
        ("abs.esd", "value", "tbd", ProblemKind::Missing),
        ("abs.vin", "label", "", ProblemKind::Missing),
        ("abs.vin", "status", "done", ProblemKind::Unknown),
        ("abs.vin", "unsettled", "maybe", ProblemKind::Type),
        ("j1.a", "pin", "one", ProblemKind::Type),
        ("j1.a", "kind", "usb", ProblemKind::Unknown),
        ("j1.a", "pin", "", ProblemKind::Missing),
    ] {
        let problems = refused(set(&facts, id, field, value));
        assert_eq!(
            problems[0].kind, kind,
            "{id} {field} {value:?}: {problems:?}"
        );
    }
}

/// The check runs over all files: what another one refers to does not go.
#[test]
fn a_field_another_file_refers_to_cannot_be_removed() {
    let source = |path: &str, body: &str| Source {
        path: path.into(),
        text: format!("{HEADER}{body}"),
    };
    let facts = clean(read_sources(vec![
        source(
            "a.kdl",
            "group a label=\"A\" { fact x label=\"X\" text=\"{b.y.max}\"; }\n",
        ),
        source(
            "b.kdl",
            "group b label=\"B\" status=target { fact y label=\"Y\" min=\"1 V\" max=\"2 V\"; }\n",
        ),
    ]));
    let problems = refused(set(&facts, "b.y", "max", ""));
    assert_eq!(problems[0].path.to_str(), Some("a.kdl"));
    let edit = set(&facts, "b.y", "min", "").unwrap();
    assert_eq!(edit.file, FileIndex(1));
    assert_eq!(
        edit.text,
        facts.files[1].text.replacen(" min=\"1 V\"", "", 1)
    );
}

#[test]
fn an_unknown_element_or_field_is_named_as_such() {
    let facts = loose();
    for id in ["abs.none", "none", "abs.old", ""] {
        assert_eq!(set(&facts, id, "max", "1 V"), Err(EditError::NoElement));
    }
    for (id, field) in [
        ("abs.vin", "note"),
        ("abs", "max"),
        ("j1", "unit"),
        ("j1.a", "label"),
        ("j1.a", ""),
    ] {
        assert_eq!(set(&facts, id, field, "x"), Err(EditError::NoField));
    }
}

#[test]
fn a_broken_file_can_be_mended_step_by_step() {
    let body = "group g label=\"G\" status=target {\n  fact a max=\"1 V\"\n  fact b label=\"B\" max=\"one\"\n}\n";
    let broken = read(body);
    assert_eq!(broken.problems.len(), 2, "{}", listed(&broken));
    // a problem elsewhere does not stand in the way
    let first = set(&broken.set, "g.a", "label", "A").unwrap();
    assert_eq!(
        first.text,
        text_of(&broken.set).replacen("fact a", "fact a label=\"A\"", 1)
    );
    let half = read_text("test.kdl", &first.text);
    assert_eq!(half.problems.len(), 1, "{}", listed(&half));
    // a wrong value is not taken in place of another wrong one
    assert_eq!(refused(set(&half.set, "g.b", "max", "two")).len(), 1);
    let whole = set(&half.set, "g.b", "max", "1 V").unwrap();
    clean(read_text("test.kdl", &whole.text));
}

/// The change moves the columns of what comes after it, also those a message names.
#[test]
fn an_old_problem_on_the_same_line_is_not_a_new_one() {
    let twice = read(
        "group g label=\"G\" { fact a label=\"A\" text=x; fact b label=\"B\" text=y; fact b label=\"B\" text=z; }\n",
    );
    assert_eq!(twice.problems.len(), 1, "{}", listed(&twice));
    let edit = set(&twice.set, "g.a", "text", "much longer").unwrap();
    assert_eq!(
        edit.text,
        text_of(&twice.set).replacen("text=x", "text=\"much longer\"", 1)
    );
}

#[test]
fn an_id_that_may_stand_in_an_unread_file_is_not_called_unknown() {
    let source = |path: &str, text: String| Source {
        path: path.into(),
        text,
    };
    let reading = read_sources(vec![
        source(
            "a.kdl",
            format!("{HEADER}group g label=\"G\" {{ fact a label=\"A\" text=x; }}\n"),
        ),
        source("b.kdl", format!("{HEADER}group h label=\"H\" {{\n")),
    ]);
    let Err(EditError::NotKdl(problem)) = set(&reading.set, "h.a", "text", "y") else {
        panic!("h.a is not known")
    };
    assert_eq!(problem, reading.problems[0]);
    assert!(set(&reading.set, "g.a", "text", "y").is_ok());

    let missing = read_files(&[fixture("edit/none.kdl")]);
    let Err(EditError::NotKdl(problem)) = format(&missing.set, FileIndex(0)) else {
        panic!("there is no file")
    };
    assert_eq!(problem.kind, ProblemKind::File);
}

#[test]
fn the_loose_file_gets_the_canonical_layout() {
    let before = loose();
    let canonical = std::fs::read_to_string(fixture("edit/canonical.kdl")).unwrap();
    let formatted = format(&before, FileIndex(0)).unwrap();
    assert_eq!(formatted, canonical);

    let after = clean(read_text("loose.kdl", &formatted));
    assert_eq!(format(&after, FileIndex(0)).unwrap(), canonical);
    let ids =
        |facts: &FactSet| -> Vec<String> { facts.ids().map(|(id, _)| id.to_owned()).collect() };
    assert_eq!(ids(&after), ids(&before));
    for id in ids(&before) {
        assert_eq!(said(&after, &id), said(&before, &id), "{id}");
    }
}

/// The example of a fact file is written in the canonical layout already.
#[test]
fn a_canonical_file_stays_as_it_is() {
    let facts = clean(read_files(&[fixture("portwright.kdl")]));
    assert_eq!(format(&facts, FileIndex(0)).unwrap(), text_of(&facts));
}

#[test]
fn each_piece_of_kdl_has_one_layout() {
    for (text, canonical) in [
        ("", ""),
        ("// only\n", "// only\n"),
        ("a{b{c}}", "a {\n    b {\n        c\n    }\n}\n"),
        ("\n\na\n\n\n\nb\n\n", "a\n\nb\n"),
        ("a {\n\n}\n", "a {}\n"),
        ("a { // x\n\n\n  b\n\n}\n", "a { // x\n    b\n}\n"),
        ("a { // {\n}\n", "a { // {\n}\n"),
        ("a {\n  // x\n}\n", "a {\n    // x\n}\n"),
        (
            "a {} /* x */ // y\r\nb;c // z",
            "a {} /* x */ // y\nb\nc // z\n",
        ),
        ("a; /* x */ b\n", "a\n/* x */ b\n"),
        ("a { b; }; c", "a {\n    b\n}\nc\n"),
        (
            "/- // gone\n a\nb /-c=1 { d }\n",
            "/- // gone\n    a\nb /-c=1 {\n    d\n}\n",
        ),
        ("a \\\n\nb", "a \\\n\nb\n"),
        ("a \\ // x\n  b=1\n", "a \\ // x\n    b=1\n"),
        ("a k = \"v\" (t) x\n", "a k=\"v\" (t)x\n"),
        (
            "a  #\"b\\ {\"#  #true  -0xF\n",
            "a #\"b\\ {\"# #true -0xF\n",
        ),
        (
            "a {\n b \"\"\"\n   x  {\n   \"\"\"\n}",
            "a {\n    b \"\"\"\n   x  {\n   \"\"\"\n}\n",
        ),
        ("\u{feff}a  b", "\u{feff}a b\n"),
    ] {
        let layout = |text: &str| format(&read_text("a.kdl", text).set, FileIndex(0));
        assert_eq!(layout(text).as_deref(), Ok(canonical), "{text:?}");
        assert_eq!(
            layout(canonical).as_deref(),
            Ok(canonical),
            "{text:?} twice"
        );
    }
}

/// A file with problems is laid out all the same, unless it is not KDL.
#[test]
fn a_file_with_problems_keeps_them() {
    let mut laid_out = 0;
    for entry in std::fs::read_dir(fixture("broken")).unwrap() {
        let path = entry.unwrap().path();
        let text = std::fs::read_to_string(&path).unwrap();
        let reading = read_text(&path, &text);
        let formatted = match format(&reading.set, FileIndex(0)) {
            Ok(formatted) => formatted,
            Err(error) => {
                assert!(!reading.set.is_whole(), "{}: {error}", path.display());
                assert_eq!(error, EditError::NotKdl(reading.problems[0].clone()));
                continue;
            }
        };
        laid_out += 1;
        let after = read_text(&path, &formatted);
        let kinds = |r: &glossator_facts::Reading| -> Vec<ProblemKind> {
            r.problems.iter().map(|p| p.kind).collect()
        };
        assert_eq!(kinds(&after), kinds(&reading), "{}", path.display());
        assert_eq!(format(&after.set, FileIndex(0)), Ok(formatted));
    }
    assert!(laid_out > 40, "most broken files are KDL");
}

/// Whatever a file looks like, if it is KDL it has a layout, and only one.
#[test]
fn a_damaged_file_never_panics_and_has_one_layout() {
    let text = std::fs::read_to_string(fixture("edit/loose.kdl")).unwrap();
    let inserts = [";", "\n", "\\\n", "/-", "/* c */", "// c\n", "#nan "];
    let mut laid_out = 0;
    for (count, (at, _)) in text.char_indices().enumerate() {
        // two of them at each place, all of them over seven places
        for insert in [inserts[count % 7], inserts[(count + 3) % 7]] {
            let (head, tail) = text.split_at(at);
            let damaged = read_text("damaged.kdl", &format!("{head}{insert}{tail}"));
            let Ok(once) = format(&damaged.set, FileIndex(0)) else {
                continue;
            };
            laid_out += 1;
            let again = format(&read_text("damaged.kdl", &once).set, FileIndex(0));
            assert_eq!(again, Ok(once), "{insert:?} at {at}");
        }
    }
    assert!(laid_out > 200, "many of them are KDL: {laid_out}");
}

/// Text from a person goes into the file as text, whatever is in it.
#[test]
fn a_text_with_kdl_in_it_stays_one_text() {
    let facts = facts("group g label=\"G\" { fact a label=\"A\" text=x; }\n");
    for text in [
        "y\" min=\"1 V",
        "\\",
        "a\nb",
        "*/ // `}` ;",
        "#true",
        "\u{2028}\u{feff}",
    ] {
        let edit = set(&facts, "g.a", "text", text).unwrap();
        let after = clean(read_text("test.kdl", &edit.text));
        assert_eq!(said(&after, "g.a"), ["A", "false", text]);
    }
}
