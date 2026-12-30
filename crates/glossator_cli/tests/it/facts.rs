//! The `facts` commands and stamps by fact id, driven through the real binary.

use std::os::unix::fs::MetadataExt as _;
use std::process::Output;

use crate::Env;

const CONFIG: &str = "[facts]\nfiles = [\"spec/*.kdl\"]\n";

/// Line 4 is `abs.vbus`, up to line 8.
const POWER: &str = r#"facts version=1 product="Lamp" rev="A"
// the limits of the input
group abs label="Absolute maximum ratings" status=target {
    fact vbus label="Supply voltage" min="-0.3 V" max="22 V" {
        // the diode conducts above this
        note "steady"
        source part=D1 doc="Rev 2" at="table 3"
    }
    fact surge label="Surge current" max=tbd unit="A" status=estimate
    fact storage label="Storage temperature" min="-40 °C" max="85 °C" unsettled=#true
}
"#;

/// Line 7 is `j1.p1`, which refers to `abs.vbus`.
const PINS: &str = r#"facts version=1 product="Lamp" rev="A"
table j1 label="J1 pinout" {
    column pin type=integer
    column name
    column kind one-of="power gnd"
    column use optional=#true
    row p1 pin=1 name="VIN" kind=power use="at most {abs.vbus.max}"
    row p2 pin=2 name="GND" kind=gnd
}
"#;

/// A repository with two fact files that have no problems.
fn facts_env() -> Option<Env> {
    let env = Env::new()?;
    env.write(".glossator/config.toml", CONFIG);
    env.write("spec/power.kdl", POWER);
    env.write("spec/pins.kdl", PINS);
    Some(env)
}

fn read(env: &Env, rel: &str) -> String {
    std::fs::read_to_string(env.path(rel)).unwrap()
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// The lines without the white space that aligns them.
fn squeezed(text: &str) -> Vec<String> {
    text.lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect()
}

fn has_line(text: &str, line: &str) {
    assert!(
        squeezed(text).iter().any(|l| l == line),
        "no line `{line}` in\n{text}"
    );
}

/// Runs a command that must fail with exit code 1.
fn fails(env: &Env, args: &[&str]) -> Output {
    let out = env.run(args);
    assert_eq!(out.status.code(), Some(1), "glossator {args:?}: {out:?}");
    out
}

/// What the shell is offered for the last of `words`: value and help, as fish gets them.
fn offered(env: &Env, words: &[&str]) -> Vec<(String, String)> {
    let out = env
        .command(env!("CARGO_BIN_EXE_glossator"))
        .env("COMPLETE", "fish")
        .args(["--", "glossator"])
        .args(words)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(stderr(&out), "", "completion never writes to the terminal");
    stdout(&out)
        .lines()
        .map(|line| {
            let (value, help) = line.split_once('\t').unwrap_or((line, ""));
            (value.to_owned(), help.to_owned())
        })
        .collect()
}

fn values(offers: &[(String, String)]) -> Vec<&str> {
    offers.iter().map(|(value, _)| value.as_str()).collect()
}

#[test]
fn check_passes_and_lists_what_is_open() {
    let Some(env) = facts_env() else { return };
    let out = env.ok(&["facts", "check"]);
    has_line(&out, "abs.surge tbd spec/power.kdl:9 Surge current");
    has_line(
        &out,
        "abs.storage unsettled spec/power.kdl:10 Storage temperature",
    );
    has_line(&out, "5 facts in 2 files: 0 problems, 2 open");
}

#[test]
fn no_tbd_makes_open_facts_problems() {
    let Some(env) = facts_env() else { return };
    let out = stdout(&fails(&env, &["facts", "check", "--no-tbd"]));
    assert!(out.contains("spec/power.kdl:9:"), "{out}");
    assert!(out.contains("spec/power.kdl:10:"), "{out}");
    has_line(&out, "5 facts in 2 files: 2 problems");
}

#[test]
fn check_shows_each_problem_with_its_line_and_a_mark() {
    let Some(env) = facts_env() else { return };
    env.write(
        "spec/power.kdl",
        &POWER.replace("status=estimate", "status=guess"),
    );
    env.write("spec/pins.kdl", &PINS.replace("kind=gnd", "kind=ground"));
    let out = stdout(&fails(&env, &["facts", "check"]));
    let line = "    fact surge label=\"Surge current\" max=tbd unit=\"A\" status=guess";
    let column = line.find("guess").unwrap() + 1;
    assert!(
        out.contains(&format!(
            "spec/power.kdl:9:{column}: `guess` is no status; there are target"
        )),
        "{out}"
    );
    let marked = format!("  9 | {line}\n    | {}^^^^^\n", " ".repeat(column - 1));
    assert!(out.contains(&marked), "{out}");
    assert!(
        out.contains("spec/pins.kdl:8:"),
        "problems of every file: {out}"
    );
}

#[test]
fn check_from_a_subfolder_names_files_from_the_root() {
    let Some(env) = facts_env() else { return };
    let out = env
        .command(env!("CARGO_BIN_EXE_glossator"))
        .current_dir(env.path("spec"))
        .args(["facts", "check"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    has_line(
        &stdout(&out),
        "abs.surge tbd spec/power.kdl:9 Surge current",
    );
}

#[test]
fn without_configured_files_the_line_to_add_is_named() {
    let Some(env) = Env::new() else { return };
    let err = stderr(&fails(&env, &["facts", "check"]));
    assert!(err.contains("no fact files are configured"), "{err}");
    assert!(err.contains(CONFIG.trim_end()), "{err}");
}

#[test]
fn a_pattern_that_names_nothing_or_leaves_the_repository_is_refused() {
    let Some(env) = facts_env() else { return };
    for (pattern, message) in [
        ("specs/*.kdl", "matches no file"),
        ("../*.kdl", "is not a path inside the repository"),
        ("/etc/*.kdl", "is not a path inside the repository"),
        ("spec/***.kdl", "in [facts] files: "),
    ] {
        let config = CONFIG.replace("spec/*.kdl", pattern);
        env.write(".glossator/config.toml", &config);
        let err = stderr(&fails(&env, &["facts", "check"]));
        assert!(
            err.contains(&format!("`{pattern}`")) && err.contains(message),
            "{err}"
        );
    }
}

#[test]
fn a_file_two_patterns_name_is_read_once() {
    let Some(env) = facts_env() else { return };
    env.write(
        ".glossator/config.toml",
        "[facts]\nfiles = [\"spec/power.kdl\", \"./spec/power.kdl\", \"**/*.kdl\"]\n",
    );
    let out = env.ok(&["facts", "check"]);
    has_line(&out, "5 facts in 2 files: 0 problems, 2 open");
}

#[test]
fn a_link_to_a_missing_file_is_a_problem_and_not_skipped() {
    let Some(env) = facts_env() else { return };
    std::os::unix::fs::symlink("gone.kdl", env.path("spec/link.kdl")).unwrap();
    let out = stdout(&fails(&env, &["facts", "check"]));
    assert!(
        out.contains("spec/link.kdl:1:1: the file cannot be read"),
        "{out}"
    );
}

#[test]
fn ls_gives_id_status_label_and_value() {
    let Some(env) = facts_env() else { return };
    let out = env.ok(&["facts", "ls"]);
    assert_eq!(
        squeezed(&out),
        [
            "j1.p1 - pin 1, name VIN, kind power, use at most {abs.vbus.max}",
            "j1.p2 - pin 2, name GND, kind gnd",
            "abs.vbus target Supply voltage min −0.3 V, max 22 V",
            "abs.surge estimate Surge current max tbd A",
            "abs.storage target, unsettled Storage temperature min −40 °C, max 85 °C",
        ]
    );
    let open = env.ok(&["facts", "ls", "--tbd"]);
    let ids: Vec<_> = open.lines().filter_map(|l| l.split(' ').next()).collect();
    assert_eq!(ids, ["abs.surge", "abs.storage"]);
}

#[test]
fn ls_says_what_is_missing_from_the_list() {
    let Some(env) = facts_env() else { return };
    env.write("spec/power.kdl", &POWER.replace("22 V", "22 nonsense"));
    let out = fails(&env, &["facts", "ls"]);
    assert!(!stdout(&out).contains("abs.vbus "), "{out:?}");
    assert!(stderr(&out).contains("spec/power.kdl:4:"), "{out:?}");
}

#[test]
fn show_gives_sources_and_who_refers_to_the_fact() {
    let Some(env) = facts_env() else { return };
    let out = env.ok(&["facts", "show", "abs.vbus"]);
    for line in [
        "abs.vbus Supply voltage",
        "in abs, Absolute maximum ratings",
        "min −0.3 V",
        "max 22 V",
        "status target (from `abs`)",
        "note steady",
        "source part D1, doc Rev 2, at table 3",
        "referred to {abs.vbus.max} by j1.p1, spec/pins.kdl:7",
        "lines spec/power.kdl:4-8",
    ] {
        has_line(&out, line);
    }
    let pin = env.ok(&["facts", "show", "j1.p1"]);
    has_line(&pin, "refers to {abs.vbus.max} = 22 V");
    has_line(&pin, "referred to nowhere");
    let group = env.ok(&["facts", "show", "abs"]);
    has_line(&group, "abs.surge estimate Surge current max tbd A");
    // no reference can name a group, so "nowhere" would say nothing about its facts
    assert!(!group.contains("referred to"), "{group}");
}

#[test]
fn show_of_an_unknown_id_names_the_one_that_was_meant() {
    let Some(env) = facts_env() else { return };
    let err = stderr(&fails(&env, &["facts", "show", "vbus"]));
    assert!(err.contains("there is no fact `vbus`; is it `abs.vbus`?"));
    let err = stderr(&fails(&env, &["facts", "show", "abs.nothing"]));
    assert!(err.contains("`glossator facts ls` lists the ids"), "{err}");
}

#[test]
fn export_is_the_same_on_stdout_and_in_a_file_which_is_written_only_when_changed() {
    let Some(env) = facts_env() else { return };
    let json = env.ok(&["facts", "export"]);
    serde_json::from_str::<serde_json::Value>(&json).unwrap();
    let args = ["facts", "export", "--out", "facts.json"];
    assert_eq!(env.ok(&args), "wrote facts.json\n");
    assert_eq!(read(&env, "facts.json"), json);
    // a file that is replaced is another file: its inode changes
    let inode = || std::fs::metadata(env.path("facts.json")).unwrap().ino();
    let first = inode();
    assert_eq!(env.ok(&args), "facts.json is up to date\n");
    assert_eq!(inode(), first, "an unchanged file is left untouched");
    env.write("spec/power.kdl", &POWER.replace("22 V", "24 V"));
    assert_eq!(env.ok(&args), "wrote facts.json\n");
    assert_ne!(read(&env, "facts.json"), json);
}

#[test]
fn export_on_stdout_loses_no_character() {
    let Some(env) = facts_env() else { return };
    env.ok(&["facts", "set", "abs.surge", "label", "a\u{7f}b"]);
    let document = env.json(&["facts", "export"]);
    assert!(document.to_string().contains("a\u{7f}b"), "{document}");
    env.ok(&["facts", "export", "--out", "facts.json"]);
    assert_eq!(read(&env, "facts.json"), env.ok(&["facts", "export"]));
}

#[test]
fn export_goes_where_the_command_was_started() {
    let Some(env) = facts_env() else { return };
    let out = env
        .command(env!("CARGO_BIN_EXE_glossator"))
        .current_dir(env.path("spec"))
        .args(["facts", "export", "--out", "facts.json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        read(&env, "spec/facts.json"),
        env.ok(&["facts", "export"]),
        "the same bytes from every folder"
    );
}

#[test]
fn export_is_refused_while_there_are_problems() {
    let Some(env) = facts_env() else { return };
    env.write(
        "spec/pins.kdl",
        &PINS.replace("{abs.vbus.max}", "{abs.gone.max}"),
    );
    let out = fails(&env, &["facts", "export", "--out", "facts.json"]);
    assert!(stderr(&out).contains("spec/pins.kdl:7:"), "{out:?}");
    assert!(!env.path("facts.json").exists());
    assert_eq!(stdout(&fails(&env, &["facts", "export"])), "");
}

#[test]
fn set_changes_one_field_and_nothing_else() {
    let Some(env) = facts_env() else { return };
    let out = env.ok(&["facts", "set", "abs.vbus", "max", "24 V"]);
    assert_eq!(out, "set abs.vbus max to 24 V in spec/power.kdl\n");
    let changed = POWER.replace("22 V", "24 V");
    assert_eq!(read(&env, "spec/power.kdl"), changed);
    assert_eq!(read(&env, "spec/pins.kdl"), PINS);
    // a value that starts with a dash is no option
    env.ok(&["facts", "set", "abs.vbus", "min", "-0.5 V"]);
    assert_eq!(
        read(&env, "spec/power.kdl"),
        changed.replace("-0.3 V", "-0.5 V")
    );
    let names: Vec<_> = std::fs::read_dir(env.path("spec"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(names.len(), 2, "no temporary file is left: {names:?}");
}

#[test]
fn set_that_does_not_pass_the_check_changes_nothing() {
    let Some(env) = facts_env() else { return };
    for (id, field, value, message) in [
        ("abs.vbus", "max", "-5 V", "nothing is changed"),
        ("abs.vbus", "max", "5 A", "nothing is changed"),
        ("abs.vbus", "status", "sure", "nothing is changed"),
        ("abs.vbus", "colour", "red", "has no field `colour`"),
        ("abs.gone", "max", "5 V", "there is no fact `abs.gone`"),
    ] {
        let err = stderr(&fails(&env, &["facts", "set", id, field, value]));
        assert!(err.contains(message), "{id} {field} {value}: {err}");
        assert_eq!(read(&env, "spec/power.kdl"), POWER, "{id} {field} {value}");
    }
}

#[test]
fn set_to_nothing_says_that_the_field_is_removed() {
    let Some(env) = facts_env() else { return };
    let out = env.ok(&["facts", "set", "abs.storage", "max", ""]);
    assert_eq!(out, "removed max of abs.storage in spec/power.kdl\n");
    assert!(!read(&env, "spec/power.kdl").contains("85 °C"));
    let out = env.ok(&["facts", "set", "abs.storage", "max", ""]);
    assert_eq!(out, "abs.storage has no max\n");
    let out = env.ok(&["facts", "set", "abs.storage", "min", "-40 °C"]);
    assert_eq!(out, "abs.storage min is that already\n");
}

#[test]
fn set_of_an_unknown_field_of_a_broken_fact_lists_no_fields() {
    let Some(env) = facts_env() else { return };
    env.write("spec/power.kdl", &POWER.replace("22 V", "22 nonsense"));
    let err = stderr(&fails(&env, &["facts", "set", "abs.vbus", "colour", "red"]));
    assert_eq!(err, "error: `abs.vbus` has no field `colour`\n");
}

#[test]
fn fmt_check_only_names_the_files_and_fmt_writes_them() {
    let Some(env) = facts_env() else { return };
    env.ok(&["facts", "fmt"]);
    let good = read(&env, "spec/power.kdl");
    env.ok(&["facts", "fmt", "--check"]);
    let untidy = good.replace("fact surge ", "      fact   surge    ");
    assert_ne!(untidy, good);
    env.write("spec/power.kdl", &untidy);
    let out = stdout(&fails(&env, &["facts", "fmt", "--check"]));
    assert_eq!(out, "not formatted: spec/power.kdl\n");
    assert_eq!(read(&env, "spec/power.kdl"), untidy);
    assert_eq!(
        env.ok(&["facts", "fmt"]),
        "formatted spec/power.kdl\n",
        "only the file that changes"
    );
    let text = read(&env, "spec/power.kdl");
    assert_eq!(text, good);
    assert!(text.contains("// the diode conducts above this"), "{text}");
}

#[test]
fn fmt_never_writes_a_file_it_could_not_read() {
    let Some(env) = facts_env() else { return };
    let broken = "facts version=1 {\n";
    env.write("spec/power.kdl", broken);
    let latin = b"facts version=1 product=\"\xe9\" rev=\"A\"\n";
    std::fs::write(env.path("spec/pins.kdl"), latin).unwrap();
    let err = stderr(&fails(&env, &["facts", "fmt"]));
    assert!(err.contains("spec/power.kdl:"), "{err}");
    assert!(err.contains("is not UTF-8 text"), "{err}");
    assert_eq!(read(&env, "spec/power.kdl"), broken);
    assert_eq!(std::fs::read(env.path("spec/pins.kdl")).unwrap(), latin);
}

#[test]
fn a_stamp_on_a_fact_goes_stale_when_the_fact_changes() {
    let Some(env) = facts_env() else { return };
    let out = env.ok(&["stamp", "abs.vbus"]);
    assert!(
        out.contains("stamped spec/power.kdl:4-8 (5 lines) as ann@example.org"),
        "{out}"
    );
    env.ok(&["facts", "set", "abs.surge", "label", "Inrush current"]);
    let marks = env.json(&["marks", "spec/power.kdl"]);
    assert_eq!(marks["summary"]["read"], 5, "another fact changed");
    env.ok(&["facts", "set", "abs.vbus", "max", "24 V"]);
    let marks = env.json(&["marks", "spec/power.kdl"]);
    assert_eq!(marks["summary"]["stale"], 1);
}

#[test]
fn a_stamp_without_lines_needs_a_known_id() {
    let Some(env) = facts_env() else { return };
    let err = stderr(&fails(&env, &["stamp", "doc.md"]));
    assert!(
        err.contains("doc.md needs lines: glossator stamp doc.md 12-40"),
        "{err}"
    );
    let err = stderr(&fails(&env, &["stamp", "abs.gone"]));
    assert!(err.contains("there is no fact `abs.gone`"), "{err}");
    // a folder has no lines
    let err = stderr(&fails(&env, &["stamp", "spec"]));
    assert!(err.contains("there is no fact `spec`"), "{err}");
    // the fact files have nothing to do with a file that lacks its lines
    let config = CONFIG.replace("spec/*.kdl", "specs/*.kdl");
    env.write(".glossator/config.toml", &config);
    let err = stderr(&fails(&env, &["stamp", "doc.md"]));
    assert!(err.contains("doc.md needs lines"), "{err}");
    assert!(!env.path(".glossator/stamps").exists());
}

#[test]
fn ids_complete_with_their_labels() {
    let Some(env) = facts_env() else { return };
    let offers = offered(&env, &["facts", "show", "abs.v"]);
    assert_eq!(
        offers,
        [("abs.vbus".to_owned(), "Supply voltage".to_owned())]
    );
    let all = offered(&env, &["facts", "set", ""]);
    assert!(values(&all).contains(&"j1.p2"), "{all:?}");
    let stamp = offered(&env, &["stamp", "abs.s"]);
    let mut stamp = values(&stamp);
    stamp.sort_unstable();
    assert_eq!(stamp, ["abs.storage", "abs.surge"]);
    let file = offered(&env, &["stamp", "doc"]);
    assert_eq!(values(&file), ["doc.md"]);
}

#[test]
fn fields_and_statuses_complete_for_the_typed_id() {
    let Some(env) = facts_env() else { return };
    let max = offered(&env, &["facts", "set", "abs.vbus", "ma"]);
    assert_eq!(max, [("max".to_owned(), "now 22 V".to_owned())]);
    let columns = offered(&env, &["facts", "set", "j1.p1", ""]);
    for field in ["pin", "name", "kind", "use", "status"] {
        assert!(values(&columns).contains(&field), "{field}: {columns:?}");
    }
    assert!(!values(&columns).contains(&"max"), "{columns:?}");
    let status = offered(&env, &["facts", "set", "abs.vbus", "status", "m"]);
    assert_eq!(values(&status), ["measured"]);
    let flag = offered(&env, &["facts", "set", "abs.storage", "unsettled", ""]);
    // the options of the command follow
    assert!(values(&flag).starts_with(&["true", "false"]), "{flag:?}");
    let kinds = offered(&env, &["facts", "set", "j1.p1", "kind", ""]);
    for word in ["power", "gnd", "tbd"] {
        assert!(values(&kinds).contains(&word), "{word}: {kinds:?}");
    }
}

#[test]
fn completion_is_silent_without_fact_files() {
    let Some(env) = Env::new() else { return };
    let offers = offered(&env, &["facts", "show", "a"]);
    assert_eq!(values(&offers), Vec::<&str>::new());
}
