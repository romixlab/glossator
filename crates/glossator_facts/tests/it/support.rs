//! Fact text to model, for tests: what is expected to read reads, or the test says why not.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use glossator_facts::{FactSet, Reading, read_text};

/// The header every fact file starts with.
pub const HEADER: &str = "facts version=1 product=\"Lamp\" rev=\"A\"\n";

/// The model of `body` under [`HEADER`], so that `body` starts on line 2; a problem fails the test.
pub fn facts(body: &str) -> FactSet {
    clean(read(body))
}

/// What reading `body` under [`HEADER`] gives, problems and all.
pub fn read(body: &str) -> Reading {
    read_text("test.kdl", &format!("{HEADER}{body}"))
}

/// The model of a reading that has no problems.
pub fn clean(reading: Reading) -> FactSet {
    assert!(reading.problems.is_empty(), "{}", listed(&reading));
    reading.set
}

/// The problems, one per line.
pub fn listed(reading: &Reading) -> String {
    reading.problems.iter().fold(String::new(), |mut all, p| {
        writeln!(all, "{p}").expect("a string takes all text");
        all
    })
}

/// A file of `tests/fixtures`.
pub fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}
