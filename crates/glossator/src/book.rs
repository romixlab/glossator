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

/// The pages of a book in reading order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Book {
    pages: Vec<String>,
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
        (!pages.is_empty()).then_some(Self { pages })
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

    #[test]
    fn site_without_nav_is_no_book() {
        assert_eq!(book("[project]\nsite_name = \"x\"\n"), None);
    }
}
