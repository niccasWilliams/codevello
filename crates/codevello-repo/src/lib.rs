//! What a repository is and hangs on: its environment, the map across repositories, and the
//! versions it takes from others. Reads local files only.
//!
//! [`Index`] keeps what was read of every repository and reads again only what changed.
//! Everything else here is an answer made from one [`Snapshot`] of it.

mod around;
mod built;
mod change;
mod distance;
mod environment;
mod facts;
mod files;
mod index;
mod jobs;
mod map;
mod model;
mod module;
mod overview;
mod packages;
mod parts;
mod pipeline;
mod plan;
mod pyproject;
mod quote;
mod store;
mod task;
mod template;
mod terraform;
mod tools;
mod uses;
mod version;
mod when;
mod works;

pub use around::{around, Around, Asked, Given, Needed, Outside, OutsideKind, Taken, Target};
pub use change::{change_version, NewVersion, To};
pub use distance::{distance, Alike, Difference, Distance, Evidence, Kept, Standing, Use, Ways};
pub use environment::{
    environment, private_rules, rules_from, save_rules, share_profile, Also, Environment, Internet,
    Layer, Origin, PrivateRules, Rules, SHARED_FILE,
};
pub use facts::Facts;
pub use index::{Index, Look, Snapshot};
pub use map::{map, EdgeKind, NodeKind, RepoMap, Scope};
pub use model::{Certainty, Finding, Place, RepositoryKind, Severity};
pub use module::{
    add_include, module, Lacking, ModuleAnswer, ModuleInput, ModuleKind, ModuleUser, Reach,
    Reached, Wanted,
};
pub use overview::{overview, Overview};
pub use parts::{Aspect, Way};
pub use pipeline::{pipeline, WrittenPipeline};
pub use plan::{Plan, Step};
pub use pyproject::{pyproject, Pyproject};
pub use store::{Private, Trouble, PRIVATE_FILE};
pub use task::{align, install, make_folder, new_folder, start, Task};
pub use template::{
    intended_to_share, keep_difference, kind_from, private_templates, save_template, template,
    templates_to_share, Candidate, NamedTemplate, PrivateTemplates, Standard, TemplateAnswer,
    TemplateLayer, TemplateName,
};
pub use terraform::{terraform, Terraform, TerraformUnit};
pub use uses::{
    consumers, versions, Consumer, Pin, State, Takes, UseKind, User, VersionUse, Versions,
};
pub use works::{How, Link, Works, WorksJob, WorksStage};

use std::path::PathBuf;

/// Why something cannot be done. The text is for the user.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The files are not as they were when the change was shown.
    #[error("{0}")]
    Changed(String),
    /// What was asked for makes no sense, such as a registry with a blank in it.
    #[error("{0}")]
    Invalid(String),
    /// It makes sense, but cannot be done here.
    #[error("{0}")]
    Blocked(String),
    #[error("Cannot {doing} {}: {error}", path.display())]
    File {
        doing: &'static str,
        path: PathBuf,
        error: std::io::Error,
    },
}
