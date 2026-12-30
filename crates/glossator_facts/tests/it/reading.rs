//! What the model holds after reading.

use std::fmt::Write as _;

use glossator_facts::model::{
    Cell, Column, ColumnKind, Element, Fact, Form, Item, Origin, Row, Stated, Status,
};
use glossator_facts::{
    FACTS_MAX, FILE_BYTES_MAX, FactSet, NESTING_MAX, ProblemKind, Source, read_files, read_sources,
    read_text, value,
};

use crate::support::{HEADER, clean, facts, fixture, listed, read};

fn fact<'a>(set: &'a FactSet, id: &str) -> &'a Fact {
    match set.get(id) {
        Some(Element::Fact(_, fact)) => fact,
        other => panic!("{id} is {other:?}"),
    }
}

fn row<'a>(set: &'a FactSet, id: &str) -> &'a Row {
    match set.get(id) {
        Some(Element::Row(_, row)) => row,
        other => panic!("{id} is {other:?}"),
    }
}

/// The file of the design note, read from disk as `glossator facts` will.
#[test]
fn the_example_file_reads_whole() {
    let set = clean(read_files(&[fixture("portwright.kdl")]));
    assert!(set.is_whole());
    let file = &set.files[0];
    let header = file.header.as_ref().unwrap();
    assert_eq!(
        (header.product.value.as_str(), header.rev.value.as_str()),
        ("Portwright", "B")
    );

    let vbus = fact(&set, "abs.vbus");
    assert_eq!(vbus.label.value, "VBUS, either port");
    let Form::Limits { min, typ, max } = &vbus.form else {
        panic!("{:?}", vbus.form)
    };
    assert_eq!(min.as_ref().unwrap().given().unwrap().text.value, "-0.3 V");
    assert!(typ.is_none());
    assert_eq!(max.as_ref().unwrap().given().unwrap().text.value, "22 V");
    let whole = vbus.value.as_ref().unwrap();
    let in_volts = |n: Option<&value::Num>| n.unwrap().to_string();
    assert_eq!(in_volts(whole.ranges().hull().min()), "-0.3");
    assert_eq!(in_volts(whole.ranges().hull().max()), "22");
    assert_eq!(vbus.own.status.unwrap().status, Status::Target);
    assert_eq!(
        vbus.own.notes[0].text.value,
        "steady; the 20 V TVS conducts from 22.2 V"
    );
    let source = &vbus.own.sources[0];
    let Origin::Part { part, doc } = &source.origin else {
        panic!("{:?}", source.origin)
    };
    assert_eq!(
        (part.value.as_str(), doc.as_ref().unwrap().value.as_str()),
        ("AOZ1375DI", "Rev 2.1")
    );
    assert_eq!(
        source.at.as_ref().unwrap().value,
        "absolute maximum ratings"
    );
    assert_eq!(set.lines(vbus.span), 4..=7);
}

#[test]
fn the_example_has_each_form_of_a_fact() {
    let set = clean(read_files(&[fixture("portwright.kdl")]));
    assert!(
        matches!(&fact(&set, "abs.esd-sbu").form, Form::Value(v) if v.given().unwrap().value.to_string() == "±6 kV")
    );
    assert!(fact(&set, "abs.storage").unsettled);
    let owed = fact(&set, "abs.j702");
    assert!(owed.is_owed());
    assert_eq!(owed.unit.as_ref().unwrap().text.value, "V");
    assert!(matches!(&fact(&set, "swd.protocol").form, Form::Text(_)));
}

#[test]
fn the_example_table_has_typed_cells() {
    let set = clean(read_files(&[fixture("portwright.kdl")]));
    let Some(Element::Table(table)) = set.get("j701") else {
        panic!("no table")
    };
    let headings: Vec<_> = table.columns.iter().map(Column::heading).collect();
    assert_eq!(headings, ["pin", "name", "kind", "use"]);
    assert_eq!(
        table.columns[2].kind,
        ColumnKind::OneOf(
            ["io", "power", "gnd", "usb", "relay"]
                .map(str::to_owned)
                .to_vec()
        )
    );
    let gnd = row(&set, "j701.gnd1");
    assert!(matches!(
        gnd.cells[0],
        Some(Stated::Given(Cell::Integer(6, _)))
    ));
    assert!(matches!(&gnd.cells[2], Some(Stated::Given(Cell::Word(w))) if w.value == "gnd"));
    assert!(gnd.cells[3].is_none());
    assert_eq!(set.ids().count(), 10);
}

#[test]
fn a_span_covers_the_node_and_not_the_comments_around_it() {
    let set = facts(
        "group g label=\"G\" {\n  // before\n  fact a label=\"é\" text=\"x {y}\" /* after */ // more\n  fact b label=\"B\" text=y { note \"n\"; } /* } */\n}\n",
    );
    let text = &set.files[0].text;
    let (a, b) = (fact(&set, "g.a"), fact(&set, "g.b"));
    assert_eq!(&text[a.span.range()], "fact a label=\"é\" text=\"x {y}\"");
    assert_eq!(
        &text[b.span.range()],
        "fact b label=\"B\" text=y { note \"n\"; }"
    );
    assert_eq!(&text[b.own.notes[0].span.range()], "note \"n\"");
    let Form::Text(Stated::Given(said)) = &a.form else {
        panic!("{:?}", a.form)
    };
    assert_eq!(&text[said.span.range()], "\"x {y}\"");
    assert_eq!(&text[said.part(2..5).range()], "{y}");
    assert_eq!(set.lines(a.span), 4..=4);
}

#[test]
fn a_part_of_an_escaped_string_is_the_whole_string() {
    let set = facts("group g label=\"G\" { fact a label=\"A\" text=\"a\\tb\"; }\n");
    let Form::Text(Stated::Given(said)) = &fact(&set, "g.a").form else {
        panic!("no text")
    };
    assert_eq!(said.value, "a\tb");
    assert_eq!(said.part(2..3), said.span);
}

#[test]
fn status_comes_from_the_group_unless_the_fact_has_its_own() {
    let set = facts(
        "group g label=\"G\" status=target {\n  at \"T_amb = 25 °C\"\n  note \"of the group\"\n  fact a label=\"A\" max=\"1 V\"\n  fact b label=\"B\" max=\"1 V\" status=simulated\n}\n",
    );
    let status = |id: &str| set.get(id).unwrap().status().unwrap().status;
    assert_eq!(
        (status("g.a"), status("g.b")),
        (Status::Target, Status::Simulated)
    );
    let a = set.get("g.a").unwrap();
    assert!(a.own().status.is_none());
    assert!(a.own().notes.is_empty());
    assert_eq!(a.outer().unwrap().conditions[0].text.value, "T_amb = 25 °C");
    assert_eq!(
        set.get("g").unwrap().own().notes[0].text.value,
        "of the group"
    );
}

#[test]
fn a_condition_of_the_group_holds_until_the_item_has_one_of_that_name() {
    let set = facts(
        "group g label=\"G\" status=target {\n  at \"T_amb = 25 °C\"\n  at \"V_IN = 12 V\"\n  fact a label=\"A\" max=\"1 V\"\n  fact b label=\"B\" max=\"1 V\" { at \"T_amb = 85 °C\"; }\n  fact c label=\"C\" max=\"1 V at T_amb = 55 °C\"\n  fact d label=\"D\" min=\"1 V at T_amb = 55 °C\" max=\"2 V\"\n  fact e label=\"E\" min=\"1 V at T_amb = 55 °C\" max=tbd\n}\n",
    );
    let conditions = |id: &str| -> Vec<String> {
        let held = set.get(id).unwrap().conditions();
        held.iter().map(|c| c.text.value.clone()).collect()
    };
    assert_eq!(conditions("g.a"), ["T_amb = 25 °C", "V_IN = 12 V"]);
    assert_eq!(conditions("g.b"), ["V_IN = 12 V", "T_amb = 85 °C"]);
    assert_eq!(conditions("g.c"), ["V_IN = 12 V"]);
    // the other number has no temperature of its own
    assert_eq!(conditions("g.d"), ["T_amb = 25 °C", "V_IN = 12 V"]);
    assert_eq!(conditions("g.e"), ["T_amb = 25 °C", "V_IN = 12 V"]);
    assert_eq!(
        fact(&set, "g.c").value.as_ref().unwrap().conditions().len(),
        1
    );
}

#[test]
fn an_inverse_inductance_is_not_taken_for_a_sample_rate() {
    let set = facts(
        "group g label=\"G\" status=target {\n  fact a label=\"A\" value=\"5 H⁻¹\"\n  fact b label=\"B\" value=\"2.5 MSa/s\"\n}\n",
    );
    assert!(fact(&set, "g.a").value.is_some());
    assert!(fact(&set, "g.b").value.is_some());
}

#[test]
fn a_row_has_details_of_its_own_and_every_cell_can_be_owed() {
    let set = facts(
        "table t label=\"T\" status=target {\n  column n type=integer label=\"No.\"\n  column w one-of=\"a b\"\n  column x\n  column v type=value unit=V\n  row r n=tbd w=tbd x=tbd v=tbd\n  row s n=-1 w=a x=y v=\"3.3 V\" status=measured {\n    source report=\"R1\" at=\"3.2\"\n    note \"warm\"\n  }\n}\n",
    );
    assert!(
        row(&set, "t.r")
            .cells
            .iter()
            .all(|c| c.as_ref().unwrap().is_owed())
    );
    let s = row(&set, "t.s");
    assert!(matches!(
        s.cells[0],
        Some(Stated::Given(Cell::Integer(-1, _)))
    ));
    assert!(matches!(&s.own.sources[0].origin, Origin::Report(r) if r.value == "R1"));
    assert_eq!(s.own.notes[0].text.value, "warm");
    let Some(Element::Table(table)) = set.get("t") else {
        panic!("no table")
    };
    assert_eq!(table.columns[0].heading(), "No.");
    assert_eq!(table.columns[3].unit.as_ref().unwrap().text.value, "V");
}

#[test]
fn an_id_that_starts_with_a_digit_is_quoted() {
    let set = facts("group g label=\"G\" { fact \"3v3\" label=\"3V3\" text=yes; }\n");
    assert_eq!(fact(&set, "g.3v3").name.value, "3v3");
}

#[test]
fn every_problem_of_every_file_is_reported_in_one_run() {
    let source = |path: &str, text: String| Source {
        path: path.into(),
        text,
    };
    let reading = read_sources(vec![
        source(
            "a.kdl",
            format!(
                "{HEADER}group g label=\"G\" {{\n  fact a label=\"A\" max=1 min=2 colour=red\n  fact b label=\"B\" text=x\n}}\n"
            ),
        ),
        source(
            "b.kdl",
            format!("{HEADER}group h label=\"H\" {{\n  fact a label=\n}}\n"),
        ),
        source(
            "c.kdl",
            format!(
                "{HEADER}group i label=\"I\" {{ fact a label=\"A\" text=x; }}\ngroup g label=\"G\"\n"
            ),
        ),
    ]);
    let places: Vec<_> = reading
        .problems
        .iter()
        .map(|p| (p.path.to_str().unwrap(), p.line, p.kind))
        .collect();
    assert_eq!(
        places,
        [
            ("a.kdl", 3, ProblemKind::Missing),
            ("a.kdl", 3, ProblemKind::Type),
            ("a.kdl", 3, ProblemKind::Type),
            ("a.kdl", 3, ProblemKind::Unknown),
            ("b.kdl", 3, ProblemKind::Syntax),
            ("c.kdl", 3, ProblemKind::Duplicate),
        ],
        "{}",
        listed(&reading)
    );
    assert!(
        reading.problems[5].message.contains("a.kdl:2:7"),
        "{}",
        listed(&reading)
    );
    // what is broken is not in the model, but its id is known; what is whole is there
    let set = &reading.set;
    assert!(set.get("g.a").is_none());
    assert!(set.declared("g.a").is_some());
    assert!(set.get("g.b").is_some());
    assert!(set.get("i.a").is_some());
    assert!(!set.is_whole());
}

#[test]
fn limits_are_reported_and_not_passed() {
    let deep = read(&"a {".repeat(100_000));
    assert_eq!(deep.problems.len(), 1);
    assert_eq!(deep.problems[0].kind, ProblemKind::Limit);
    assert_eq!(
        (deep.problems[0].line, deep.problems[0].column),
        (2, 3 * NESTING_MAX + 3)
    );

    let large = read_text("large.kdl", &" ".repeat(FILE_BYTES_MAX + 1));
    assert_eq!(large.problems[0].kind, ProblemKind::Limit);
    assert_eq!(
        read_text("full.kdl", &" ".repeat(FILE_BYTES_MAX)).problems[0].kind,
        ProblemKind::Missing
    );

    let rows = (0..=FACTS_MAX).fold(String::new(), |mut rows, n| {
        writeln!(rows, "  row r{n} n={n}").unwrap();
        rows
    });
    let many = read(&format!(
        "table t label=\"T\" {{\n  column n type=integer\n{rows}}}\n"
    ));
    assert_eq!(many.problems.len(), 1, "{}", listed(&many));
    assert_eq!(
        (many.problems[0].kind, many.problems[0].line),
        (ProblemKind::Limit, FACTS_MAX + 4)
    );
    assert!(matches!(&many.set.files[0].items[0], Item::Table(t) if t.rows.len() == FACTS_MAX));
}

#[test]
fn a_file_that_cannot_be_read_does_not_stop_the_others() {
    let dir = tempfile::tempdir().unwrap();
    let bad = dir.path().join("bad.kdl");
    std::fs::write(&bad, b"facts \xff").unwrap();
    let large = dir.path().join("large.kdl");
    std::fs::write(&large, " ".repeat(FILE_BYTES_MAX + 1)).unwrap();
    let reading = read_files(&[
        dir.path().join("none.kdl"),
        bad,
        large,
        fixture("portwright.kdl"),
    ]);
    let kinds: Vec<_> = reading.problems.iter().map(|p| p.kind).collect();
    assert_eq!(
        kinds,
        [ProblemKind::File, ProblemKind::File, ProblemKind::Limit]
    );
    assert!(reading.set.get("abs.vbus").is_some());
}

/// Whatever text comes in, reading answers with problems, never with a panic.
#[test]
fn a_damaged_file_never_panics() {
    let text = std::fs::read_to_string(fixture("portwright.kdl")).unwrap();
    let inserts = ["", "\"", "{", "}", "#", "/*", "=", "\\", "é"];
    for (count, (at, _)) in text.char_indices().enumerate() {
        // two of them at each place, all of them over nine places
        for insert in [inserts[count % 9], inserts[(count + 4) % 9]] {
            let (head, tail) = text.split_at(at);
            let skip = tail.chars().next().map_or(0, char::len_utf8);
            let reading = read_text("damaged.kdl", &format!("{head}{insert}{}", &tail[skip..]));
            for problem in &reading.problems {
                assert!(problem.line > 0, "{problem}");
            }
        }
    }
}

#[test]
fn an_owed_unit_takes_the_ascii_spellings_of_a_quantity() {
    for (unit, canonical) in [("degC", "°C"), ("ohm", "Ω"), ("kohm", "kΩ"), ("V", "V")] {
        let body = format!(
            "group g label=\"G\" status=target {{ fact a label=\"A\" max=tbd unit=\"{unit}\"; }}\n"
        );
        let set = facts(&body);
        let Some(Element::Fact(_, fact)) = set.get("g.a") else {
            panic!("{unit}: no fact");
        };
        let same = value::Value::parse(&format!("1 {canonical}")).unwrap();
        assert_eq!(fact.unit.as_ref().unwrap().expr, *same.unit(), "{unit}");
    }
    for wrong in ["Q", "", "3 V", "V at T_amb = 25 °C", "V typ 1 V"] {
        let body = format!(
            "group g label=\"G\" status=target {{ fact a label=\"A\" max=tbd unit=\"{wrong}\"; }}\n"
        );
        assert!(!read(&body).problems.is_empty(), "{wrong}");
    }
}
