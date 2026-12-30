//! Reads GitLab pipeline files across the repositories of a machine, and helps to write them.
//!
//! Works from files alone: no program of a repository runs, no model is asked, and nothing here
//! knows a network. What this machine lacks can be looked up by an [`origin::Origin`] that is
//! passed in. `docs/gitlab.md` says what is read and what cannot be known this way.

pub mod check;
pub mod complete;
pub mod cursor;
pub mod git;
pub mod images;
pub mod include;
pub mod keywords;
pub mod look;
pub mod merge;
pub mod offer;
pub mod origin;
pub mod pipeline;
pub mod predefined;
pub mod repos;
pub mod server;
pub mod settings;
pub mod source;
pub mod text;
pub mod view;
pub mod yaml;
