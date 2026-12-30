//! A look at the raw text before the KDL parser: the parser calls itself for every block and nested comment, so
//! their depth is limited here, where a deep file costs no stack.

use super::NESTING_MAX;
use crate::ProblemKind;

/// Why the text is not given to the parser, and the byte it is about.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Refusal {
    pub(crate) kind: ProblemKind,
    pub(crate) at: usize,
    pub(crate) message: String,
}

/// Checks that blocks and comments nest at most [`NESTING_MAX`] deep and that strings and comments are closed.
pub(super) fn scan(text: &str) -> Result<(), Refusal> {
    let mut at = 0;
    let mut depth = 0_usize;
    while let Some(byte) = text.as_bytes().get(at) {
        let rest = &text[at..];
        at = match byte {
            b'{' => {
                depth += 1;
                if depth > NESTING_MAX {
                    return Err(too_deep(at, "blocks"));
                }
                at + 1
            }
            b'}' => {
                depth = depth.saturating_sub(1);
                at + 1
            }
            b'"' => at + quoted(rest).ok_or_else(|| not_closed(at, "string"))?,
            b'#' => at + raw(rest).ok_or_else(|| not_closed(at, "raw string"))?,
            b'/' if rest.starts_with("//") => at + rest.find('\n').unwrap_or(rest.len()),
            b'/' if rest.starts_with("/*") => at + comment(rest, at)?,
            _ => at + rest.chars().next().map_or(1, char::len_utf8),
        };
    }
    Ok(())
}

fn too_deep(at: usize, what: &str) -> Refusal {
    Refusal {
        kind: ProblemKind::Limit,
        at,
        message: format!("{what} are nested more than {NESTING_MAX} deep"),
    }
}

fn not_closed(at: usize, what: &str) -> Refusal {
    Refusal {
        kind: ProblemKind::Syntax,
        at,
        message: format!("this {what} is not closed"),
    }
}

/// Length of the quoted string `rest` starts with; `None` when it does not end.
pub(crate) fn quoted(rest: &str) -> Option<usize> {
    let long = rest.starts_with("\"\"\"");
    let quote = if long { "\"\"\"" } else { "\"" };
    let mut at = quote.len();
    loop {
        let tail = rest.get(at..)?;
        if tail.starts_with(quote) {
            return Some(at + quote.len());
        }
        let mut chars = tail.chars();
        at += match chars.next()? {
            // an escaped line break takes the white space around it along
            '\\' => {
                let space = chars.as_str().len() - chars.as_str().trim_start().len();
                1 + if space > 0 {
                    space
                } else {
                    chars.next()?.len_utf8()
                }
            }
            '\n' if !long => return None,
            other => other.len_utf8(),
        };
    }
}

/// Length of what the `#` at the start of `rest` begins: a raw string, or only the marks of a keyword.
pub(crate) fn raw(rest: &str) -> Option<usize> {
    let marks = rest.len() - rest.trim_start_matches('#').len();
    let body = &rest[marks..];
    let quote = if body.starts_with("\"\"\"") {
        "\"\"\""
    } else if body.starts_with('"') {
        "\""
    } else {
        return Some(marks);
    };
    let inner = &body[quote.len()..];
    let end = inner.find(&format!("{quote}{}", &rest[..marks]))?;
    if quote.len() == 1 && inner[..end].contains('\n') {
        return None;
    }
    Some(marks + quote.len() + end + quote.len() + marks)
}

/// Length of the block comment `rest` starts with; `start` is its place in the file.
pub(crate) fn comment(rest: &str, start: usize) -> Result<usize, Refusal> {
    let mut depth = 0_usize;
    let mut at = 0;
    while let Some(next) = rest[at..].find(['/', '*']) {
        at += next;
        if rest[at..].starts_with("/*") {
            depth += 1;
            if depth > NESTING_MAX {
                return Err(too_deep(start + at, "comments"));
            }
            at += 2;
        } else if rest[at..].starts_with("*/") {
            depth -= 1;
            at += 2;
            if depth == 0 {
                return Ok(at);
            }
        } else {
            at += 1;
        }
    }
    Err(not_closed(start, "comment"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn braces_in_strings_and_comments_do_not_count() {
        let deep = "{".repeat(NESTING_MAX + 1);
        for text in [
            format!("a \"{deep}\""),
            format!("a \"\\\"{deep}\""),
            format!("a \"\"\"\n\"{deep}\n\"\"\""),
            format!("a #\"\"{deep}\"#"),
            format!("a ##\"\"#{deep}\"##"),
            format!("a // {deep}\n"),
            format!("a /* /* {deep} */ {deep} */"),
            format!("a #true \"\" \"{deep}\""),
        ] {
            assert_eq!(scan(&text), Ok(()), "{text}");
        }
    }

    #[test]
    fn depth_is_limited_at_the_first_brace_over_it() {
        assert_eq!(scan(&"a {".repeat(NESTING_MAX)), Ok(()));
        let refusal = scan(&"a {".repeat(NESTING_MAX + 1)).unwrap_err();
        assert_eq!(refusal.kind, ProblemKind::Limit);
        assert_eq!(refusal.at, 3 * NESTING_MAX + 2);
        let refusal = scan(&"/*".repeat(NESTING_MAX + 1)).unwrap_err();
        assert_eq!(refusal.kind, ProblemKind::Limit);
        assert_eq!(refusal.at, 2 * NESTING_MAX);
    }

    #[test]
    fn what_is_not_closed_is_refused_where_it_opens() {
        for text in [
            "a \"b\nc\"",
            "a \"b",
            "a #\"b\"",
            "a /* /* */",
            "a \"\"\"\nb\"",
            "a \"\\",
        ] {
            let refusal = scan(text).unwrap_err();
            assert_eq!(
                (refusal.kind, refusal.at),
                (ProblemKind::Syntax, 2),
                "{text}"
            );
        }
    }
}
