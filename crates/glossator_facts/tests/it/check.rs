//! What checking adds to reading: references, circles, open facts.

use std::fmt::Write as _;

use glossator_facts::{
    Checked, FACTS_MAX, Open, OpenFacts, OpenKind, Problem, ProblemKind, Source, check, read_files,
    read_sources,
};

use crate::support::{HEADER, fixture, read};

/// `line:column kind: message` of each problem.
fn places(problems: &[Problem]) -> Vec<String> {
    let place = |p: &Problem| format!("{}:{} {}: {}", p.line, p.column, p.kind.name(), p.message);
    problems.iter().map(place).collect()
}

/// A fact file with [`HEADER`] before `body`.
fn source(path: &str, body: &str) -> Source {
    Source {
        path: path.into(),
        text: format!("{HEADER}{body}"),
    }
}

fn checked(body: &str) -> Checked {
    check(read(body), OpenFacts::Listed)
}

/// Each open place as `id kind`, with the text it points at.
fn open<'a>(checked: &'a Checked) -> Vec<(&'a str, OpenKind, &'a str)> {
    let shown = |o: &'a Open| {
        let text = &checked.set.file(o.span).text[o.span.range()];
        (o.id.as_str(), o.kind, text)
    };
    checked.open.iter().map(shown).collect()
}

/// The files of `fixtures/check` start with one line per problem they have, in order: `// expect 4:9 kind: part of
/// the message`. A file without such a line is clean.
#[test]
fn each_file_has_the_problems_it_names() {
    let mut wrong = String::new();
    let mut count = 0;
    let mut paths: Vec<_> = std::fs::read_dir(fixture("check"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    paths.sort();
    for path in paths {
        count += 1;
        let text = std::fs::read_to_string(&path).unwrap();
        let expected: Vec<_> = text
            .lines()
            .map_while(|line| line.strip_prefix("// expect "))
            .map(|line| line.split_once(": ").unwrap())
            .collect();
        let problems = check(read_files(std::slice::from_ref(&path)), OpenFacts::Listed).problems;
        let found = places(&problems);
        let fits = found.len() == expected.len()
            && found.iter().zip(&expected).all(|(found, (head, part))| {
                let (place, message) = found.split_once(": ").unwrap();
                place == *head && message.contains(part)
            });
        if !fits {
            writeln!(wrong, "{}: {expected:?}, got {found:#?}", path.display()).unwrap();
        }
    }
    assert!(count > 15, "the files are there");
    assert!(wrong.is_empty(), "{wrong}");
}

#[test]
fn what_is_open_is_listed_by_place() {
    let example = check(read_files(&[fixture("portwright.kdl")]), OpenFacts::Listed);
    assert!(example.problems.is_empty(), "{:?}", example.problems);
    let kinds: Vec<_> = open(&example).iter().map(|o| (o.0, o.1)).collect();
    assert_eq!(
        kinds,
        [
            ("abs.storage", OpenKind::Unsettled),
            ("abs.j702", OpenKind::Owed),
        ]
    );

    let every = checked(
        "table t label=\"T\" {\n  column n type=integer\n  column x\n  row r x=tbd n=tbd\n  row s x=y n=1\n}\ngroup g label=\"G\" status=target {\n  fact a label=\"A\" max=tbd min=\"1 V\"\n  fact b label=\"B\" value=tbd unit=V unsettled=#true\n  fact c label=\"C\" text=tbd\n}\n",
    );
    assert!(every.problems.is_empty(), "{:?}", every.problems);
    assert_eq!(
        open(&every),
        [
            ("t.r", OpenKind::Owed, "tbd"),
            ("t.r", OpenKind::Owed, "tbd"),
            ("g.a", OpenKind::Owed, "tbd"),
            (
                "g.b",
                OpenKind::Unsettled,
                "fact b label=\"B\" value=tbd unit=V unsettled=#true"
            ),
            ("g.b", OpenKind::Owed, "tbd"),
            ("g.c", OpenKind::Owed, "tbd"),
        ]
    );
    assert!(every.open[0].span.start < every.open[1].span.start);
}

#[test]
fn what_is_open_is_a_problem_where_that_is_refused() {
    let refused = check(read_files(&[fixture("portwright.kdl")]), OpenFacts::Refused);
    assert!(refused.open.is_empty(), "{:?}", refused.open);
    assert_eq!(
        places(&refused.problems),
        [
            "12:5 open: `abs.storage` is still unsettled",
            "13:42 open: `abs.j702` is still tbd",
        ]
    );
}

#[test]
fn problems_of_reading_and_checking_are_in_one_order() {
    let reading = read_sources(vec![
        source(
            "a.kdl",
            "group g label=\"G\" {\n  note \"{h.none.max}\"\n  fact a label=\"A\" text=\"{h.b.text}\" colour=red\n  fact c label=\"C\" text=tbd\n}\n",
        ),
        source(
            "b.kdl",
            "group h label=\"H\" {\n  fact b label=\"B\" text=\"{g.a.text}\"\n  fact b label=\"B\" text=\"`\"\n}\n",
        ),
    ]);
    let all = check(reading, OpenFacts::Refused);
    let kinds: Vec<_> = all
        .problems
        .iter()
        .map(|p| (p.path.to_str().unwrap(), p.line, p.kind))
        .collect();
    assert_eq!(
        kinds,
        [
            ("a.kdl", 3, ProblemKind::Reference),
            ("a.kdl", 4, ProblemKind::Circle),
            ("a.kdl", 4, ProblemKind::Unknown),
            ("a.kdl", 5, ProblemKind::Open),
            ("b.kdl", 4, ProblemKind::Duplicate),
            ("b.kdl", 4, ProblemKind::Syntax),
        ],
        "{:#?}",
        places(&all.problems)
    );
}

#[test]
fn an_unknown_id_is_no_problem_when_a_file_was_not_read_whole() {
    let note =
        "group g label=\"G\" {\n  note \"{h.a.max} {g.a.min}\"\n  fact a label=\"A\" text=x\n}\n";
    let kinds = |all: &Checked| -> Vec<_> { all.problems.iter().map(|p| p.kind).collect() };

    let unparsed = read_sources(vec![
        source("a.kdl", note),
        source("b.kdl", "group h {\n  fact a label=\n}\n"),
    ]);
    // `g.a` was read, so its missing field is one
    assert_eq!(
        kinds(&check(unparsed, OpenFacts::Listed)),
        [ProblemKind::Reference, ProblemKind::Syntax]
    );

    let rows = (0..FACTS_MAX).fold(String::new(), |mut rows, n| {
        writeln!(rows, "  row r{n} n={n}").unwrap();
        rows
    });
    let too_many = checked(&format!(
        "{note}table t label=\"T\" {{\n  column n type=integer\n{rows}}}\ngroup h label=\"H\" {{ fact a label=\"A\" text=x; }}\n"
    ));
    assert_eq!(
        kinds(&too_many),
        [ProblemKind::Reference, ProblemKind::Limit]
    );
}

/// The longest chain there can be is followed to its end, and one more reference closes it to a circle.
#[test]
fn a_long_chain_of_references_is_followed() {
    let chain = |last: &str| {
        let facts = (1..FACTS_MAX).fold(String::new(), |mut facts, n| {
            writeln!(
                facts,
                "  fact f{n} label=\"F\" text=\"{{g.f{}.text}}\"",
                n + 1
            )
            .unwrap();
            facts
        });
        checked(&format!(
            "group g label=\"G\" {{\n{facts}  fact f{FACTS_MAX} label=\"F\" text=\"{last}\"\n}}\n"
        ))
    };
    let open_end = chain("the end").problems;
    // it ends without a circle, but no export follows it that far
    assert_eq!(
        open_end.iter().map(|p| p.kind).collect::<Vec<_>>(),
        [ProblemKind::Limit]
    );
    assert_eq!(open_end[0].line, FACTS_MAX - 31);
    let circle = chain("{g.f1.text}").problems;
    assert_eq!(circle.len(), 1);
    assert_eq!((circle[0].kind, circle[0].line), (ProblemKind::Circle, 3));
    assert_eq!(circle[0].message.matches(" -> ").count(), FACTS_MAX);
}

/// Each fact refers to the next one and back to the first, so there are as many circles as facts, each longer than
/// the last. What is not listed is said.
#[test]
fn circles_over_the_limit_are_not_listed_one_by_one() {
    let facts = (1..2000).fold(String::new(), |mut facts, n| {
        writeln!(
            facts,
            "  fact f{n} label=\"F\" text=\"{{g.f1.text}} {{g.f{}.text}}\"",
            n + 1
        )
        .unwrap();
        facts
    });
    let problems = checked(&format!(
        "group g label=\"G\" {{\n{facts}  fact f2000 label=\"F\" text=end\n}}\n"
    ))
    .problems;
    let of_kind = |kind| problems.iter().filter(move |p| p.kind == kind);
    assert_eq!(of_kind(ProblemKind::Limit).count(), 1);
    let steps: usize = of_kind(ProblemKind::Circle)
        .map(|p| p.message.matches(" -> ").count())
        .sum();
    assert!((100_000..102_000).contains(&steps), "{steps}");
}
