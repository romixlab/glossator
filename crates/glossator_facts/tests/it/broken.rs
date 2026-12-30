//! One broken file per error: each says in its first line where the problem is and of which kind.

use glossator_facts::read_text;

use crate::support::{fixture, listed};

#[test]
fn each_broken_file_is_refused_at_the_right_place() {
    let mut files: Vec<_> = std::fs::read_dir(fixture("broken"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    files.sort();
    assert!(files.len() > 40, "the broken files are there");
    let mut wrong = Vec::new();
    for path in files {
        let name = path.file_name().unwrap().to_str().unwrap().to_owned();
        let text = std::fs::read_to_string(&path).unwrap();
        let expected = text.lines().next().unwrap().strip_prefix("// expect ");
        let (head, message) = expected.unwrap().split_once(": ").unwrap();
        let reading = read_text(&name, &text);
        let fits = |p: &glossator_facts::Problem| {
            format!("{}:{} {}", p.line, p.column, p.kind.name()) == head
                && p.message.contains(message)
        };
        if !matches!(&reading.problems[..], [only] if fits(only)) {
            wrong.push(format!(
                "{name}: expected {head}: {message}, got\n{}",
                listed(&reading)
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
