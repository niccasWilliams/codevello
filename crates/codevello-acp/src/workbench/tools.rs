//! What the model may read of all this, and the one thing it may hand to the user. Two tools with
//! a view each instead of one tool per question: every request carries their descriptions.

use super::{git, gitlab, guide, proposal, repo, say};
use crate::rpc::RpcError;
use crate::server::{locked, Server};
use crate::session::Session;
use async_trait::async_trait;
use codevello_agent::{HostAnswer, HostTool, HostTools};
use codevello_gitlab::git::Git;
use codevello_gitlab::repos::Repo;
use codevello_llm::ToolDefinition;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};

const REPOSITORY: &str = "repository";
const GITLAB: &str = "gitlab";
const PROPOSE: &str = "propose";

/// The folders the editor last had repositories looked for in, by project. They come from the
/// settings of the user, and the model has to see the same repositories as the user does.
#[derive(Default)]
pub(crate) struct Roots(Mutex<HashMap<PathBuf, Vec<PathBuf>>>);

impl Roots {
    pub(super) fn note(&self, root: &Path, roots: &[PathBuf]) {
        if !roots.is_empty() {
            locked(&self.0).insert(root.to_owned(), roots.to_vec());
        }
    }

    pub(super) fn of(&self, root: &Path) -> Vec<PathBuf> {
        locked(&self.0).get(root).cloned().unwrap_or_default()
    }
}

struct Tools {
    /// The server holds the sessions, and with them this.
    server: Weak<Server>,
    root: PathBuf,
}

/// Lets the model of `session` read what the workbench knows of its repository.
pub(crate) async fn attach(server: &Arc<Server>, session: &Session) {
    let tools = Tools {
        server: Arc::downgrade(server),
        root: session.root.clone(),
    };
    let mut engine = session.engine.lock().await;
    engine.set_host_tools(Arc::new(tools));
}

fn definition(name: &str, description: &str, required: &str, properties: &Value) -> ToolDefinition {
    ToolDefinition {
        name: name.to_owned(),
        description: description.to_owned(),
        parameters: json!({
            "type": "object",
            "required": [required],
            "properties": properties,
        }),
    }
}

fn repository() -> HostTool {
    let description = "Facts about this Git repository, computed from local files and Git. One \
        call replaces reading many files. Views: `overview` (what it is, whether its jobs have \
        internet, allowed registries, what needs attention), `pipeline` (stages and jobs with \
        all includes resolved), `map` (what it takes from other repositories and registries), \
        `versions` (what it uses with the newest version, and who uses it), `branch` (where the \
        current branch stands and how changes travel to the main branch), `plan` (how to protect \
        the main branch and those who use this repository, step by step), `template` (what \
        differs from the repository it should look like), `terraform` (stacks, modules, \
        resources).";
    HostTool {
        definition: definition(
            REPOSITORY,
            description,
            "view",
            &json!({
                "view": {
                    "type": "string",
                    "enum": ["overview", "pipeline", "map", "versions", "branch", "plan", "template", "terraform"],
                },
                "name": {
                    "type": "string",
                    "description": "Only what has this in its name, in more detail.",
                },
            }),
        ),
        server: None,
        in_order: false,
    }
}

fn gitlab_tool(server: String) -> HostTool {
    let description = "Reads the GitLab project of this repository; changes nothing. Views: \
        `pipelines` (the newest), `pipeline` (its jobs), `log` (the parts of a job's log that \
        matter), `refs` (branches and tags with who may change them), `merge_requests` (open \
        ones), `terraform_plan` (what its Terraform would change).";
    HostTool {
        definition: definition(
            GITLAB,
            description,
            "view",
            &json!({
                "view": {
                    "type": "string",
                    "enum": ["pipelines", "pipeline", "log", "refs", "merge_requests", "terraform_plan"],
                },
                "ref": { "type": "string", "description": "Pipelines of this branch or tag." },
                "id": {
                    "type": "integer",
                    "description": "Of the pipeline, by default the newest; for `log` of the job.",
                },
                "merge_request": { "type": "integer", "description": "Whose plan." },
                "name": { "type": "string", "description": "Only this job or resource of a plan." },
                "from": { "type": "integer", "description": "Log line to start at, unreduced." },
                "lines": { "type": "integer", "description": "How many, up to 500." },
            }),
        ),
        server: Some(server),
        in_order: false,
    }
}

fn propose() -> HostTool {
    let description = "Hands the user a proposal to save where jobs run (`environment`) or how \
        changes travel (`strategy`); give one of them. It is shown with a button, and nothing \
        holds until the user clicks it. Only propose what the user agreed to or what the files \
        show.";
    let list = json!({ "type": "array", "items": { "type": "string" } });
    HostTool {
        definition: definition(
            PROPOSE,
            description,
            "why",
            &json!({
                "why": { "type": "string", "description": "One or two sentences for the user." },
                "environment": {
                    "type": "object",
                    "properties": {
                        "internet": { "enum": ["yes", "no", "proxy"] },
                        "registries": list,
                        "reachable": list,
                        "notes": { "type": "string" },
                    },
                },
                "strategy": {
                    "type": "object",
                    "required": ["kind", "name", "stages", "startFrom", "summary"],
                    "properties": {
                        "kind": { "enum": ["stages", "trunk", "releaseBranches", "custom"] },
                        "name": { "type": "string" },
                        "stages": {
                            "type": "array",
                            "items": { "type": "string" },
                            "description": "Long-lived branches in order.",
                        },
                        "startFrom": { "type": "string" },
                        "summary": { "type": "string", "description": "One sentence." },
                    },
                },
            }),
        ),
        server: None,
        in_order: true,
    }
}

fn is_in_git(root: &Path) -> bool {
    Git::open(root).is_some() || Repo::around(root).is_some()
}

/// The error as the model should read it.
fn words(error: RpcError) -> String {
    error.message
}

#[async_trait]
impl HostTools for Tools {
    async fn offered(&self) -> Vec<HostTool> {
        let Some(server) = self.server.upgrade() else {
            return Vec::new();
        };
        let root = self.root.clone();
        let looked = tokio::task::spawn_blocking(move || {
            is_in_git(&root).then(|| gitlab::known_server(&server, &root))
        });
        // Without Git there is neither a branch nor a project to speak of.
        let Ok(Some(on)) = looked.await else {
            return Vec::new();
        };
        let mut tools = vec![repository(), propose()];
        tools.extend(on.map(gitlab_tool));
        tools
    }

    fn summary(&self, name: &str, arguments: &Value) -> String {
        let text = |key: &str| arguments[key].as_str().unwrap_or_default().to_owned();
        let view = text("view").replace('_', " ");
        let what = match name {
            GITLAB if view == "log" => match arguments["id"].as_u64() {
                Some(job) => format!("Read GitLab log of job {job}"),
                None => "Read GitLab log".to_owned(),
            },
            GITLAB => format!("Read GitLab {view}"),
            PROPOSE if arguments["strategy"].is_object() => "Propose a strategy".to_owned(),
            PROPOSE => "Propose an environment".to_owned(),
            _ => format!("Look at repository {view}"),
        };
        let narrowed = [text("name"), text("ref")].concat();
        let summary = if narrowed.is_empty() {
            what
        } else {
            format!("{what}: {narrowed}")
        };
        say::one_line(&summary, 120)
    }

    async fn call(&self, name: &str, arguments: &Value) -> Result<HostAnswer, String> {
        let server = self.server.upgrade().ok_or("The editor has gone.")?;
        if name == PROPOSE {
            let made = proposal::make(&server, &self.root, arguments).await;
            return made.map_err(words);
        }
        let view = arguments["view"].as_str().unwrap_or_default();
        let content = if name == GITLAB {
            gitlab::tell(&server, &self.root, view, arguments).await
        } else {
            let filter = arguments["name"].as_str().filter(|name| !name.is_empty());
            match view {
                "branch" => git::tell(&server, &self.root).await,
                "plan" => {
                    let plan = guide::for_model(&server, &self.root).await;
                    plan.map(|plan| say::plan(&plan))
                }
                _ => repo::tell(&server, &self.root, view, filter).await,
            }
        };
        let content = content.map_err(words)?;
        let lines = content.lines().count();
        Ok(HostAnswer {
            content,
            summary: match lines {
                1 => "1 line".to_owned(),
                _ => format!("{lines} lines"),
            },
            proposal: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every request carries them, so they may not grow unnoticed. Four characters are counted
    /// as a token, as everywhere here.
    #[test]
    fn the_descriptions_stay_small() {
        let size = |tool: HostTool| {
            let tool = tool.definition;
            let text = [tool.name, tool.description, tool.parameters.to_string()].concat();
            text.chars().count() / 4
        };
        let (local, remote) = (size(repository()), size(gitlab_tool(String::new())));
        let hand = size(propose());
        println!("repository {local}, gitlab {remote}, propose {hand} tokens");
        assert!(hand <= 300, "{hand}");
        assert!(local <= 240, "{local}");
        assert!(remote <= 240, "{remote}");
    }
}
