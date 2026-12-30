//! Fact files: a product's facts, written once in KDL 2 and read by every document that states them.
//!
//! [`read_files`] turns the fact files of a repository into a [`FactSet`], the model, and a list of [`Problem`]s.
//! Reading is strict: an unknown node, property, status or column is a problem, never skipped in silence. It is also
//! complete: every problem of every file is collected in one run, each with its file, line and column.
//!
//! Numbers and conditions are read by `si_dynamic`, through [`value`] alone: exact, with their units.
//!
//! The reader finds what is wrong inside one node, and ids declared twice. What needs the facts beside each other
//! (a reference to another fact, a circle of references) is found by [`check::check`]. A checked set becomes one JSON
//! document in [`export`], and [`edit`] changes one field or the layout of a file.

pub mod check;
pub mod edit;
pub mod export;
pub mod markup;
pub mod model;
mod place;
mod problem;
mod reader;
pub mod value;

pub use check::{Checked, Open, OpenFacts, OpenKind, check};
pub use model::FactSet;
pub use place::{FileIndex, Span, Text};
pub use problem::{Problem, ProblemKind};
pub use reader::{
    FACTS_MAX, FILE_BYTES_MAX, NESTING_MAX, Reading, Source, read_files, read_sources, read_text,
};
