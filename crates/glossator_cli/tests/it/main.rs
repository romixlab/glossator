//! The `glossator` binary driven as a person or an editor would, in a scratch git repository with its own key.

#![expect(
    clippy::unwrap_used,
    reason = "test helpers fail the test on any error"
)]
#![expect(clippy::format_collect, reason = "test fixtures, built once per test")]

mod facts;

use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

use serde_json::Value;

/// A scratch repository, home folder and signing key.
struct Env {
    _dir: tempfile::TempDir,
    home: PathBuf,
    repo: PathBuf,
}
#[expect(
    clippy::print_stderr,
    reason = "a skipped test says so in the test output"
)]
fn tool_missing(tool: &str) -> bool {
    let missing = Command::new(tool)
        .arg("-?")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_err();
    if missing {
        eprintln!("skipped: {tool} missing");
    }
    missing
}

impl Env {
    /// `None` when ssh-keygen or git is missing; the test then reports itself skipped.
    fn new() -> Option<Self> {
        if tool_missing("ssh-keygen") || tool_missing("git") {
            return None;
        }
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let repo = dir.path().join("repo");
        std::fs::create_dir_all(home.join(".config/glossator")).unwrap();
        std::fs::create_dir_all(&repo).unwrap();
        let key = home.join("key");
        let st = Command::new("ssh-keygen")
            .args(["-q", "-t", "ed25519", "-N", "", "-C", "test", "-f"])
            .arg(&key)
            .status()
            .unwrap();
        assert!(st.success(), "ssh-keygen");
        std::fs::write(
            home.join(".config/glossator/config.toml"),
            format!(
                "reviewer = \"ann@example.org\"\nsigning_key = \"{}\"\n",
                key.display()
            ),
        )
        .unwrap();
        let env = Self {
            _dir: dir,
            home,
            repo,
        };
        env.git(&["init", "-q"]);
        env.write(
            "doc.md",
            &(1..=30).map(|i| format!("line {i}\n")).collect::<String>(),
        );
        env.git(&["add", "."]);
        env.git(&[
            "-c",
            "user.email=a@b",
            "-c",
            "user.name=a",
            "commit",
            "-qm",
            "init",
        ]);
        Some(env)
    }

    fn command(&self, program: &str) -> Command {
        let mut c = Command::new(program);
        for (k, _) in std::env::vars_os() {
            if k.to_string_lossy().starts_with("CARGO_") {
                c.env_remove(k);
            }
        }
        c.current_dir(&self.repo)
            .env("HOME", &self.home)
            .env("XDG_CONFIG_HOME", self.home.join(".config"))
            .env("XDG_DATA_HOME", self.home.join(".local/share"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("NO_COLOR", "1");
        c
    }

    fn git(&self, args: &[&str]) {
        let st = self.command("git").args(args).status().unwrap();
        assert!(st.success(), "git {args:?}");
    }

    fn write(&self, rel: &str, text: &str) {
        let path = self.repo.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.repo.join(rel)
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(env!("CARGO_BIN_EXE_glossator"))
            .args(args)
            .output()
            .unwrap()
    }

    fn ok(&self, args: &[&str]) -> String {
        let out = self.run(args);
        assert!(
            out.status.success(),
            "glossator {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }

    fn json(&self, args: &[&str]) -> Value {
        serde_json::from_str(&self.ok(args)).unwrap()
    }

    fn edit(&self, rel: &str, f: impl FnOnce(&mut Vec<String>)) {
        let mut lines: Vec<String> = std::fs::read_to_string(self.path(rel))
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect();
        f(&mut lines);
        self.write(rel, &(lines.join("\n") + "\n"));
    }
}

fn spans(v: &Value) -> Vec<(u64, u64)> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|r| (r[0].as_u64().unwrap(), r[1].as_u64().unwrap()))
        .collect()
}

#[test]
fn stamp_follows_moved_lines_and_marks_edited_ones_stale() {
    let Some(env) = Env::new() else { return };
    let out = env.ok(&["stamp", "doc.md", "5-12"]);
    assert!(
        out.contains("stamped doc.md:5-12 (8 lines) as ann@example.org"),
        "{out}"
    );
    assert!(
        out.contains("allowed_signers"),
        "first stamp trusts the key: {out}"
    );
    let m = env.json(&["marks", "doc.md"]);
    assert_eq!(spans(&m["read"]), vec![(5, 12)]);

    env.edit("doc.md", |l| {
        l.insert(0, "new top".to_owned());
        l.insert(0, "another".to_owned());
        l[9] = "line eight, edited".to_owned();
    });
    let m = env.json(&["marks", "doc.md"]);
    assert_eq!(spans(&m["read"]), vec![(7, 9), (11, 14)]);
    assert_eq!(spans(&m["stale"]), vec![(10, 10)]);
    assert_eq!(m["summary"]["read"], 7);
    assert_eq!(m["summary"]["stale"], 1);
    assert_eq!(m["stamps"][0]["verdict"], "valid");

    let s = env.json(&["status", "--json"]);
    assert_eq!(s["files"][0]["path"], "doc.md");
    assert_eq!(s["total"]["lines"], 32);
}

#[test]
fn marks_from_stdin_use_the_unsaved_text() {
    let Some(env) = Env::new() else { return };
    env.ok(&["stamp", "doc.md", "1-3"]);
    let mut child = env
        .command(env!("CARGO_BIN_EXE_glossator"))
        .args(["marks", "doc.md", "--stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    std::io::Write::write_all(
        child.stdin.as_mut().unwrap(),
        b"inserted\nline 1\nline 2\nline 3\n",
    )
    .unwrap();
    let out = child.wait_with_output().unwrap();
    let m: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(spans(&m["read"]), vec![(2, 4)]);
}

#[test]
fn tampered_stamp_fails_verify_and_marks_nothing_read() {
    let Some(env) = Env::new() else { return };
    env.ok(&["stamp", "doc.md", "1-10"]);
    let file = env.path(".glossator/stamps/doc.md.jsonl");
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, text.replace("ann@example.org", "eve@example.org")).unwrap();
    let out = env.run(&["verify"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("1 stamps, 0 valid, 1 not"));
    let m = env.json(&["marks", "doc.md"]);
    assert_eq!(spans(&m["read"]), vec![]);
}

#[test]
fn key_missing_from_allowed_signers_does_not_count() {
    let Some(env) = Env::new() else { return };
    env.ok(&["stamp", "doc.md", "1-10"]);
    assert!(env.run(&["verify"]).status.success());
    std::fs::write(env.path(".glossator/allowed_signers"), "").unwrap();
    let out = env.run(&["verify", "--json"]);
    assert!(!out.status.success());
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v[0]["verdict"], "untrusted");
    assert_eq!(env.json(&["marks", "doc.md"])["summary"]["read"], 0);
}

#[test]
fn comments_are_listed_where_their_lines_are_and_marked_done() {
    let Some(env) = Env::new() else { return };
    let out = env.ok(&["comment", "add", "doc.md", "20-21", "say", "it", "plainly"]);
    let id = out.split_whitespace().nth(1).unwrap().to_owned();
    env.edit("doc.md", |l| l.insert(0, "top".to_owned()));
    let ls = env.ok(&["comment", "ls"]);
    assert_eq!(
        ls.trim(),
        format!("- {id} doc.md:21-22: say it plainly\n  > line 20\n  > line 21"),
        "listed where its lines are now, quoting them as they were"
    );
    let repos = env.home.join(".local/share/glossator/repos");
    let batches = std::fs::read_dir(&repos)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path()
        .join("comments");
    let files: Vec<_> = std::fs::read_dir(&batches)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(files.len(), 1, "one file per quarter hour");
    let name = files[0].to_string_lossy().into_owned();
    assert!(
        name.len() == 22
            && name[16..] == *".jsonl"
            && ["00", "15", "30", "45"].contains(&&name[14..16]),
        "{name}"
    );
    assert!(
        !env.path(".glossator").exists(),
        "comments stay out of the repository"
    );

    env.ok(&["comment", "done", &id[..4]]);
    assert_eq!(env.ok(&["comment", "ls"]).trim(), "no open comments");
    let all = env.json(&["comment", "ls", "--all", "--json"]);
    assert_eq!(all[0]["done"], true);
    assert_eq!(all[0]["quote"], serde_json::json!(["line 20", "line 21"]));
    let marked: Vec<_> = std::fs::read_dir(&batches).unwrap().collect();
    assert_eq!(
        marked.len(),
        1,
        "the done mark goes into the comment's own file"
    );
    assert!(
        !env.run(&["comment", "done", &id]).status.success(),
        "a done comment is not open"
    );
}

#[test]
fn range_outside_the_file_is_refused() {
    let Some(env) = Env::new() else { return };
    let out = env.run(&["stamp", "doc.md", "25-40"]);
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr)
            .contains("lines 25-40 are not a range of a file with 30 lines")
    );
    assert!(!env.run(&["stamp", "doc.md", "9-3"]).status.success());
}

#[test]
fn file_outside_any_repository_is_refused() {
    let Some(env) = Env::new() else { return };
    let outside = env.home.join("loose.md");
    std::fs::write(&outside, "x\n").unwrap();
    let out = env.run(&["stamp", outside.to_str().unwrap(), "1"]);
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("is not inside a git repository"),
        "{out:?}"
    );
}

#[test]
fn nvim_plugin_stamps_comments_and_follows_unsaved_edits() {
    let Some(env) = Env::new() else { return };
    if tool_missing("nvim") {
        return;
    }
    env.write(
        "doc.md",
        &(1..=12).map(|i| format!("line {i}\n")).collect::<String>(),
    );
    let smoke = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../nvim/tests/smoke.lua");
    let out = env
        .command("nvim")
        .env("XDG_STATE_HOME", env.home.join(".local/state"))
        .args(["--headless", "-u", "NONE", "-i", "NONE", "-l"])
        .arg(&smoke)
        .arg(env!("CARGO_BIN_EXE_glossator"))
        .arg(env.path("doc.md"))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn key_held_by_no_agent_asks_to_unlock_it() {
    let Some(env) = Env::new() else { return };
    let key = env.home.join("key");
    std::fs::remove_file(&key).unwrap();
    std::fs::write(
        env.home.join(".config/glossator/config.toml"),
        format!(
            "reviewer = \"ann@example.org\"\nsigning_key = \"{}.pub\"\n",
            key.display()
        ),
    )
    .unwrap();
    let out = env
        .command(env!("CARGO_BIN_EXE_glossator"))
        .env("SSH_AUTH_SOCK", env.home.join("no-agent"))
        .args(["stamp", "doc.md", "1"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("the key is not in ssh-agent; unlock the password manager"),
        "{err}"
    );
    assert!(
        !env.path(".glossator/stamps").exists(),
        "no stamp without a signature"
    );
}

/// A two-section book of three pages, `a.md` read in full once stamped.
fn book_env() -> Option<Env> {
    let env = Env::new()?;
    env.write(
        "zensical.toml",
        "[project]\nsite_name = \"t\"\nnav = [{ \"One\" = [\"a.md\", \"b.md\"] }, { \"Two\" = [\"c/d.md\"] }]\n",
    );
    for page in ["docs/a.md", "docs/b.md", "docs/c/d.md"] {
        env.write(page, "first\nsecond\n");
    }
    env.write("README.md", "outside\n");
    Some(env)
}

#[test]
fn book_steps_through_the_nav_like_the_site_buttons() {
    let Some(env) = book_env() else { return };
    assert_eq!(env.ok(&["book", "next", "docs/b.md"]), "docs/c/d.md\n");
    assert_eq!(env.ok(&["book", "prev", "docs/b.md"]), "docs/a.md\n");
    let last = env.run(&["book", "next", "docs/c/d.md"]);
    assert!(!last.status.success());
    assert!(String::from_utf8_lossy(&last.stderr).contains("docs/c/d.md is the last page"));
    let outside = env.run(&["book", "prev", "README.md"]);
    assert!(
        String::from_utf8_lossy(&outside.stderr).contains("README.md is not a page of the book")
    );
}

#[test]
fn book_unread_skips_read_pages_and_status_lists_the_book_in_order() {
    let Some(env) = book_env() else { return };
    env.ok(&["stamp", "docs/b.md", "1-2"]);
    assert_eq!(env.ok(&["book", "unread", "docs/a.md"]), "docs/c/d.md\n");
    assert_eq!(
        env.ok(&["book", "unread", "docs/c/d.md"]),
        "docs/a.md\n",
        "goes round to the start"
    );
    let status = env.json(&["status", "--book", "--json"]);
    let order: Vec<&str> = status["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap())
        .collect();
    assert_eq!(order, ["docs/a.md", "docs/b.md", "docs/c/d.md"]);
    assert_eq!(status["total"]["lines"], 6, "only the book's pages count");
    env.ok(&["stamp", "docs/a.md", "1-2"]);
    env.ok(&["stamp", "docs/c/d.md", "1-2"]);
    let done = env.run(&["book", "unread", "."]);
    assert!(String::from_utf8_lossy(&done.stderr).contains("every page of the book is read"));
}

#[test]
fn nvim_book_keys_step_through_pages_and_skip_read_ones() {
    let Some(env) = book_env() else { return };
    if tool_missing("nvim") {
        return;
    }
    env.ok(&["stamp", "docs/b.md", "1-2"]);
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../nvim/tests/book.lua");
    let out = env
        .command("nvim")
        .env("XDG_STATE_HOME", env.home.join(".local/state"))
        .args(["--headless", "-u", "NONE", "-i", "NONE", "-l"])
        .arg(&script)
        .arg(env!("CARGO_BIN_EXE_glossator"))
        .arg(env.path("docs/a.md"))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A free local port: bound, then let go.
fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn answers(port: u16) -> bool {
    std::net::TcpStream::connect(("127.0.0.1", port)).is_ok()
}

#[test]
fn book_url_points_at_the_site_until_the_preview_answers() {
    let Some(env) = book_env() else { return };
    let port = free_port();
    env.write(
        "zensical.toml",
        &format!("[project]\nsite_url = \"https://t.example\"\ndev_addr = \"127.0.0.1:{port}\"\nnav = [\"a.md\", \"c/d.md\"]\n"),
    );
    env.write("docs/c/d.md", "# D\n\n## Second part\ntext\n");
    assert_eq!(
        env.ok(&["book", "url", "docs/c/d.md", "--line", "4"]),
        "https://t.example/c/d/#second-part\n"
    );
    let _server = std::net::TcpListener::bind(("127.0.0.1", port)).unwrap();
    assert_eq!(
        env.ok(&["book", "url", "docs/c/d.md"]),
        format!("http://127.0.0.1:{port}/c/d/\n")
    );
}

#[test]
fn nvim_open_goes_to_the_site_or_starts_the_preview_and_stops_it_on_exit() {
    let Some(env) = book_env() else { return };
    if tool_missing("nvim") || tool_missing("python3") {
        return;
    }
    let port = free_port();
    env.write(
        "zensical.toml",
        &format!("[project]\nsite_url = \"https://t.example\"\ndev_addr = \"127.0.0.1:{port}\"\nnav = [\"a.md\"]\n"),
    );
    env.write("docs/a.md", "# A\n\n## Where it starts\ntext\n");
    let settings = env.home.join(".config/glossator/config.toml");
    let preview = format!(
        "\n[preview]\n\"{}\" = [\"python3\", \"-I\", \"-m\", \"http.server\", \"--bind\", \"127.0.0.1\", \"{port}\"]\n",
        env.path("").display()
    );
    let text = std::fs::read_to_string(&settings).unwrap() + &preview;
    std::fs::write(&settings, text).unwrap();
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../nvim/tests/open.lua");
    let out = env
        .command("nvim")
        .env("XDG_STATE_HOME", env.home.join(".local/state"))
        .args(["--headless", "-u", "NONE", "-i", "NONE", "-l"])
        .arg(&script)
        .arg(env!("CARGO_BIN_EXE_glossator"))
        .arg(env.path("docs/a.md"))
        .arg("https://t.example/a/#where-it-starts")
        .arg(format!("http://127.0.0.1:{port}/a/#where-it-starts"))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stopped = (0..250).any(|_| {
        std::thread::sleep(std::time::Duration::from_millis(20));
        !answers(port)
    });
    assert!(stopped, "the preview still answers after nvim quit");
}

#[test]
fn book_export_gives_page_and_section_state_without_names_or_signatures() {
    let Some(env) = book_env() else { return };
    env.write(
        "docs/a.md",
        "# A\n\nintro\n\n## One\nfirst\nsecond\n\n## Two\nthird\n",
    );
    env.ok(&["stamp", "docs/a.md", "1-7"]);
    env.write("docs/b.md", "first\nsecond\nthird\n");
    env.ok(&["stamp", "docs/b.md", "1-3"]);
    env.edit("docs/b.md", |l| l[1] = "second, edited".to_owned());
    let out = env.ok(&["book", "export"]);
    assert!(
        !out.contains("ann@example.org") && !out.contains("ssh-ed25519") && !out.contains("sig"),
        "{out}"
    );
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["format"], 1);
    let a = &v["pages"]["a.md"];
    assert_eq!(
        (a["lines"].as_u64(), a["read"].as_u64()),
        (Some(7), Some(5))
    );
    assert_eq!(
        a["reviewed"].as_str().map(str::len),
        Some(10),
        "a date only"
    );
    let sections: Vec<(Value, &str)> = a["sections"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| (s["id"].clone(), s["state"].as_str().unwrap()))
        .collect();
    assert_eq!(
        sections,
        [
            (Value::Null, "read"),
            ("one".into(), "read"),
            ("two".into(), "unread")
        ]
    );
    assert_eq!(v["pages"]["b.md"]["sections"][0]["state"], "stale");
    assert_eq!(
        a["sections"][1]["reviewed"], a["reviewed"],
        "a read section has its day"
    );
    assert_eq!(
        a["sections"][2]["reviewed"],
        Value::Null,
        "an unread section has none"
    );
    assert_eq!(v["pages"]["c/d.md"]["reviewed"], Value::Null);
    let runs: Vec<(u64, u64, &str)> = a["runs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["from"].as_u64().unwrap(),
                r["to"].as_u64().unwrap(),
                r["state"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(runs, [(1, 7, "read")], "blank lines join the run");
    assert_eq!(a["runs"][0]["reviewed"], a["reviewed"]);
    let b: Vec<(u64, u64, &str)> = v["pages"]["b.md"]["runs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["from"].as_u64().unwrap(),
                r["to"].as_u64().unwrap(),
                r["state"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(b, [(1, 1, "read"), (2, 2, "stale"), (3, 3, "read")]);
}

#[test]
fn signing_error_wins_over_the_message_ssh_keygen_never_read() {
    // ssh-keygen without the key may exit before it reads the message. A stand-in that exits at once, with the
    // message of the real one (key_held_by_no_agent_asks_to_unlock_it checks that), and a message larger than a
    // pipe holds (256 KiB with 16 KiB pages) make the write fail every time.
    let Some(env) = Env::new() else { return };
    let bin = env.home.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let fake = bin.join("ssh-keygen");
    std::fs::write(
        &fake,
        "#!/bin/sh\necho 'No private key found for public key \"key.pub\"' >&2\nexit 255\n",
    )
    .unwrap();
    std::fs::set_permissions(&fake, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    env.write(
        "big.md",
        &(1..=100_000)
            .map(|i| format!("line {i}\n"))
            .collect::<String>(),
    );
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let out = env
        .command(env!("CARGO_BIN_EXE_glossator"))
        .env("PATH", path)
        .args(["stamp", "big.md", "1-100000"])
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("the key is not in ssh-agent"), "{err}");
}
