//! Anchors: a line range remembered by hashes, found again after the file around it changed.
//!
//! An anchor keeps no text. It holds a SHA-256 of the range and a short hash per line of the range and of a few
//! lines around it. To find the range in a newer version of the file, the stored line hashes are diffed against
//! the file's line hashes (patience diff), the way `diff` aligns two versions of a file. Lines that still match
//! are the range as it was; lines inside it that do not are new or changed since. Where its first or last line is
//! gone, the nearest line around the range that is still there shows how far it reaches.

use std::ops::Range;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use similar::{Algorithm, DiffOp, capture_diff_slices};

use crate::Error;

/// Hex digits of one short line hash: the first 4 bytes of the line's SHA-256.
const LINE_HASH_HEX: usize = 8;

/// Matched lines further apart than this belong to different places in the file; the place holding most of the
/// range wins. Larger than a typical edit inside a reviewed range, smaller than the distance to an unrelated
/// line that merely looks the same (a lone `}` or blank line elsewhere).
const CLUSTER_GAP_LINES_MAX: usize = 24;

/// A line range remembered by hashes of its lines and of a few lines around it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Anchor {
    /// First line of the range when the anchor was taken, 1-based.
    pub line: usize,
    /// SHA-256 of the range's normalised lines joined by `\n`, hex.
    pub hash: String,
    /// Short hash of each line of the range, 8 hex digits per line.
    pub lines: String,
    /// Short hashes of the lines just above the range.
    pub before: String,
    /// Short hashes of the lines just below the range.
    pub after: String,
}

/// Where an anchored range is in the current version of a file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Location {
    /// Current lines (1-based) that still hold the anchored text.
    pub kept: Vec<usize>,
    /// Current lines (1-based) inside the range's span that are new or changed since the anchor was taken.
    pub changed: Vec<usize>,
    /// First and last current line of the range; `None` when none of its lines are left and the lines around it do
    /// not show where it was.
    pub span: Option<(usize, usize)>,
    /// Anchored lines not found any more.
    pub lost: usize,
}

impl Location {
    /// Whether the range is all there, unchanged (it may have moved).
    #[must_use]
    pub fn intact(&self) -> bool {
        self.span.is_some() && self.lost == 0 && self.changed.is_empty()
    }
}

/// The text of a line as hashed: without trailing whitespace or `\r`.
fn normalise(line: &str) -> &str {
    line.trim_end()
}

/// Short hash of one line.
#[must_use]
fn line_hash(line: &str) -> u32 {
    let digest = Sha256::digest(normalise(line).as_bytes());
    u32::from_be_bytes([digest[0], digest[1], digest[2], digest[3]])
}

/// Short hashes of every line of a text.
#[must_use]
pub fn line_hashes<S: AsRef<str>>(lines: &[S]) -> Vec<u32> {
    lines.iter().map(|l| line_hash(l.as_ref())).collect()
}

fn range_hash<S: AsRef<str>>(lines: &[S]) -> String {
    let mut hasher = Sha256::new();
    for (i, line) in lines.iter().enumerate() {
        if i > 0 {
            hasher.update(b"\n");
        }
        hasher.update(normalise(line.as_ref()).as_bytes());
    }
    hex(&hasher.finalize())
}

pub(crate) fn hex(data: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(data.len() * 2);
    for b in data {
        s.push(char::from(DIGITS[usize::from(b >> 4)]));
        s.push(char::from(DIGITS[usize::from(b & 0x0f)]));
    }
    s
}

fn encode(hashes: &[u32]) -> String {
    hex(&hashes
        .iter()
        .flat_map(|h| h.to_be_bytes())
        .collect::<Vec<u8>>())
}

fn decode(s: &str) -> Result<Vec<u32>, Error> {
    if !s.len().is_multiple_of(LINE_HASH_HEX) {
        return Err(Error::Anchor(format!(
            "line hashes of length {} are not whole",
            s.len()
        )));
    }
    (0..s.len())
        .step_by(LINE_HASH_HEX)
        .map(|i| {
            let part = s
                .get(i..i + LINE_HASH_HEX)
                .ok_or_else(|| Error::Anchor("line hashes are not ASCII".to_owned()))?;
            u32::from_str_radix(part, 16)
                .map_err(|e| Error::Anchor(format!("line hash {part:?}: {e}")))
        })
        .collect()
}

impl Anchor {
    /// Anchors lines `first..=last` (1-based) of `text`, with up to `context` lines on each side.
    ///
    /// # Errors
    ///
    /// [`Error::Range`] when the range is empty or outside the text.
    pub fn take<S: AsRef<str>>(
        text: &[S],
        first: usize,
        last: usize,
        context: usize,
    ) -> Result<Self, Error> {
        if first == 0 || last < first || last > text.len() {
            return Err(Error::Range {
                first,
                last,
                len: text.len(),
            });
        }
        let (start, end) = (first - 1, last);
        let hashes = line_hashes(text);
        Ok(Self {
            line: first,
            hash: range_hash(&text[start..end]),
            lines: encode(&hashes[start..end]),
            before: encode(&hashes[start.saturating_sub(context)..start]),
            after: encode(&hashes[end..(end + context).min(text.len())]),
        })
    }

    /// Number of lines in the anchored range.
    #[must_use]
    pub fn len(&self) -> usize {
        self.lines.len() / LINE_HASH_HEX
    }

    /// Whether the anchored range has no lines; never true for an anchor made by [`Anchor::take`].
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// Finds the range in the current version of a file, given the short hash of each of its lines.
    ///
    /// # Errors
    ///
    /// [`Error::Anchor`] when the stored hashes are malformed.
    pub fn locate(&self, current: &[u32]) -> Result<Location, Error> {
        let range = decode(&self.lines)?;
        let before = decode(&self.before)?;
        let after = decode(&self.after)?;
        if range.is_empty() {
            return Err(Error::Anchor("an anchor without lines".to_owned()));
        }
        if self.line == 0 {
            return Err(Error::Anchor(
                "an anchor at line 0; lines count from 1".to_owned(),
            ));
        }
        if let Some(at) = self.exact(&range, &before, &after, current) {
            return Ok(Location {
                kept: (at + 1..=at + range.len()).collect(),
                changed: Vec::new(),
                span: Some((at + 1, at + range.len())),
                lost: 0,
            });
        }
        Ok(self.diffed(&range, &before, &after, current))
    }

    /// The 0-based start of an unchanged copy of the range: the copy with most matching context, then the one
    /// nearest to where the range was.
    fn exact(
        &self,
        range: &[u32],
        before: &[u32],
        after: &[u32],
        current: &[u32],
    ) -> Option<usize> {
        let context_score = |at: usize| {
            let above = before
                .iter()
                .rev()
                .zip(current[..at].iter().rev())
                .take_while(|(a, b)| a == b)
                .count();
            let below = after
                .iter()
                .zip(&current[at + range.len()..])
                .take_while(|(a, b)| a == b)
                .count();
            above + below
        };
        current
            .windows(range.len())
            .enumerate()
            .filter(|(_, w)| *w == range)
            .map(|(at, _)| at)
            .max_by_key(|&at| {
                (
                    context_score(at),
                    std::cmp::Reverse(at.abs_diff(self.line - 1)),
                )
            })
    }

    fn diffed(&self, range: &[u32], before: &[u32], after: &[u32], current: &[u32]) -> Location {
        let old: Vec<u32> = before.iter().chain(range).chain(after).copied().collect();
        let in_range = before.len()..before.len() + range.len();
        // Current 0-based line of each old line still found, and those of the range alone.
        let mut found: Vec<Option<usize>> = vec![None; old.len()];
        let mut matched: Vec<usize> = Vec::new();
        for op in capture_diff_slices(Algorithm::Patience, &old, current) {
            if let DiffOp::Equal {
                old_index,
                new_index,
                len,
            } = op
            {
                for k in 0..len {
                    found[old_index + k] = Some(new_index + k);
                    if in_range.contains(&(old_index + k)) {
                        matched.push(new_index + k);
                    }
                }
            }
        }
        let (from, until) = self.neighbours(&found, &in_range, current.len());
        let Some(cluster) = largest_cluster(&matched) else {
            return replaced(range.len(), from, until);
        };
        let (mut first, mut last) = (cluster[0], cluster[cluster.len() - 1]);
        // An edge line that is gone was edited: the lines up to where the range began or ended stand in its place.
        if found[in_range.start] != Some(first)
            && let Some(from) = from
            && from < first
            && first - from <= CLUSTER_GAP_LINES_MAX
        {
            first = from;
        }
        if found[in_range.end - 1] != Some(last)
            && let Some(until) = until
            && until > last + 1
            && until - last - 1 <= CLUSTER_GAP_LINES_MAX
        {
            last = until - 1;
        }
        let changed = (first..=last)
            .filter(|l| cluster.binary_search(l).is_err())
            .map(|l| l + 1)
            .collect();
        Location {
            kept: cluster.iter().map(|l| l + 1).collect(),
            changed,
            span: Some((first + 1, last + 1)),
            lost: range.len() - cluster.len(),
        }
    }

    /// Where the range begins and ends (0-based, the end excluded) by the nearest line above and below it that is
    /// still there. Lines between that one and the range were edited too and count as one line each. The file's edge
    /// stands in for a line where the kept context reaches it. `None` where nothing is left to go by.
    fn neighbours(
        &self,
        found: &[Option<usize>],
        in_range: &Range<usize>,
        current_len: usize,
    ) -> (Option<usize>, Option<usize>) {
        let (above, below) = (&found[..in_range.start], &found[in_range.end..]);
        let from = above
            .iter()
            .rev()
            .enumerate()
            .find_map(|(edited, line)| line.map(|line| line + 1 + edited))
            .or_else(|| (self.line - 1 == above.len()).then_some(above.len()));
        // Fewer lines kept below than above: the file ended there. A range that starts the file and has no line below
        // is taken for the whole file; an anchor without context looks the same.
        let ended = below.len() < above.len() || (self.line == 1 && below.is_empty());
        let until = below
            .iter()
            .enumerate()
            .find_map(|(edited, line)| line.map(|line| line.saturating_sub(edited)))
            .or_else(|| ended.then(|| current_len.saturating_sub(below.len())));
        (from, until)
    }
}

/// A range of which no line is left: what stands between its two neighbours replaced it.
fn replaced(len: usize, from: Option<usize>, until: Option<usize>) -> Location {
    let span = match (from, until) {
        (Some(from), Some(until))
            if from < until && until - from <= len + CLUSTER_GAP_LINES_MAX =>
        {
            Some((from + 1, until))
        }
        _ => None,
    };
    Location {
        changed: span.map_or_else(Vec::new, |(first, last)| (first..=last).collect()),
        span,
        lost: len,
        ..Location::default()
    }
}

/// The run of ascending line numbers with no gap over [`CLUSTER_GAP_LINES_MAX`] that holds the most lines.
fn largest_cluster(lines: &[usize]) -> Option<&[usize]> {
    lines
        .chunk_by(|a, b| b - a <= CLUSTER_GAP_LINES_MAX)
        .max_by_key(|c| c.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: &str) -> Vec<&str> {
        s.lines().collect()
    }

    fn file(n: usize) -> Vec<String> {
        (1..=n).map(|i| format!("line {i}")).collect()
    }

    #[test]
    fn unchanged_range_is_intact_where_it_was() {
        let f = file(50);
        let a = Anchor::take(&f, 10, 14, 3).unwrap();
        let loc = a.locate(&line_hashes(&f)).unwrap();
        assert!(loc.intact());
        assert_eq!(loc.span, Some((10, 14)));
    }

    #[test]
    fn range_follows_lines_inserted_above() {
        let f = file(50);
        let a = Anchor::take(&f, 10, 14, 3).unwrap();
        let mut g = f.clone();
        for i in 0..7 {
            g.insert(2, format!("new {i}"));
        }
        let loc = a.locate(&line_hashes(&g)).unwrap();
        assert!(loc.intact());
        assert_eq!(loc.span, Some((17, 21)));
    }

    #[test]
    fn trailing_whitespace_does_not_change_the_hash() {
        let f = text("a\nb\nc");
        let g = text("a  \nb\r\nc\t");
        let a = Anchor::take(&f, 1, 3, 0).unwrap();
        let b = Anchor::take(&g, 1, 3, 0).unwrap();
        assert_eq!(a.hash, b.hash);
        assert!(a.locate(&line_hashes(&g)).unwrap().intact());
    }

    #[test]
    fn edited_line_inside_is_changed_and_the_rest_kept() {
        let f = file(50);
        let a = Anchor::take(&f, 10, 14, 3).unwrap();
        let mut g = f.clone();
        g[11] = "edited".to_owned();
        g.insert(0, "top".to_owned());
        let loc = a.locate(&line_hashes(&g)).unwrap();
        assert!(!loc.intact());
        assert_eq!(loc.span, Some((11, 15)));
        assert_eq!(loc.kept, vec![11, 12, 14, 15]);
        assert_eq!(loc.changed, vec![13]);
        assert_eq!(loc.lost, 1);
    }

    /// The location of lines 10 to 14 of a 50 line file after `edit`.
    fn located(edit: impl FnOnce(&mut Vec<String>)) -> Location {
        let f = file(50);
        let a = Anchor::take(&f, 10, 14, 3).unwrap();
        let mut g = f;
        edit(&mut g);
        a.locate(&line_hashes(&g)).unwrap()
    }

    #[test]
    fn edited_first_and_last_lines_are_changed() {
        let loc = located(|g| g[9] = "edited".to_owned());
        assert_eq!(loc.span, Some((10, 14)));
        assert_eq!(loc.changed, vec![10]);
        let loc = located(|g| g[13] = "edited".to_owned());
        assert_eq!(loc.span, Some((10, 14)));
        assert_eq!(loc.changed, vec![14]);
        assert_eq!(loc.lost, 1);
    }

    #[test]
    fn a_line_beside_an_edited_range_stays_outside() {
        let loc = located(|g| g.insert(9, "new above".to_owned()));
        assert!(loc.intact());
        let loc = located(|g| {
            g[11] = "edited".to_owned();
            g.insert(9, "new above".to_owned());
        });
        assert_eq!(loc.span, Some((11, 15)));
        assert_eq!(loc.changed, vec![13]);
    }

    #[test]
    fn deleted_edge_lines_are_lost_and_change_nothing() {
        let loc = located(|g| {
            g.remove(9);
        });
        assert_eq!(loc.span, Some((10, 13)));
        assert_eq!(loc.changed, Vec::<usize>::new());
        assert_eq!(loc.lost, 1);
    }

    #[test]
    fn a_range_replaced_whole_is_changed_between_its_neighbours() {
        let f = file(50);
        let a = Anchor::take(&f, 10, 10, 3).unwrap();
        let mut g = f;
        g[9] = "edited".to_owned();
        g.insert(0, "top".to_owned());
        let loc = a.locate(&line_hashes(&g)).unwrap();
        assert_eq!(loc.span, Some((11, 11)));
        assert_eq!(loc.changed, vec![11]);
        assert_eq!(loc.kept, Vec::<usize>::new());
        assert_eq!(loc.lost, 1);
    }

    #[test]
    fn edited_edges_of_the_file_are_changed() {
        let f = file(5);
        for (line, other) in [(1, 4), (5, 2)] {
            let a = Anchor::take(&f, line.min(other), line.max(other), 3).unwrap();
            let mut g = f.clone();
            g[line - 1] = "edited".to_owned();
            assert_eq!(a.locate(&line_hashes(&g)).unwrap().changed, vec![line]);
        }
    }

    #[test]
    fn an_edge_edited_together_with_its_neighbour_is_changed() {
        for (edited, changed) in [(8..=9, 10), (13..=14, 14), (7..=9, 10), (13..=15, 14)] {
            let loc = located(|g| g[edited].fill("edited".to_owned()));
            assert_eq!(loc.span, Some((10, 14)));
            assert_eq!(loc.changed, vec![changed]);
        }
        // one line, and both lines beside it
        let f = file(50);
        let a = Anchor::take(&f, 10, 10, 3).unwrap();
        let mut g = f;
        g[8..=10].fill("edited".to_owned());
        let loc = a.locate(&line_hashes(&g)).unwrap();
        assert_eq!(loc.span, Some((10, 10)));
        assert_eq!(loc.changed, vec![10]);
    }

    #[test]
    fn an_edge_edited_together_with_the_edge_of_the_file_is_changed() {
        let f = file(5);
        for (first, last, edited, changed) in [(2, 4, 0..=1, 2), (3, 4, 3..=4, 4)] {
            let a = Anchor::take(&f, first, last, 3).unwrap();
            let mut g = f.clone();
            g[edited].fill("edited".to_owned());
            let loc = a.locate(&line_hashes(&g)).unwrap();
            assert_eq!(loc.span, Some((first, last)));
            assert_eq!(loc.changed, vec![changed]);
        }
    }

    #[test]
    fn edited_edges_of_a_file_read_whole_are_changed() {
        for (len, line) in [(5, 1), (5, 5), (1, 1)] {
            let f = file(len);
            let a = Anchor::take(&f, 1, len, 3).unwrap();
            let mut g = f;
            g[line - 1] = "edited".to_owned();
            let loc = a.locate(&line_hashes(&g)).unwrap();
            assert_eq!(loc.span, Some((1, len)));
            assert_eq!(loc.changed, vec![line]);
        }
    }

    #[test]
    fn lines_inserted_inside_are_changed() {
        let f = file(30);
        let a = Anchor::take(&f, 5, 8, 2).unwrap();
        let mut g = f.clone();
        g.insert(6, "inserted".to_owned());
        let loc = a.locate(&line_hashes(&g)).unwrap();
        assert_eq!(loc.span, Some((5, 9)));
        assert_eq!(loc.changed, vec![7]);
        assert_eq!(loc.lost, 0);
    }

    #[test]
    fn deleted_range_is_lost() {
        let f = file(30);
        let a = Anchor::take(&f, 5, 8, 2).unwrap();
        let g: Vec<String> = f
            .iter()
            .enumerate()
            .filter(|(i, _)| !(4..8).contains(i))
            .map(|(_, l)| l.clone())
            .collect();
        let loc = a.locate(&line_hashes(&g)).unwrap();
        assert_eq!(loc.span, None);
        assert_eq!(loc.lost, 4);
    }

    #[test]
    fn range_moved_far_down_is_found() {
        let f = file(200);
        let a = Anchor::take(&f, 20, 25, 3).unwrap();
        let block: Vec<String> = f[19..25].to_vec();
        let mut g: Vec<String> = f[..19].iter().chain(&f[25..]).cloned().collect();
        for (k, l) in block.into_iter().enumerate() {
            g.insert(150 + k, l);
        }
        let loc = a.locate(&line_hashes(&g)).unwrap();
        assert!(loc.intact());
        assert_eq!(loc.span, Some((151, 156)));
    }

    #[test]
    fn duplicate_block_is_told_apart_by_its_context() {
        let f = text("fn a() {\n    x();\n}\nfn b() {\n    x();\n}");
        let a = Anchor::take(&f, 5, 5, 2).unwrap();
        let mut g = f.clone();
        g.insert(0, "// header");
        let loc = a.locate(&line_hashes(&g)).unwrap();
        assert_eq!(loc.span, Some((6, 6)));
    }

    #[test]
    fn lone_common_line_far_away_is_not_taken_for_the_range() {
        let mut f = file(100);
        f[49] = "}".to_owned();
        f[50] = "end".to_owned();
        let a = Anchor::take(&f, 50, 51, 2).unwrap();
        // The range's own text changes; a lone `}` stays far below.
        let mut g = f.clone();
        g[49] = "changed".to_owned();
        g[50] = "changed too".to_owned();
        g[95] = "}".to_owned();
        let loc = a.locate(&line_hashes(&g)).unwrap();
        assert!(loc.kept.iter().all(|&l| l < 60), "{loc:?}");
    }

    #[test]
    fn range_outside_the_text_is_refused() {
        let f = file(3);
        assert!(Anchor::take(&f, 2, 4, 1).is_err());
        assert!(Anchor::take(&f, 0, 1, 1).is_err());
        assert!(Anchor::take(&f, 3, 2, 1).is_err());
    }

    #[test]
    fn malformed_hashes_are_an_error() {
        let mut a = Anchor::take(&file(3), 1, 2, 1).unwrap();
        a.lines = "zz".to_owned();
        assert!(a.locate(&[]).is_err());
        let mut a = Anchor::take(&file(3), 1, 2, 1).unwrap();
        a.line = 0;
        assert!(a.locate(&line_hashes(&file(3))).is_err());
    }
}
