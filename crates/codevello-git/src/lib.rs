//! Work with branches: where one stands, how a repository moves changes towards its main branch,
//! and the few changes to a repository a person asks for, each shown before it is made.
//!
//! Everything goes through the `git` the user has installed, with their own sign-in. A
//! repository is not trusted: looking at it starts nothing it names. What the user asks for runs
//! as plain Git would run it, hooks included.

mod arrival;
mod branches;
mod change;
mod desk;
mod detect;
mod error;
pub mod guide;
mod names;
mod process;
mod repo;
mod status;
mod strategy;
pub mod sync;
mod version;
mod web;
mod words;

pub use arrival::State;
pub use branches::Branch;
pub use change::{Care, Done, Plan, Preview, Step};
pub use desk::Desk;
pub use error::GitError;
pub use names::{is_ref_name, slug};
pub use repo::Underway;
pub use status::{Changes, Conflicts, NextStep, Status};
pub use strategy::{written, Kind, Origin, Store, Strategy, StrategyAnswer, VersionSource};
