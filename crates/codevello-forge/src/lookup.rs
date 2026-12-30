//! Reads for the help with pipeline files what the machine of the user lacks: a version of a
//! project that was never fetched, and the files in it.
//!
//! Only the server the repository lies on is asked, only if the user is signed in there, and
//! only with requests that read.

use crate::address::Address;
use crate::client::{locked, Client, STEADY};
use crate::error::ForgeError;
use crate::field::{flag, text};
use crate::known::{Remote, Servers};
use codevello_auth::SecretStore;
use codevello_core::SecretRedactor;
use codevello_gitlab::include::newest;
use codevello_gitlab::origin::{Answer, Origin, Question, Refusal, ServerVariable, Target, What};
use codevello_gitlab::repos::{behind_ssh_name, Project, Repo, ServerBelow};
use codevello_gitlab::source::MAX_FILE_BYTES;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio::runtime::Handle;
use url::Url;

/// Releases, or tags, looked through for the newest one.
const MAX_VERSIONS: usize = 500;
const MAX_FILES: usize = 5_000;
const MAX_NAMES: usize = 500;

/// GitLab leaves out what the user may not see. `value` is a field too, and is not in here.
const VARIABLES: &str = "query($project: ID!) { project(fullPath: $project) { \
    ciVariables(first: 100) { nodes { key description protected environmentScope } } \
    inheritedCiVariables(first: 100) { nodes { key description protected environmentScope groupName } } } }";
/// For servers from before variables had one.
const VARIABLES_WITHOUT_DESCRIPTION: &str = "query($project: ID!) { project(fullPath: $project) { \
    ciVariables(first: 100) { nodes { key protected environmentScope } } \
    inheritedCiVariables(first: 100) { nodes { key protected environmentScope groupName } } } }";

pub struct Lookup {
    /// The user's configuration directory, with the list of servers.
    dir: PathBuf,
    secrets: Arc<dyn SecretStore>,
    redactor: SecretRedactor,
    runtime: Handle,
    clients: Mutex<HashMap<String, Arc<Client>>>,
}

/// The remotes of a repository, `origin` first.
pub fn remotes_of(root: &Path) -> Vec<Remote> {
    let repo = Repo::open(root).or_else(|| Repo::around(root));
    let remotes = repo.map(|repo| repo.git.remotes()).unwrap_or_default();
    (remotes.iter())
        .flat_map(|remote| remotes_at(&remote.url))
        .collect()
}

/// Where the address of a remote leads, if it names a project. It is two places if the name of the
/// server may be one that only this machine knows.
pub fn remotes_at(url: &str) -> Vec<Remote> {
    let Some(Project { host, path }) = Project::from_address(url) else {
        return Vec::new();
    };
    let is_ssh = !url.trim_start().to_ascii_lowercase().starts_with("http");
    // It can also be the name of a server.
    let behind = is_ssh.then(|| behind_ssh_name(&host)).flatten();
    let hosts = [Some(host), behind].into_iter().flatten();
    hosts
        .map(|host| Remote {
            host,
            path: path.clone(),
            is_ssh,
        })
        .collect()
}

fn refusal(why: String) -> Refusal {
    Refusal {
        why,
        everything: false,
    }
}

impl From<ForgeError> for Refusal {
    fn from(error: ForgeError) -> Self {
        let lacks_scope = matches!(error, ForgeError::Forbidden { scope: Some(_), .. });
        Self {
            everything: error.ends_everything() || lacks_scope,
            why: error.to_string(),
        }
    }
}

impl Origin for Lookup {
    fn look_up(&self, question: &Question) -> Result<Answer, Refusal> {
        let (client, project) = self.client(&question.from)?;
        let answer = client.look_up(&project, &question.what);
        self.runtime.block_on(answer)
    }

    fn below_a_path(&self) -> Vec<ServerBelow> {
        let servers = Servers::read(&self.dir).servers;
        let addresses = servers
            .iter()
            .filter_map(|one| Address::parse(&one.url).ok());
        addresses
            .filter(|address| !address.path().is_empty())
            .map(|address| ServerBelow {
                host: address.host(),
                path: address.path().to_owned(),
            })
            .collect()
    }
}

impl Lookup {
    /// `runtime` is where requests run; the questions themselves come from other threads.
    pub fn new(
        dir: PathBuf,
        secrets: Arc<dyn SecretStore>,
        redactor: SecretRedactor,
        runtime: Handle,
    ) -> Self {
        Self {
            dir,
            secrets,
            redactor,
            runtime,
            clients: Mutex::default(),
        }
    }

    /// The server the asking repository lies on, with the token the user signed in with, and the
    /// path of the project there.
    fn client(&self, from: &Target) -> Result<(Arc<Client>, String), Refusal> {
        let remotes = remotes_of(&from.root);
        for (address, own) in Servers::read(&self.dir).meant_by(&remotes) {
            let token = self.secrets.get_secret(&address.account());
            let token = token.map_err(|error| Refusal {
                why: format!("The credential store of the system failed: {error}"),
                everything: true,
            })?;
            let Some(token) = token else { continue };
            // A component names its server itself. Another one gets neither token nor question.
            if let Some(host) = from.host.as_ref().filter(|host| **host != address.host()) {
                return Err(refusal(format!(
                    "It is on {host}, but this repository is on {}, and GitLab includes \
                     components of its own server only.",
                    address.name()
                )));
            }
            // A remote names its project below the path a server may have, the API does not.
            let is_own = remotes
                .iter()
                .any(|remote| remote.path == from.project && remote.path.ends_with(&own));
            let project = if is_own { own } else { from.project.clone() };
            return Ok((self.client_at(address, &token)?, project));
        }
        let place = remotes.first().map_or("GitLab", |remote| &remote.host);
        Err(Refusal {
            why: format!(
                "You are not signed in to {place}. Sign in to GitLab in Codevello, and what is \
                 missing here is read from there."
            ),
            everything: true,
        })
    }

    fn client_at(&self, address: Address, token: &str) -> Result<Arc<Client>, Refusal> {
        let mut clients = locked(&self.clients);
        let url = address.url().to_owned();
        if let Some(client) = clients.get(&url).filter(|client| client.uses(token)) {
            return Ok(client.clone());
        }
        let client = Arc::new(Client::new(address, token, self.redactor.clone())?);
        clients.insert(url, client.clone());
        Ok(client)
    }
}

/// `None` where the server says that there is no such thing.
fn found<T>(result: Result<T, ForgeError>) -> Result<Option<T>, ForgeError> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(ForgeError::NotFound(_)) => Ok(None),
        Err(error) => Err(error),
    }
}

fn is_full_id(name: &str) -> bool {
    name.len() == 40 && name.bytes().all(|byte| byte.is_ascii_hexdigit())
}

impl Client {
    async fn look_up(&self, project: &str, what: &What) -> Result<Answer, Refusal> {
        match what {
            What::Projects => return Ok(Answer::Names(self.projects().await?)),
            What::Variables => return Ok(Answer::Variables(self.variables(project).await?)),
            _ => {}
        }
        // A project one may not see is a refusal, not a version that is missing.
        let project = self.project(project).await?;
        Ok(match what {
            What::Version(reference) => {
                let reference = reference.as_deref().or(project.default_branch.as_deref());
                let found = match reference {
                    Some(reference) => self.version(project.id, reference).await?,
                    None => None,
                };
                found.map_or(Answer::Nothing, |(commit, name)| Answer::Version {
                    commit,
                    name,
                })
            }
            What::File { commit, path } => {
                let text = self.file(project.id, commit, path).await?;
                text.map_or(Answer::Nothing, Answer::File)
            }
            What::Files { commit } => Answer::Files(self.files(project.id, commit).await?),
            What::Versions => {
                let url = self.at(project.id, &["repository", "tags"], &[]);
                Answer::Names(self.names(url, "/name").await?)
            }
            What::Environments => {
                let query = [("states", "available")];
                let url = self.at(project.id, &["environments"], &query);
                Answer::Names(self.names(url, "/name").await?)
            }
            // Answered above.
            What::Variables | What::Projects => Answer::Nothing,
        })
    }

    async fn names(&self, url: Url, field: &str) -> Result<Vec<String>, ForgeError> {
        let (entries, _) = self.pages(url, MAX_NAMES, STEADY).await?;
        Ok(entries.iter().filter_map(|one| text(one, field)).collect())
    }

    /// The projects the user is a member of, the one that changed last first.
    async fn projects(&self) -> Result<Vec<String>, ForgeError> {
        let query = [
            ("membership", "true"),
            ("simple", "true"),
            ("archived", "false"),
            ("order_by", "last_activity_at"),
        ];
        let url = self.address().api(&["projects"], &query);
        self.names(url, "/path_with_namespace").await
    }

    /// The names of the variables set for a project and its groups. The other API sends every
    /// value along; here only what is asked for comes, and a value is never asked for.
    async fn variables(&self, project: &str) -> Result<Vec<ServerVariable>, ForgeError> {
        let mut answer = Value::Null;
        for query in [VARIABLES, VARIABLES_WITHOUT_DESCRIPTION] {
            answer = self.query(query, json!({ "project": project })).await?;
            if answer["errors"].is_null() {
                break;
            }
        }
        let nodes = |of: &str| {
            let nodes = answer["data"]["project"][of]["nodes"].as_array();
            nodes.cloned().unwrap_or_default()
        };
        let own = nodes("ciVariables").into_iter();
        let all = own.chain(nodes("inheritedCiVariables"));
        let read = |node: Value| {
            Some(ServerVariable {
                name: text(&node, "/key")?,
                about: text(&node, "/description").unwrap_or_default(),
                group: text(&node, "/groupName"),
                protected: flag(&node, "/protected"),
                scope: text(&node, "/environmentScope").unwrap_or_else(|| "*".to_owned()),
            })
        };
        Ok(all.filter_map(read).collect())
    }

    /// The commit a version stands for and the name it was found by, in the order GitLab looks:
    /// commit, tag, branch, then the newest release that fits.
    async fn version(
        &self,
        project: u64,
        name: &str,
    ) -> Result<Option<(String, String)>, ForgeError> {
        if is_full_id(name) {
            let url = self.at(project, &["repository", "commits", name], &[]);
            let commit = found(self.get(url, STEADY).await)?;
            let id = commit.and_then(|commit| text(&commit, "/id"));
            return Ok(id.map(|id| (id, name.to_owned())));
        }
        let (kinds, name): (&[&str], &str) = if let Some(tag) = name.strip_prefix("refs/tags/") {
            (&["tags"], tag)
        } else if let Some(branch) = name.strip_prefix("refs/heads/") {
            (&["branches"], branch)
        } else {
            (&["tags", "branches"], name)
        };
        for kind in kinds {
            if let Some(commit) = self.commit_of(project, kind, name).await? {
                return Ok(Some((commit, name.to_owned())));
            }
        }
        let is_partial = name == "~latest" || name.bytes().all(|b| b == b'.' || b.is_ascii_digit());
        if !is_partial {
            return Ok(None);
        }
        let url = self.at(project, &["releases"], &[]);
        let releases = found(self.pages(url, MAX_VERSIONS, STEADY).await)?;
        let releases = releases.map(|(list, _)| list).unwrap_or_default();
        let names: Vec<_> = (releases.iter())
            .filter(|one| !flag(one, "/upcoming_release"))
            .filter_map(|one| text(one, "/tag_name"))
            .collect();
        let tag = if let Some(tag) = newest(&names, name) {
            tag
        } else {
            let tags = self.at(project, &["repository", "tags"], &[]);
            let (tags, _) = self.pages(tags, MAX_VERSIONS, STEADY).await?;
            let tags: Vec<_> = tags.iter().filter_map(|tag| text(tag, "/name")).collect();
            let Some(tag) = newest(&tags, name) else {
                return Ok(None);
            };
            tag
        };
        let commit = self.commit_of(project, "tags", &tag).await?;
        Ok(commit.map(|commit| (commit, tag)))
    }

    async fn commit_of(
        &self,
        project: u64,
        kind: &str,
        name: &str,
    ) -> Result<Option<String>, ForgeError> {
        let url = self.at(project, &["repository", kind, name], &[]);
        let entry = found(self.get(url, STEADY).await)?;
        Ok(entry.and_then(|entry| text(&entry, "/commit/id")))
    }

    async fn file(
        &self,
        project: u64,
        commit: &str,
        path: &str,
    ) -> Result<Option<String>, ForgeError> {
        let parts = ["repository", "files", path, "raw"];
        let url = self.at(project, &parts, &[("ref", commit)]);
        let Some(bytes) = found(self.raw(url).await)? else {
            return Ok(None);
        };
        if u64::try_from(bytes.len()).is_ok_and(|length| length > MAX_FILE_BYTES) {
            return Err(ForgeError::Server(format!("The file {path} is too large.")));
        }
        Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
    }

    async fn files(&self, project: u64, commit: &str) -> Result<Vec<String>, ForgeError> {
        let query = [("ref", commit), ("recursive", "true")];
        let url = self.at(project, &["repository", "tree"], &query);
        let (entries, is_cut) = self.pages(url, MAX_FILES, STEADY).await?;
        if is_cut {
            return Err(ForgeError::Server(
                "The repository has too many files to list them.".into(),
            ));
        }
        let files = entries.iter().filter(|entry| entry["type"] == "blob");
        Ok(files.filter_map(|entry| text(entry, "/path")).collect())
    }
}
