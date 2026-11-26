//! A book's reading order: the pages of a Zensical site's `nav`, as its Previous and Next buttons step through them.
//!
//! Zensical reads `nav` from `[project]` in `zensical.toml` at the repository root. Each entry is a page path
//! relative to the docs folder, or a table naming a section with its own list, or a title with a page. The book
//! is that tree read depth first; section titles and outside links are not pages.

use toml::Value;

use crate::Error;
use crate::config::Config;
use crate::marks::FileMarks;
use crate::repo::Repo;
use crate::{comment, stamp};

/// File at the repository root that holds the site's settings.
const SITE_FILE: &str = "zensical.toml";

/// Docs folder when `docs_dir` is not set: Zensical's default.
const DOCS_DIR_DEFAULT: &str = "docs";

/// Address of `zensical serve` when `dev_addr` is not set: Zensical's default.
const DEV_ADDR_DEFAULT: &str = "localhost:8000";

/// How long a check for the local preview waits for it to answer.
const PREVIEW_CONNECT_MAX: std::time::Duration = std::time::Duration::from_millis(200);

/// The pages of a book in reading order, and where the site shows them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Book {
    pages: Vec<String>,
    docs: String,
    site_url: Option<String>,
    dev_addr: String,
    directory_urls: bool,
}

/// Where a page is shown: on the local preview and on the published site.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct PageUrls {
    /// On `zensical serve`.
    pub local: String,
    /// On the published site; `None` without `site_url`.
    pub site: Option<String>,
    /// Whether the local preview answers now.
    pub served: bool,
}

impl Book {
    /// The book of `repo`, from `zensical.toml` at its root.
    ///
    /// # Errors
    ///
    /// [`Error::Book`] when the repository has no such file or its `nav` lists no pages, [`Error::Io`] when the
    /// file cannot be read, [`Error::Config`] when it does not parse.
    pub fn load(repo: &Repo) -> Result<Self, Error> {
        let path = repo.root().join(SITE_FILE);
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(Error::Book(format!(
                    "no book here: {SITE_FILE} is missing at the repository root"
                )));
            }
            Err(e) => return Err(Error::Io { path, source: e }),
        };
        let site: Value = toml::from_str(&text).map_err(|source| Error::Config { path, source })?;
        Self::from_site(&site)
            .ok_or_else(|| Error::Book(format!("no book here: {SITE_FILE} has no nav with pages")))
    }

    /// The book of a parsed site file.
    fn from_site(site: &Value) -> Option<Self> {
        let project = site.get("project").unwrap_or(site);
        let docs = project
            .get("docs_dir")
            .and_then(Value::as_str)
            .unwrap_or(DOCS_DIR_DEFAULT)
            .trim_end_matches('/');
        let mut pages = Vec::new();
        flatten(project.get("nav")?, &mut pages);
        let pages: Vec<String> = pages.into_iter().map(|p| format!("{docs}/{p}")).collect();
        let text = |key: &str| project.get(key).and_then(Value::as_str);
        (!pages.is_empty()).then(|| Self {
            pages,
            docs: docs.to_owned(),
            site_url: text("site_url").map(|u| format!("{}/", u.trim_end_matches('/'))),
            dev_addr: text("dev_addr").unwrap_or(DEV_ADDR_DEFAULT).to_owned(),
            directory_urls: project
                .get("use_directory_urls")
                .and_then(Value::as_bool)
                .unwrap_or(true),
        })
    }

    /// Page `rel` (relative to the repository root) relative to the docs folder, as the site knows it.
    pub(crate) fn site_relative<'a>(&self, rel: &'a str) -> &'a str {
        rel.strip_prefix(&self.docs)
            .and_then(|r| r.strip_prefix('/'))
            .unwrap_or(rel)
    }

    /// Pages in reading order, relative to the repository root.
    #[must_use]
    pub fn pages(&self) -> &[String] {
        &self.pages
    }

    fn position(&self, rel: &str) -> Result<usize, Error> {
        self.pages.iter().position(|p| p == rel).ok_or_else(|| {
            Error::Book(format!("{rel} is not a page of the book ({SITE_FILE} nav)"))
        })
    }

    /// The page after `rel`, as the site's Next button.
    ///
    /// # Errors
    ///
    /// [`Error::Book`] on the last page and for a file outside the book.
    pub fn next(&self, rel: &str) -> Result<&str, Error> {
        let i = self.position(rel)?;
        self.pages
            .get(i + 1)
            .map(String::as_str)
            .ok_or_else(|| Error::Book(format!("{rel} is the last page")))
    }

    /// The page before `rel`, as the site's Previous button.
    ///
    /// # Errors
    ///
    /// [`Error::Book`] on the first page and for a file outside the book.
    pub fn prev(&self, rel: &str) -> Result<&str, Error> {
        let i = self.position(rel)?;
        i.checked_sub(1)
            .and_then(|i| self.pages.get(i))
            .map(String::as_str)
            .ok_or_else(|| Error::Book(format!("{rel} is the first page")))
    }

    /// The first page after `rel` in reading order, going round to the start, with lines unread or stale; from the
    /// first page when `rel` is outside the book.
    ///
    /// # Errors
    ///
    /// [`Error::Book`] when every page is read; the errors of reading the pages, stamps and comments.
    pub fn next_unread(&self, repo: &Repo, config: &Config, rel: &str) -> Result<&str, Error> {
        let start = self.position(rel).map_or(0, |i| i + 1);
        let trust = stamp::trust(repo)?;
        let comments = comment::all(repo, config)?;
        let n = self.pages.len();
        for page in (0..n).map(|k| &self.pages[(start + k) % n]) {
            let Ok(text) = repo.read_lines(page) else {
                continue;
            };
            let marks =
                FileMarks::compute(page, &text, &stamp::load(repo, page)?, &trust, &comments)?;
            if marks.summary.unread + marks.summary.stale > 0 {
                return Ok(page);
            }
        }
        Err(Error::Book("every page of the book is read".to_owned()))
    }
}

impl Book {
    /// The path of page `rel` on the site, after its root: `tracks/` for `docs/tracks.md`, empty for the index.
    fn site_path(&self, rel: &str) -> Result<String, Error> {
        let name = rel
            .strip_prefix(&format!("{}/", self.docs))
            .and_then(|r| r.strip_suffix(".md"))
            .ok_or_else(|| {
                Error::Book(format!(
                    "{rel} is not a page of the site: not a .md under {}/",
                    self.docs
                ))
            })?;
        Ok(if !self.directory_urls {
            format!("{name}.html")
        } else if name == "index" {
            String::new()
        } else if let Some(dir) = name.strip_suffix("/index") {
            format!("{dir}/")
        } else {
            format!("{name}/")
        })
    }

    /// Where page `rel` is shown, at the heading above line `line` (1-based) of `text` when there is one.
    ///
    /// # Errors
    ///
    /// [`Error::Book`] for a file that is not a Markdown page under the docs folder.
    pub fn urls(&self, rel: &str, text: &[String], line: Option<usize>) -> Result<PageUrls, Error> {
        let path = self.site_path(rel)?;
        let fragment = line
            .and_then(|l| heading_id(text, l))
            .map(|id| format!("#{id}"))
            .unwrap_or_default();
        Ok(PageUrls {
            local: format!("http://{}/{path}{fragment}", self.dev_addr),
            site: self
                .site_url
                .as_ref()
                .map(|u| format!("{u}{path}{fragment}")),
            served: self.served(),
        })
    }

    /// Whether something answers on the local preview's address.
    fn served(&self) -> bool {
        use std::net::ToSocketAddrs;
        self.dev_addr.to_socket_addrs().is_ok_and(|mut addrs| {
            addrs.any(|a| std::net::TcpStream::connect_timeout(&a, PREVIEW_CONNECT_MAX).is_ok())
        })
    }
}

/// A heading of a page as the site renders it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Heading {
    /// 1-based line.
    pub(crate) line: usize,
    /// 1 for the page title, up to 6.
    pub(crate) level: usize,
    /// The id the site gives it: an explicit `{#id}`, else as Python-Markdown's `toc` makes it.
    pub(crate) id: String,
}

/// The ATX headings of a page, outside fenced code.
pub(crate) fn headings<S: AsRef<str>>(text: &[S]) -> Vec<Heading> {
    let mut fence: Option<&str> = None;
    let mut out: Vec<Heading> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for (i, l) in text.iter().enumerate() {
        let t = l.as_ref().trim_start();
        if let Some(f) = fence {
            if t.starts_with(f) {
                fence = None;
            }
            continue;
        }
        if t.starts_with("```") || t.starts_with("~~~") {
            fence = Some(&t[..3]);
            continue;
        }
        let level = t.bytes().take_while(|b| *b == b'#').count();
        let Some(title) = t
            .get(level..)
            .filter(|r| (1..=6).contains(&level) && r.starts_with(' '))
        else {
            continue;
        };
        let title = title.trim().trim_end_matches('#').trim();
        let id = match title.rsplit_once("{#") {
            Some((_, rest)) if rest.ends_with('}') => rest.trim_end_matches('}').to_owned(),
            _ => slug(title),
        };
        let n = seen.iter().filter(|s| **s == id).count();
        seen.push(id.clone());
        let id = if n == 0 { id } else { format!("{id}_{n}") };
        out.push(Heading {
            line: i + 1,
            level,
            id,
        });
    }
    out
}

/// The id of the nearest heading at or above line `line` (1-based), below the page title.
fn heading_id(text: &[String], line: usize) -> Option<String> {
    headings(text)
        .into_iter()
        .take_while(|h| h.line <= line)
        .last()
        .filter(|h| h.level > 1)
        .map(|h| h.id)
}

/// Python-Markdown's default heading slug of `title`'s text: ASCII word characters, lower case, runs of spaces and
/// dashes as one dash. Inline marks (code, emphasis, links) count by their text; other characters are dropped.
fn slug(title: &str) -> String {
    let mut text = String::new();
    let mut chars = title.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '`' | '*' | '[' => {}
            ']' if chars.peek() == Some(&'(') => {
                chars.by_ref().find(|c| *c == ')');
            }
            _ => text.push(c),
        }
    }
    let kept: String = text
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ' ' | '\t'))
        .collect();
    let mut out = String::new();
    for c in kept.trim().to_ascii_lowercase().chars() {
        if c == '-' || c.is_whitespace() {
            if !out.ends_with('-') {
                out.push('-');
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Appends the pages of a `nav` value depth first: a path, a list, or a table of titles to paths or lists.
fn flatten(nav: &Value, out: &mut Vec<String>) {
    match nav {
        Value::String(p) if !p.contains("://") => out.push(p.clone()),
        Value::Array(items) => items.iter().for_each(|i| flatten(i, out)),
        Value::Table(t) => t.values().for_each(|v| flatten(v, out)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn book(site: &str) -> Option<Book> {
        Book::from_site(&toml::from_str(site).unwrap())
    }

    const SITE: &str = r#"
[project]
site_name = "x"
nav = [
    { "Intro" = ["index.md", "levels.md"] },
    { "Basic" = [
        "basic/index.md",
        { "Writing" = ["writing.md", { "Files" = "files.md" }] },
    ] },
    { "Source" = "https://example.org/repo" },
    "last.md",
]
"#;

    #[test]
    fn nav_is_read_depth_first_without_sections_or_links() {
        let b = book(SITE).unwrap();
        assert_eq!(
            b.pages(),
            [
                "docs/index.md",
                "docs/levels.md",
                "docs/basic/index.md",
                "docs/writing.md",
                "docs/files.md",
                "docs/last.md"
            ]
        );
    }

    #[test]
    fn next_and_prev_step_across_sections() {
        let b = book(SITE).unwrap();
        assert_eq!(b.next("docs/levels.md").unwrap(), "docs/basic/index.md");
        assert_eq!(b.prev("docs/basic/index.md").unwrap(), "docs/levels.md");
        assert_eq!(
            b.prev("docs/index.md").unwrap_err().to_string(),
            "docs/index.md is the first page"
        );
        assert_eq!(
            b.next("docs/last.md").unwrap_err().to_string(),
            "docs/last.md is the last page"
        );
        assert!(
            b.next("README.md")
                .unwrap_err()
                .to_string()
                .contains("not a page of the book")
        );
    }

    #[test]
    fn docs_dir_is_honoured() {
        let b = book("[project]\ndocs_dir = \"book/\"\nnav = [\"a.md\"]\n").unwrap();
        assert_eq!(b.pages(), ["book/a.md"]);
    }

    fn lines(text: &str) -> Vec<String> {
        text.lines().map(str::to_owned).collect()
    }

    #[test]
    fn pages_map_to_directory_urls_on_both_sites() {
        let b = book("[project]\nsite_url = \"https://t.example\"\nnav = [\"index.md\", \"basic/index.md\", \"tracks.md\"]\n").unwrap();
        let u = b.urls("docs/basic/index.md", &[], None).unwrap();
        assert_eq!(u.local, "http://localhost:8000/basic/");
        assert_eq!(u.site.as_deref(), Some("https://t.example/basic/"));
        assert_eq!(
            b.urls("docs/index.md", &[], None).unwrap().local,
            "http://localhost:8000/"
        );
        assert_eq!(
            b.urls("docs/tracks.md", &[], None).unwrap().local,
            "http://localhost:8000/tracks/"
        );
        assert!(b.urls("README.md", &[], None).is_err());
        let flat = book("[project]\nuse_directory_urls = false\nnav = [\"a.md\"]\n").unwrap();
        assert_eq!(flat.urls("docs/a.md", &[], None).unwrap().site, None);
        assert_eq!(
            flat.urls("docs/a.md", &[], None).unwrap().local,
            "http://localhost:8000/a.html"
        );
    }

    #[test]
    fn heading_above_the_line_gives_the_fragment() {
        let text = lines(
            "# Title\n\nintro\n## The `reader` and [links](x.md)!\ntext\n```\n## not a heading\n```\n### 2.1 Writing {#durable}\nmore\n## Again\n## Again\n",
        );
        assert_eq!(
            heading_id(&text, 3),
            None,
            "under the page title: the top of the page"
        );
        assert_eq!(
            heading_id(&text, 7).as_deref(),
            Some("the-reader-and-links"),
            "fenced code is no heading"
        );
        assert_eq!(heading_id(&text, 10).as_deref(), Some("durable"));
        assert_eq!(
            heading_id(&text, 12).as_deref(),
            Some("again_1"),
            "a repeated id gets a number"
        );
    }

    #[test]
    fn site_without_nav_is_no_book() {
        assert_eq!(book("[project]\nsite_name = \"x\"\n"), None);
    }
}
