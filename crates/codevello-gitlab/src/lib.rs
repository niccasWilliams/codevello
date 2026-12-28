//! Reads GitLab pipeline files across the repositories of a machine, and helps to write them.
//!
//! Works from files alone: nothing is fetched, no program of a repository runs, and no model
//! is asked. `docs/gitlab.md` says what is read and what cannot be known this way.

pub mod check;
pub mod complete;
pub mod cursor;
pub mod git;
pub mod images;
pub mod include;
pub mod keywords;
pub mod look;
pub mod merge;
pub mod pipeline;
pub mod predefined;
pub mod repos;
pub mod server;
pub mod settings;
pub mod source;
pub mod text;
pub mod view;
pub mod yaml;
