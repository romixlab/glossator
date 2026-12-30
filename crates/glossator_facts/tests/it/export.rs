//! The JSON document of checked facts.

use std::fmt::Write as _;
use std::path::PathBuf;

use glossator_facts::check::{Checked, OpenFacts, check};
use glossator_facts::export::{ExportError, VERSION, export};
use glossator_facts::{ProblemKind, Reading, Source, read_files, read_sources};
use serde_json::{Value, json};

use crate::support::{HEADER, fixture, read};

/// The document of a reading without problems.
fn exported(reading: Reading) -> Value {
    let document = export(&check(reading, OpenFacts::Listed));
    let json = document.unwrap_or_else(|e| panic!("{e}")).to_json();
    serde_json::from_str(&json).unwrap()
}

/// The first item of a file with `body` under the header.
fn item(body: &str) -> Value {
    exported(read(body))["items"][0].clone()
}

/// The first fact of a group with one status and these facts.
fn fact(facts: &str) -> Value {
    item(&format!(
        "group g label=\"G\" status=target {{\n{facts}\n}}\n"
    ))["facts"][0]
        .clone()
}

/// The quantity of a fact with this `value`.
fn quantity(text: &str) -> Value {
    fact(&format!("fact a label=\"A\" value=\"{text}\""))["value"].clone()
}

/// The first note of a fact, with `others` beside the fact.
fn note(text: &str, others: &str) -> Value {
    fact(&format!(
        "fact a label=\"A\" text=x {{ note \"{text}\"; }}\n{others}"
    ))["notes"][0]
        .clone()
}

fn source(path: &str, text: &str) -> Source {
    Source {
        path: PathBuf::from(path),
        text: text.to_owned(),
    }
}

/// Facts nobody looked at, as a caller could put them together.
fn unchecked(body: &str) -> Checked {
    let reading = read(body);
    assert!(reading.problems.is_empty(), "{:?}", reading.problems);
    Checked {
        set: reading.set,
        problems: Vec::new(),
        open: Vec::new(),
    }
}

fn problem(
    result: Result<glossator_facts::export::Document, ExportError>,
) -> glossator_facts::Problem {
    match result {
        Err(ExportError::Problems(problems)) => problems.into_iter().next().unwrap(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_example_file_gives_the_expected_bytes() {
    let checked = check(read_files(&[fixture("portwright.kdl")]), OpenFacts::Listed);
    let json = export(&checked).unwrap().to_json();
    let expected = std::fs::read_to_string(fixture("export/portwright.json")).unwrap();
    assert_eq!(json, expected);
    assert_eq!(
        serde_json::from_str::<Value>(&json).unwrap()["version"],
        VERSION
    );
}

#[test]
fn a_quantity_says_how_it_was_written() {
    let cases = [
        // text, written, min, max, in the unit shown
        ("5 V", "single", json!("5"), json!("5")),
        ("9..36 V", "range", json!("9"), json!("36")),
        ("900 mA..1.1 A", "range", json!("0.9"), json!("1.1")),
        ("±6 kV", "symmetric", json!("-6"), json!("6")),
        (">= 1 kΩ", "at-least", json!("1"), json!(null)),
        ("<= 5 A", "at-most", json!(null), json!("5")),
        ("1 A ±10 %", "tolerance", json!("0.9"), json!("1.1")),
        ("10 V -20 % +80 %", "tolerance", json!("8"), json!("18")),
        ("-10 V ±1 V", "tolerance", json!("-11"), json!("-9")),
        ("3.3 V or 5 V", "union", json!("3.3"), json!("5")),
        ("typ 5 V", "typical", json!(null), json!(null)),
    ];
    for (text, written, min, max) in cases {
        let quantity = quantity(text);
        assert_eq!(quantity["state"], "given", "{text}");
        assert_eq!(quantity["written"], written, "{text}");
        let end = |end: &str| quantity[end].get("decimal").cloned().unwrap_or(json!(null));
        assert_eq!((end("min"), end("max")), (min, max), "{text}");
    }
}

#[test]
fn a_tolerance_keeps_its_middle_and_its_sides() {
    let quantity = quantity("10 V -20 % +80 %");
    assert_eq!(quantity["text"], "10 V −20 % +80 %");
    assert_eq!(
        quantity["nominal"],
        json!({"decimal": "10", "rounded": false, "unit": "V", "si": "10"})
    );
    assert_eq!(quantity["minus"], json!({"decimal": "20", "unit": "%"}));
    assert_eq!(quantity["plus"], json!({"decimal": "80", "unit": "%"}));
}

/// A difference of 5 °C is 5 K, so a side of a tolerance has no SI value that could be read as 278.15 K.
#[test]
fn a_tolerance_on_a_temperature_is_a_difference() {
    let quantity = quantity("25 °C ±5 °C");
    assert_eq!(quantity["nominal"]["si"], "298.15");
    assert_eq!(quantity["plus"], json!({"decimal": "5", "unit": "°C"}));
    assert_eq!(quantity["min"]["si"], "293.15");
    assert_eq!(quantity["max"]["decimal"], "30");
}

#[test]
fn a_union_lists_its_ranges_in_one_unit() {
    let quantity = quantity("0..1 V or 4500 mV ±100 mV typ 0.5 V");
    assert_eq!(quantity["text"], "0..1 V or 4500 mV ±100 mV typ 0.5 V");
    assert_eq!(quantity["typ"]["decimal"], "0.5");
    let alternatives = quantity["alternatives"].as_array().unwrap();
    assert_eq!(alternatives.len(), 2);
    assert_eq!(alternatives[0]["written"], "range");
    assert_eq!(alternatives[1]["written"], "tolerance");
    assert_eq!(alternatives[1]["max"]["decimal"], "4.6");
    assert_eq!(alternatives[1]["nominal"]["unit"], "V");
}

#[test]
fn numbers_are_exact_and_units_are_canonical() {
    let quantity = quantity("4.7 nF");
    assert_eq!(
        quantity["min"],
        json!({"decimal": "4.7", "rounded": false, "unit": "nF", "si": "0.0000000047"})
    );
    let fact = fact("fact a label=\"A\" max=tbd unit=\"m^2\"");
    assert_eq!(fact["unit"], "m²");
    assert_eq!(fact["max"], json!({"state": "tbd", "unit": "m²"}));
}

#[test]
fn the_limits_of_a_fact_share_its_unit() {
    let fact = fact("fact a label=\"A\" min=\"900 mV\" typ=\"1 V\" max=\"1.1 V at T_amb = 25 °C\"");
    assert_eq!(fact["unit"], "V");
    assert_eq!(fact["min"]["decimal"], "0.9");
    assert_eq!(fact["min"]["unit"], "V");
    assert_eq!(fact["min"]["conditions"], json!([]));
    assert_eq!(fact["max"]["conditions"][0]["text"], "T_amb = 25 °C");
}

#[test]
fn empty_owed_and_unsettled_are_three_things() {
    let fact = fact("fact a label=\"A\" min=tbd max=\"5 V\" unsettled=#true");
    assert_eq!(fact["form"], "limits");
    assert_eq!(fact["min"], json!({"state": "tbd", "unit": "V"}));
    assert!(fact.as_object().unwrap()["typ"].is_null());
    assert_eq!(fact["max"]["state"], "given");
    assert_eq!(fact["unsettled"], true);
}

#[test]
fn an_owed_value_and_an_owed_text_say_so() {
    let owed = fact("fact a label=\"A\" value=tbd unit=kV");
    assert_eq!(owed["form"], "value");
    assert_eq!(owed["value"], json!({"state": "tbd", "unit": "kV"}));
    let owed = fact("fact a label=\"A\" text=tbd");
    assert_eq!(owed["form"], "text");
    assert_eq!(owed["text"], json!({"state": "tbd", "unit": null}));
}

#[test]
fn own_and_inherited_stay_apart() {
    let group = item(
        "group g label=\"G\" status=target {\n  at \"T_amb = 25 °C\"\n  at \"V_IN = 12 V\"\n  fact a label=\"A\" max=\"1 V\"\n  fact b label=\"B\" max=\"1 V\" status=simulated { at \"T_amb = 85 °C\"; }\n}\n",
    );
    let texts = |conditions: &Value| -> Vec<String> {
        let all = conditions.as_array().unwrap();
        all.iter()
            .map(|c| c["text"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(group["status"], json!({"own": "target", "inherited": null}));
    let [a, b] = [&group["facts"][0], &group["facts"][1]];
    assert_eq!(a["status"], json!({"own": null, "inherited": "target"}));
    assert_eq!(b["status"], json!({"own": "simulated", "inherited": null}));
    assert!(texts(&a["conditions"]["own"]).is_empty());
    assert_eq!(
        texts(&a["conditions"]["inherited"]),
        ["T_amb = 25 °C", "V_IN = 12 V"]
    );
    assert_eq!(texts(&b["conditions"]["own"]), ["T_amb = 85 °C"]);
    assert_eq!(texts(&b["conditions"]["inherited"]), ["V_IN = 12 V"]);
}

#[test]
fn a_condition_has_its_name_and_value_apart() {
    let fact = fact(
        "fact a label=\"A\" max=\"1 V\" {\n  at \"T_amb in 0..55 °C\"\n  at \"when mode = charging\"\n}",
    );
    let own = &fact["conditions"]["own"];
    assert_eq!(own[0]["kind"], "in");
    assert_eq!(own[0]["name"], "T_amb");
    assert_eq!(own[0]["value"]["max"]["si"], "328.15");
    assert_eq!(
        own[0]["spans"],
        json!([
            {"kind": "subscript", "base": "T", "sub": "amb"},
            {"kind": "text", "text": " in 0..55 °C"}
        ])
    );
    assert_eq!(own[1]["kind"], "when");
    assert_eq!(own[1]["name"], "mode");
    assert_eq!(own[1]["state"], "charging");
    assert!(own[1]["value"].is_null());
    assert_eq!(
        own[1]["spans"],
        json!([{"kind": "text", "text": "when mode = charging"}])
    );
}

/// Notes take only a one-letter symbol for a subscript, and conditions follow the same rule.
#[test]
fn a_condition_name_of_several_letters_stays_text() {
    let fact = fact("fact a label=\"A\" max=\"1 V at f_SW = 1 MHz, load_step = 2 A\"");
    let conditions = &fact["max"]["conditions"];
    assert_eq!(conditions[0]["spans"][0]["kind"], "subscript");
    assert_eq!(
        conditions[1]["spans"],
        json!([{"kind": "text", "text": "load_step = 2 A"}])
    );
}

#[test]
fn each_source_has_its_kind() {
    let fact = fact(
        "fact a label=\"A\" max=\"1 V\" {\n  source part=X1 doc=\"Rev 2\" at=\"3.1\"\n  source sim=\"a.cir\"\n  source report=R1\n  source calc=C1\n}",
    );
    assert_eq!(
        fact["sources"],
        json!([
            {"kind": "part", "name": "X1", "doc": "Rev 2", "at": "3.1"},
            {"kind": "sim", "name": "a.cir", "doc": null, "at": null},
            {"kind": "report", "name": "R1", "doc": null, "at": null},
            {"kind": "calc", "name": "C1", "doc": null, "at": null}
        ])
    );
}

#[test]
fn a_note_arrives_in_pieces() {
    assert_eq!(
        note("`EN` above V_IH", ""),
        json!({
            "text": "EN above V_IH",
            "spans": [
                {"kind": "code", "text": "EN"},
                {"kind": "text", "text": " above "},
                {"kind": "subscript", "base": "V", "sub": "IH"}
            ]
        })
    );
}

#[test]
fn a_reference_brings_its_text_and_keeps_its_id() {
    let note = note(
        "below {g.b.max}, later {g.c.max}",
        "fact b label=\"B\" max=\"22 V at T_amb = 25 °C\"\nfact c label=\"C\" max=tbd unit=V",
    );
    assert_eq!(note["text"], "below 22 V at T_amb = 25 °C, later tbd");
    assert_eq!(
        note["spans"][1],
        json!({
            "kind": "reference", "id": "g.b", "field": "max", "state": "given",
            "text": "22 V at T_amb = 25 °C",
            "spans": [
                {"kind": "text", "text": "22 V at "},
                {"kind": "subscript", "base": "T", "sub": "amb"},
                {"kind": "text", "text": " = 25 °C"}
            ]
        })
    );
    assert_eq!(note["spans"][3]["state"], "tbd");
    assert_eq!(note["spans"][3]["id"], "g.c");
}

#[test]
fn a_reference_to_a_text_brings_its_marks_and_references() {
    let note = note(
        "{g.b.text}",
        "fact b label=\"B\" text=\"over `EN`: {g.c.max}\"\nfact c label=\"C\" max=\"5 V\"",
    );
    assert_eq!(note["text"], "over EN: 5 V");
    let inner = &note["spans"][0]["spans"];
    assert_eq!(inner[1], json!({"kind": "code", "text": "EN"}));
    assert_eq!(inner[3]["id"], "g.c");
}

#[test]
fn cells_have_the_type_of_their_column() {
    let table = item(
        "table t label=\"T\" status=target {\n  column n type=integer label=\"No.\"\n  column w one-of=\"a_b c\"\n  column x\n  column v type=value unit=V\n  column o optional=#true\n  row r n=1 w=\"a_b\" x=\"{t.r.w} and {t.r.n}\" v=\"3.3 V\"\n  row s n=tbd w=c x=tbd v=tbd\n}\n",
    );
    let columns: Vec<_> = table["columns"].as_array().unwrap().iter().collect();
    assert_eq!(columns[0]["heading"], "No.");
    assert_eq!(columns[1]["type"], "one-of");
    assert_eq!(columns[1]["words"], json!(["a_b", "c"]));
    assert_eq!(columns[3]["unit"], "V");
    assert_eq!(columns[4]["optional"], true);
    let row = &table["rows"][0];
    assert_eq!(
        row["cells"][0],
        json!({"state": "given", "type": "integer", "value": 1})
    );
    assert_eq!(
        row["cells"][1],
        json!({"state": "given", "type": "one-of", "word": "a_b"})
    );
    // a word is no text with marks: its underscore is no subscript
    assert_eq!(row["cells"][2]["text"], "a_b and 1");
    assert_eq!(
        row["cells"][2]["spans"][0]["spans"],
        json!([{"kind": "text", "text": "a_b"}])
    );
    assert_eq!(row["cells"][3]["type"], "value");
    assert_eq!(row["cells"][3]["max"]["si"], "3.3");
    assert!(row["cells"][4].is_null());
    assert_eq!(row["status"]["inherited"], "target");
    let owed = &table["rows"][1]["cells"];
    assert_eq!(owed[0], json!({"state": "tbd", "unit": null}));
    assert_eq!(owed[3], json!({"state": "tbd", "unit": "V"}));
}

/// The folder a checkout stands in does not reach the document; what the files are called and say does.
#[test]
fn the_same_files_give_the_same_bytes_in_every_folder() {
    let text = |label: &str| format!("{HEADER}group {label} label=\"G\"\n");
    let written = |names: [&str; 2], label: &str| {
        let dir = tempfile::tempdir().unwrap();
        let paths = names.map(|name| dir.path().join(name));
        for (path, label) in paths.iter().zip([label, "z"]) {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text(label)).unwrap();
        }
        let json = export(&check(read_files(&paths), OpenFacts::Listed))
            .unwrap()
            .to_json();
        assert!(!json.contains(dir.path().to_str().unwrap()), "{json}");
        json
    };
    let first = written(["a.kdl", "more/b.kdl"], "g");
    assert_eq!(first, written(["a.kdl", "more/b.kdl"], "g"));
    let hash = |json: &str| {
        let document: Value = serde_json::from_str(json).unwrap();
        document["inputs"].clone()
    };
    assert_eq!(hash(&first)["files"], json!(["a.kdl", "more/b.kdl"]));
    let renamed = hash(&written(["a.kdl", "more/c.kdl"], "g"));
    let changed = hash(&written(["a.kdl", "more/b.kdl"], "h"));
    assert_ne!(hash(&first)["sha256"], renamed["sha256"]);
    assert_ne!(hash(&first)["sha256"], changed["sha256"]);
}

#[test]
fn facts_with_problems_are_not_exported() {
    let checked = check(
        read("group g label=\"G\" { fact a label=\"A\" max=\"5 V\"; }\n"),
        OpenFacts::Listed,
    );
    assert_eq!(problem(export(&checked)).kind, ProblemKind::Missing);
    let owed = "group g label=\"G\" status=target { fact a label=\"A\" max=tbd unit=V; }\n";
    assert!(export(&check(read(owed), OpenFacts::Listed)).is_ok());
    assert!(export(&check(read(owed), OpenFacts::Refused)).is_err());
}

#[test]
fn one_document_is_about_one_product_and_revision() {
    let other = "facts version=1 product=\"Lamp\" rev=\"B\"\n";
    let reading = read_sources(vec![source("a.kdl", HEADER), source("b.kdl", other)]);
    let problem = problem(export(&check(reading, OpenFacts::Listed)));
    assert_eq!(
        problem.to_string(),
        "b.kdl:1:36: `rev` is `A` in a.kdl; one export is about one product and revision"
    );
}

#[test]
fn files_need_names_that_hold_on_every_machine() {
    let none = export(&check(read_sources(Vec::new()), OpenFacts::Listed));
    assert_eq!(none, Err(ExportError::NoFiles));
    let folder = tempfile::tempdir().unwrap();
    let absolute = folder.path().join("a.kdl");
    let mixed = read_sources(vec![
        source(absolute.to_str().unwrap(), HEADER),
        source("spec/b.kdl", HEADER),
    ]);
    assert_eq!(
        export(&check(mixed, OpenFacts::Listed)),
        Err(ExportError::NoCommonFolder)
    );
}

/// The check finds a circle first; facts that were not checked end in an error too, not in an endless loop.
#[test]
fn a_circle_of_references_ends() {
    let checked = unchecked(
        "group g label=\"G\" {\n  fact a label=\"A\" text=\"{g.b.text}\"\n  fact b label=\"B\" text=\"{g.a.text}\"\n}\n",
    );
    assert_eq!(problem(export(&checked)).kind, ProblemKind::Limit);
}

/// Eight texts that each insert the one before ten times would make 10 GB out of 100 characters.
#[test]
fn references_cannot_multiply_a_text_without_end() {
    let mut facts = format!("  fact t0 label=\"T\" text=\"{}\"\n", "x".repeat(100));
    for n in 1..9 {
        let inserts = format!("{{g.t{}.text}}", n - 1).repeat(10);
        writeln!(facts, "  fact t{n} label=\"T\" text=\"{inserts}\"").unwrap();
    }
    let checked = unchecked(&format!("group g label=\"G\" {{\n{facts}}}\n"));
    let problem = problem(export(&checked));
    assert_eq!(problem.kind, ProblemKind::Limit);
    assert!(problem.message.contains("16 MiB"), "{problem}");
}
