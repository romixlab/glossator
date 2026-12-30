//! The `glossator` command: proofread stamps, review comments and coverage of a git repository's text files.

mod facts;
mod report;

use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anstyle::{AnsiColor, Style};
use clap::{CommandFactory as _, Parser, Subcommand, ValueEnum};
use clap_complete::ArgValueCompleter;
use glossator::Error;
use glossator::comment;
use glossator::config::Config;
use glossator::marks::FileMarks;
use glossator::repo::{Repo, split_lines};
use glossator::stamp;

use crate::facts::FactsCmd;

/// Largest buffer `marks --stdin` reads.
// spirit-level: allow(exact-units-quantity) a read limit handed to `Read::take`, which takes a plain u64
const STDIN_BYTES_MAX: u64 = 64 << 20;

const EXAMPLES: &str = "\
Examples:
  glossator stamp docs/spec.md 12-40          stamp lines 12 to 40 as proofread
  glossator comment add src/lib.rs 88 'wrong unit: ms, not s'
  glossator comment ls                        open comments, as a fix list
  glossator comment done 3fa2                 mark a comment done (unique id start)
  glossator status                            coverage of stamped files and the repository
  glossator verify                            check every stamp's signature
  glossator facts check                       check the fact files
  glossator stamp abs.vbus                    stamp a fact's lines as proofread

Completion: source <(COMPLETE=bash glossator)";

#[derive(Parser)]
#[command(name = "glossator", version = vc_build::version!(), about, after_help = EXAMPLES)]
struct Cli {
    /// Colour in the output.
    #[arg(long, value_enum, default_value_t = ColorWhen::Auto, global = true)]
    color: ColorWhen,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Clone, Copy, ValueEnum)]
enum ColorWhen {
    /// When stdout is a terminal and `NO_COLOR` is not set.
    Auto,
    /// Always.
    Always,
    /// Never.
    Never,
}

#[derive(Subcommand)]
enum Cmd {
    /// Stamp lines of a file as proofread, signed with your SSH key.
    ///
    /// The stamp goes to `.glossator/stamps/` in the repository: commit it. It keeps hashes of the lines, not the
    /// text, and stays valid while those lines are unchanged, wherever they move. The first stamp with a new key
    /// adds the key to `.glossator/allowed_signers`.
    ///
    /// The id of a fact, group, table or row in place of a file and lines stamps the lines it stands on, so the
    /// stamp goes stale when the fact changes.
    #[command(
        after_long_help = "Examples:\n  glossator stamp docs/spec.md 12-40\n  glossator stamp src/lib.rs 7\n  glossator stamp abs.vbus"
    )]
    Stamp {
        /// The file; or, without lines, the id of a fact.
        #[arg(value_name = "FILE|ID", add = ArgValueCompleter::new(facts::stamp_targets))]
        file: PathBuf,
        /// Lines: `12-40` or `12`; left out for a fact.
        lines: Option<Lines>,
    },
    /// Review comments for whoever fixes the text, kept on this PC only.
    #[command(subcommand)]
    Comment(CommentCmd),
    /// The review state of one file's lines, as JSON for editors.
    #[command(
        after_long_help = "Examples:\n  glossator marks docs/spec.md\n  cat docs/spec.md | glossator marks docs/spec.md --stdin"
    )]
    Marks {
        /// The file.
        #[arg(value_hint = clap::ValueHint::FilePath)]
        file: PathBuf,
        /// Take the file's current text from stdin (an editor's unsaved buffer).
        #[arg(long)]
        stdin: bool,
    },
    /// Coverage: lines read, stale and unread, per file and for the repository.
    #[command(
        after_long_help = "Examples:\n  glossator status\n  glossator status docs --all\n  glossator status --book\n  glossator status --json"
    )]
    Status(StatusArgs),
    /// The book's reading order (zensical.toml's nav): the page before or after one, the next one left to read.
    #[command(subcommand)]
    Book(BookCmd),
    /// Fact files: a product's facts as data, checked, listed, exported and edited.
    ///
    /// The files are named in `.glossator/config.toml`, relative to the repository root:
    /// `[facts]` with `files = ["spec/*.kdl"]`.
    #[command(subcommand)]
    Facts(FactsCmd),
    /// Check every stamp's signature against `.glossator/allowed_signers`; fails when one does not count.
    #[command(after_long_help = "Examples:\n  glossator verify\n  glossator verify --json")]
    Verify {
        /// JSON instead of text.
        #[arg(long)]
        json: bool,
    },
}

#[derive(clap::Args)]
struct StatusArgs {
    /// Only files under these paths.
    #[arg(value_hint = clap::ValueHint::AnyPath)]
    paths: Vec<PathBuf>,
    /// List every file, also those nobody stamped.
    #[arg(long, conflicts_with = "book")]
    all: bool,
    /// Only the pages of the book (zensical.toml's nav), every one, in reading order.
    #[arg(long)]
    book: bool,
    /// JSON instead of a table.
    #[arg(long)]
    json: bool,
}

impl StatusArgs {
    fn scope(&self) -> report::Scope {
        match (self.book, self.all) {
            (true, _) => report::Scope::Book,
            (false, true) => report::Scope::All,
            (false, false) => report::Scope::Touched,
        }
    }
}

#[derive(Subcommand)]
enum BookCmd {
    /// The page after FILE, as the site's Next button.
    #[command(after_long_help = "Examples:\n  glossator book next docs/tracks.md")]
    Next {
        /// A page of the book.
        #[arg(value_hint = clap::ValueHint::FilePath)]
        file: PathBuf,
    },
    /// The page before FILE, as the site's Previous button.
    #[command(after_long_help = "Examples:\n  glossator book prev docs/tracks.md")]
    Prev {
        /// A page of the book.
        #[arg(value_hint = clap::ValueHint::FilePath)]
        file: PathBuf,
    },
    /// The review of every page as JSON, for the book's build: how much is proofread, per page and section.
    ///
    /// Only stamps with a valid, trusted signature count. Reviewers, keys and signatures are left out.
    #[command(after_long_help = "Examples:\n  glossator book export > target/vz/review.json")]
    Export,
    /// Where FILE is shown: the local preview when it answers, else the published site.
    #[command(
        after_long_help = "Examples:\n  glossator book url docs/tracks.md\n  glossator book url docs/tracks.md --line 40\n  glossator book url docs/tracks.md --json"
    )]
    Url {
        /// A Markdown page under the docs folder.
        #[arg(value_hint = clap::ValueHint::FilePath)]
        file: PathBuf,
        /// At the heading above this line.
        #[arg(long)]
        line: Option<usize>,
        /// Both addresses, whether the preview answers and the preview command, as JSON.
        #[arg(long)]
        json: bool,
    },
    /// The next page after FILE, going round to the start, with lines unread or stale.
    #[command(
        after_long_help = "Examples:\n  glossator book unread docs/tracks.md\n  glossator book unread ."
    )]
    Unread {
        /// Where to start: a page of the book, or any path to start at the first page.
        #[arg(value_hint = clap::ValueHint::AnyPath)]
        file: PathBuf,
    },
}

#[derive(Subcommand)]
enum CommentCmd {
    /// Comment on lines of a file.
    #[command(
        after_long_help = "Examples:\n  glossator comment add docs/spec.md 12-14 say which unit\n  glossator comment add src/lib.rs 88 'wrong unit: ms, not s'"
    )]
    Add {
        /// The file.
        #[arg(value_hint = clap::ValueHint::FilePath)]
        file: PathBuf,
        /// Lines: `12-40` or `12`.
        lines: Lines,
        /// The comment.
        #[arg(required = true, num_args = 1..)]
        text: Vec<String>,
    },
    /// Mark comments done.
    #[command(
        after_long_help = "Examples:\n  glossator comment done 3fa2\n  glossator comment done 3fa2c1d0 77e1"
    )]
    Done {
        /// Comment ids, or unique starts of them.
        #[arg(required = true)]
        ids: Vec<String>,
    },
    /// List open comments with where they are now: a fix list.
    #[command(
        after_long_help = "Examples:\n  glossator comment ls\n  glossator comment ls docs --all\n  glossator comment ls --json"
    )]
    Ls {
        /// Only comments on files under these paths.
        #[arg(value_hint = clap::ValueHint::AnyPath)]
        paths: Vec<PathBuf>,
        /// Also comments marked done.
        #[arg(long)]
        all: bool,
        /// JSON instead of a list.
        #[arg(long)]
        json: bool,
    },
}

/// A line range from the command line.
#[derive(Clone, Copy)]
struct Lines {
    first: usize,
    last: usize,
}

impl std::str::FromStr for Lines {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        let num = |t: &str| {
            t.trim()
                .parse::<usize>()
                .ok()
                .filter(|&n| n > 0)
                .ok_or(format!("{t:?} is not a line number"))
        };
        let (first, last) = match s.split_once('-') {
            Some((a, b)) => (num(a)?, num(b)?),
            None => (num(s)?, num(s)?),
        };
        if last < first {
            return Err(format!("{s}: the range ends before it starts"));
        }
        Ok(Self { first, last })
    }
}

/// What stops a command: glossator's own error, a request about facts that cannot be met, or output that cannot be
/// written.
#[derive(Debug)]
enum Fail {
    Glossator(Error),
    Facts(facts::Refusal),
    Output(std::io::Error),
}

impl std::fmt::Display for Fail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Glossator(e) => e.fmt(f),
            Self::Facts(e) => e.fmt(f),
            Self::Output(e) => write!(f, "output: {e}"),
        }
    }
}

impl From<Error> for Fail {
    fn from(e: Error) -> Self {
        Self::Glossator(e)
    }
}

impl From<facts::Refusal> for Fail {
    fn from(e: facts::Refusal) -> Self {
        Self::Facts(e)
    }
}

impl From<std::io::Error> for Fail {
    fn from(e: std::io::Error) -> Self {
        Self::Output(e)
    }
}

impl From<serde_json::Error> for Fail {
    fn from(e: serde_json::Error) -> Self {
        Self::Glossator(Error::from(e))
    }
}

const ID: Style = AnsiColor::Cyan.on_default();
const READ: Style = AnsiColor::Green.on_default();
const STALE: Style = AnsiColor::Yellow.on_default();
const ERROR: Style = AnsiColor::Red.on_default().bold();
const DIM: Style = Style::new().dimmed();

fn paint(style: Style, text: impl std::fmt::Display) -> String {
    format!("{style}{text}{style:#}")
}

fn main() -> ExitCode {
    vc_complete::complete(Cli::command);
    let cli = Cli::parse();
    match cli.color {
        ColorWhen::Auto => {}
        ColorWhen::Always => anstream::ColorChoice::Always.write_global(),
        ColorWhen::Never => anstream::ColorChoice::Never.write_global(),
    }
    let mut out = anstream::stdout();
    match run(cli.cmd, &mut out) {
        Ok(code) => code,
        Err(e) => {
            writeln!(anstream::stderr(), "{}: {e}", paint(ERROR, "error")).ok();
            ExitCode::FAILURE
        }
    }
}

/// Repository, settings and the file's path in it, for a file named on the command line.
fn open(file: &Path) -> Result<(Repo, Config, String), Fail> {
    let repo = Repo::discover(file)?;
    let config = Config::load(&repo)?;
    let rel = repo.relative(file)?;
    Ok((repo, config, rel))
}

/// Repository and settings of the current folder.
fn open_cwd() -> Result<(Repo, Config), Fail> {
    let repo = Repo::discover(Path::new("."))?;
    let config = Config::load(&repo)?;
    Ok((repo, config))
}

fn run(cmd: Cmd, out: &mut impl std::io::Write) -> Result<ExitCode, Fail> {
    match cmd {
        Cmd::Stamp {
            file,
            lines: Some(lines),
        } => stamp_lines(out, &file, lines)?,
        Cmd::Stamp { file, lines: None } => return facts::stamp(out, &file),
        Cmd::Comment(CommentCmd::Add { file, lines, text }) => {
            add_comment(out, &file, lines, &text.join(" "))?;
        }
        Cmd::Comment(CommentCmd::Done { ids }) => comments_done(out, &ids)?,
        Cmd::Comment(CommentCmd::Ls { paths, all, json }) => {
            report::comments(out, &paths, all, report::Format::json_if(json))?;
        }
        Cmd::Marks { file, stdin } => marks(out, &file, stdin)?,
        Cmd::Status(args) => {
            report::status(
                out,
                &args.paths,
                args.scope(),
                report::Format::json_if(args.json),
            )?;
        }
        Cmd::Book(cmd) => return report::book(out, cmd),
        Cmd::Facts(cmd) => return facts::run(out, cmd),
        Cmd::Verify { json } => return report::verify(out, report::Format::json_if(json)),
    }
    Ok(ExitCode::SUCCESS)
}

fn stamp_lines(out: &mut impl std::io::Write, file: &Path, lines: Lines) -> Result<(), Fail> {
    let (repo, config, rel) = open(file)?;
    let added = stamp::add(
        &repo,
        &config,
        &rel,
        lines.first,
        lines.last,
        jiff::Timestamp::now(),
    )?;
    writeln!(
        out,
        "stamped {rel}:{}-{} ({} lines) as {}, id {}",
        lines.first,
        lines.last,
        lines.last - lines.first + 1,
        added.stamp.body.reviewer,
        paint(ID, added.stamp.id())
    )?;
    if added.trusted_key {
        writeln!(
            out,
            "added your key to .glossator/allowed_signers: commit it with the stamp"
        )?;
    }
    Ok(())
}

fn add_comment(
    out: &mut impl std::io::Write,
    file: &Path,
    lines: Lines,
    text: &str,
) -> Result<(), Fail> {
    let (repo, config, rel) = open(file)?;
    let c = comment::add(
        &repo,
        &config,
        &rel,
        lines.first,
        lines.last,
        text,
        jiff::Timestamp::now(),
    )?;
    writeln!(
        out,
        "comment {} on {rel}:{}-{}",
        paint(ID, &c.id),
        lines.first,
        lines.last
    )?;
    Ok(())
}

fn comments_done(out: &mut impl std::io::Write, ids: &[String]) -> Result<(), Fail> {
    let (repo, config) = open_cwd()?;
    for id in comment::done(&repo, &config, ids, jiff::Timestamp::now())? {
        writeln!(out, "done {}", paint(ID, id))?;
    }
    Ok(())
}

fn marks(out: &mut impl std::io::Write, file: &Path, stdin: bool) -> Result<(), Fail> {
    let (repo, config, rel) = open(file)?;
    let text = if stdin {
        let mut buf = String::new();
        std::io::stdin()
            .take(STDIN_BYTES_MAX)
            .read_to_string(&mut buf)
            .map_err(|source| Error::Io {
                path: PathBuf::from("<stdin>"),
                source,
            })?;
        split_lines(&buf)
    } else {
        repo.read_lines(&rel)?
    };
    let marks = FileMarks::compute(
        &rel,
        &text,
        &stamp::load(&repo, &rel)?,
        &stamp::trust(&repo)?,
        &comment::all(&repo, &config)?,
    )?;
    report::json(out, &marks)
}
