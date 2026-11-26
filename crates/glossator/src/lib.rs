//! Glossator: signed proofread stamps and review comments on line ranges of any text file in a git repository.
//!
//! A reviewer marks a line range as proofread: a stamp, signed with their SSH key and kept in the repository. Or
//! they leave a comment on it for whoever fixes it, kept on their own PC. Neither stores the text: an
//! [`anchor::Anchor`] remembers the range by line hashes and finds it again after edits around it, so coverage
//! (which lines a person has read as they are now) follows the file as it changes.

pub mod anchor;
pub mod book;
pub mod comment;
pub mod config;
mod error;
pub mod marks;
pub mod repo;
pub mod review;
pub mod sign;
pub mod stamp;

pub use error::Error;
