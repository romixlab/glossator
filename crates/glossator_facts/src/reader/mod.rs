//! From fact files to the model, with every problem on the way.

mod details;
mod fact;
mod node;
pub(crate) mod scan;
mod table;

use std::fs::File;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use kdl::{KdlDiagnostic, KdlDocument, KdlNode};

use crate::model::{Declared, FactFile, FactSet, Header, Item};
use crate::{FileIndex, Problem, ProblemKind, Span};

/// The largest fact file, in bytes.
// spirit-level: allow(C0033) compared with `str::len` alone, which is a plain usize of bytes
pub const FILE_BYTES_MAX: usize = 4 * 1024 * 1024;
/// The most facts and table rows of all files together.
pub const FACTS_MAX: usize = 10_000;
/// How deep blocks may stand inside each other.
pub const NESTING_MAX: usize = 8;

/// The version of the fact file format, `facts version=1`.
const VERSION: i64 = 1;

/// A fact file's text, from wherever it comes.
#[derive(Clone, Debug)]
pub struct Source {
    /// The path problems name.
    pub path: PathBuf,
    /// The whole text.
    pub text: String,
}

/// What reading gave.
#[derive(Clone, Debug, Default)]
pub struct Reading {
    /// The model. With problems it holds what could be read all the same, so that further checks can run on it.
    pub set: FactSet,
    /// Every problem, by file in the order given, then by place.
    pub problems: Vec<Problem>,
}

/// Reads fact files from disk. A file that cannot be read is a problem like any other.
#[must_use]
pub fn read_files(paths: &[PathBuf]) -> Reading {
    read_all(paths.iter().map(|path| (path.clone(), load(path))))
}

/// Reads fact files whose text is at hand.
#[must_use]
pub fn read_sources(sources: Vec<Source>) -> Reading {
    read_all(sources.into_iter().map(|s| (s.path, Ok(s.text))))
}

/// Reads one fact file from a string; `path` is what problems name.
#[must_use]
pub fn read_text(path: impl Into<PathBuf>, text: &str) -> Reading {
    read_sources(vec![Source {
        path: path.into(),
        text: text.to_owned(),
    }])
}

/// The text of a file, or why there is none.
fn load(path: &Path) -> Result<String, String> {
    let mut bytes = Vec::new();
    // one byte over the limit is enough to see that it is passed
    let limit = u64::try_from(FILE_BYTES_MAX).map_or(u64::MAX, |max| max + 1);
    File::open(path)
        .and_then(|file| file.take(limit).read_to_end(&mut bytes))
        .map_err(|e| format!("cannot be read: {e}"))?;
    if bytes.len() > FILE_BYTES_MAX {
        // the text is not looked at; `read_file` reports the limit by its length
        return Ok(String::from_utf8_lossy(&bytes).into_owned());
    }
    String::from_utf8(bytes).map_err(|e| {
        format!(
            "is not UTF-8 text, from byte {}",
            e.utf8_error().valid_up_to()
        )
    })
}

fn read_all(files: impl Iterator<Item = (PathBuf, Result<String, String>)>) -> Reading {
    let mut reading = Reading::default();
    let mut count = 0;
    for (index, (path, text)) in files.enumerate() {
        let (text, refusal) = match text {
            Ok(text) if text.len() > FILE_BYTES_MAX => {
                let message = format!("is larger than {} MiB", FILE_BYTES_MAX / (1024 * 1024));
                (String::new(), Some((ProblemKind::Limit, message)))
            }
            Ok(text) => (text, None),
            Err(message) => (String::new(), Some((ProblemKind::File, message))),
        };
        reading.set.files.push(FactFile {
            path,
            text,
            parsed: false,
            header: None,
            items: Vec::new(),
        });
        let mut reader = FileReader {
            index: FileIndex(index),
            set: &mut reading.set,
            problems: Vec::new(),
            count: &mut count,
        };
        match refusal {
            Some((kind, message)) => {
                let start = reader.span(0, 0);
                reader.report(kind, start, format!("the file {message}"));
            }
            None => reader.read(),
        }
        let mut problems = reader.problems;
        problems.sort_by_key(|p| p.span.start);
        reading.problems.append(&mut problems);
    }
    reading
}

/// Reads one file into the set.
struct FileReader<'s> {
    index: FileIndex,
    set: &'s mut FactSet,
    problems: Vec<Problem>,
    /// Facts and rows so far, of all files.
    count: &'s mut usize,
}

impl FileReader<'_> {
    fn read(&mut self) {
        if let Err(refusal) = scan::scan(self.text()) {
            let span = self.span(refusal.at, 0);
            self.report(refusal.kind, span, refusal.message);
            return;
        }
        let document = match KdlDocument::parse_v2(self.text()) {
            Ok(document) => document,
            Err(error) => {
                for diagnostic in &error.diagnostics {
                    self.syntax(diagnostic);
                }
                return;
            }
        };
        self.file_mut().parsed = true;
        self.document(document.nodes());
    }

    fn document(&mut self, nodes: &[KdlNode]) {
        if nodes.first().is_none_or(|n| n.name().value() != "facts") {
            let start = nodes.first().map_or(0, |n| n.name().span().offset());
            let span = self.span(start, 0);
            let message = "a fact file starts with `facts version=1 product=\"...\" rev=\"...\"`";
            self.report(ProblemKind::Missing, span, message);
        }
        let mut headers = 0;
        for node in nodes {
            match node.name().value() {
                "facts" => {
                    headers += 1;
                    self.header(node, headers == 1);
                }
                "group" => self.group(node),
                "table" => self.table(node),
                _ => self.unknown_node(node, "a fact file", &["facts", "group", "table"]),
            }
        }
    }

    fn header(&mut self, node: &KdlNode, first: bool) {
        let read = self.node(node, Some(&["version", "product", "rev"]));
        if !first {
            let message = "a file has one `facts` node";
            self.report(ProblemKind::Repeated, read.name_span, message);
            return;
        }
        self.no_arguments(&read);
        self.no_children(node);
        match read.prop("version") {
            Some(prop) => {
                if let Some((version, span)) = self.integer(prop)
                    && version != VERSION
                {
                    let message =
                        format!("version {version} is not known; this reads version {VERSION}");
                    self.report(ProblemKind::Unknown, span, message);
                }
            }
            None => self.report(
                ProblemKind::Missing,
                read.name_span,
                "`facts` needs `version`",
            ),
        }
        let product = self.required_text(&read, "product");
        let rev = self.required_text(&read, "rev");
        if let (Some(product), Some(rev)) = (product, rev) {
            self.file_mut().header = Some(Header {
                span: read.span,
                product,
                rev,
            });
        }
    }

    /// One of the parser's findings, at the place it is about.
    fn syntax(&mut self, diagnostic: &KdlDiagnostic) {
        let (start, len) = (diagnostic.span.offset(), diagnostic.span.len());
        let message = diagnostic.message.as_deref().unwrap_or("this is not KDL");
        // the parser reports an open block a second time, for the nodes in it
        if message.starts_with("Closing '}' was not found") {
            return;
        }
        // for a property's value the parser gives the span from an outer node up to where it failed
        if message == "Expected property value"
            && let Some(before) = self.text().get(..start + len)
            && let Some(equals) = before.rfind('=')
        {
            let at = before.len() - before[equals + 1..].trim_start().len();
            let span = self.span(at, before.len() - at);
            let message = "this is not a value; text that starts with a digit or a sign needs quotes, as \"22 V\"";
            self.report(ProblemKind::Syntax, span, message);
            return;
        }
        let mut message = message.to_owned();
        if let Some(help) = &diagnostic.help {
            message = format!("{message}. {help}");
        }
        let span = self.span(start, len);
        self.report(ProblemKind::Syntax, span, message);
    }

    /// Counts a fact or row; false when there are too many, which is reported once.
    fn count_fact(&mut self, node: &KdlNode) -> bool {
        *self.count += 1;
        if *self.count == FACTS_MAX + 1 {
            let span = self.span(node.name().span().offset(), node.name().span().len());
            let message = format!("more than {FACTS_MAX} facts and rows; the rest is not read");
            self.report(ProblemKind::Limit, span, message);
        }
        *self.count <= FACTS_MAX
    }

    /// Declares an id; one that exists already is a problem at its second place.
    fn declare(&mut self, id: String, span: Span, target: Option<(usize, Option<usize>)>) {
        if let Some(first) = self.set.ids.get(&id) {
            let there = self.set.problem(ProblemKind::Duplicate, first.span, "");
            let message = format!(
                "`{id}` is already declared at {}:{}:{}",
                there.path.display(),
                there.line,
                there.column
            );
            self.report(ProblemKind::Duplicate, span, message);
        } else {
            self.set.ids.insert(id, Declared { span, target });
        }
    }

    /// Where the next item will stand in the file.
    fn next_item(&self) -> usize {
        self.file().items.len()
    }

    fn push(&mut self, item: Item) {
        self.file_mut().items.push(item);
    }

    fn report(&mut self, kind: ProblemKind, span: Span, message: impl Into<String>) {
        let problem = self.file().problem(kind, span, message);
        self.problems.push(problem);
    }

    fn span(&self, start: usize, len: usize) -> Span {
        Span {
            file: self.index,
            start,
            end: start + len,
        }
    }

    fn text(&self) -> &str {
        &self.file().text
    }

    fn file(&self) -> &FactFile {
        &self.set.files[self.index.0]
    }

    fn file_mut(&mut self) -> &mut FactFile {
        &mut self.set.files[self.index.0]
    }
}
