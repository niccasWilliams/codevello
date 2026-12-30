//! The API of a GitLab server: pipelines, jobs, logs, protected branches, tags, files and
//! packages.
//!
//! Follows the REST API v4 as documented for GitLab 19 and gets along with servers from 16 on.
//! Nothing here decides whether something may be done: reading happens because somebody looks,
//! and every write is one request that is sent once and never repeated on its own.

mod address;
mod client;
mod error;
mod field;
mod jobs;
mod known;
mod listing;
pub mod log;
mod lookup;
mod merge_requests;
mod pipelines;
mod plans;
mod refs;
pub mod replace;
mod token;

pub use address::Address;
pub use client::{Client, Project};
pub use error::ForgeError;
pub use jobs::{sounds_like_production, Environment, Job};
pub use known::{KnownServer, Remote, Servers, SERVERS_FILE};
pub use listing::{Listed, Listing};
pub use log::JobLog;
pub use lookup::{remotes_at, remotes_of, Lookup};
pub use merge_requests::{Existing, MergeRequest, NewMergeRequest};
pub use pipelines::{JobRun, PipelineDetail, PipelineRun, RunState};
pub use plans::{PipelinePlan, PlanAnswer, PlanSource, PlansOf};
pub use refs::{BranchRef, ProtectedRefs, TagRef};
pub use token::{features_without_token, Feature, SignIn, READ, WRITE};
