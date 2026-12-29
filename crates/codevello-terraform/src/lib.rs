//! Terraform: what its files say, and what a plan would change. Reads text and runs nothing.
//!
//! A crate of its own because two others need it that have nothing to do with each other:
//! `codevello-repo` for the files of a repository, `codevello-forge` for the plan of a pipeline.
//! What they share is [`types`]: the names of resource types, and which of them hold data.

pub mod environment;
pub mod hcl;
pub mod module;
pub mod plan;
pub mod source;
pub mod state;
pub mod tree;
pub mod types;
