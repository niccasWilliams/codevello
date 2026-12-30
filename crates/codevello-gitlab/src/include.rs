//! Finds the files an `include` names, in the repositories on this machine.

use crate::complete::version_key;
use crate::git::{Git, RefKind};
use crate::images::Images;
use crate::origin::{Answer, Answers, Known, Question, ServerVariable, Target, What};
use crate::repos::{after, Repo, Repos};
use crate::settings::Settings;
use crate::source::{FileStore, Place};
use crate::text::code;
use crate::yaml::{FileId, Node, Span};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Files one pattern may bring in, and paths listed of one repository.
const MAX_LISTED: usize = 5_000;
const MAX_FOLDER_DEPTH: usize = 12;
/// How long an answer about a branch or tag is good for. Long enough for one look at a pipeline.
const STATE_KEPT: Duration = Duration::from_secs(2);

/// The repository a file belongs to, in the state it was read in: what its own `include: local`
/// refers to.
#[derive(Debug, Clone)]
pub struct Site {
    /// `None` for a file outside of any repository.
    pub repo: Option<Arc<Repo>>,
    pub root: PathBuf,
    pub at: At,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum At {
    /// The files as they are in the folder.
    Working,
    Commit(String),
    /// As the GitLab server has them at a commit that is not on this machine.
    Server {
        from: Target,
        commit: String,
    },
}

impl Site {
    /// What to call it in a sentence; `None` for a file outside of any repository.
    pub fn label(&self) -> Option<String> {
        match &self.at {
            At::Server { from, .. } => Some(from.project.clone()),
            _ => self.repo.as_ref().map(|repo| repo.label()),
        }
    }
}

/// How sure it is that a file is the one GitLab would take.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Standing {
    /// From the same repository and state as the file that includes it.
    Beside,
    /// The branch asked for is checked out, so the folder counts, local changes included.
    CheckedOut { branch: String },
    /// Read from Git at the tag, branch or commit asked for, as last fetched.
    Fetched { name: String, kind: RefKind },
    /// Read from the GitLab server at the version asked for. The name says which one that is.
    Served { name: String },
    /// For now what is on this machine, until the server has answered.
    Loading { wanted: String },
    /// Something else than was asked for, because that is not on this machine.
    Other { wanted: String, why: String },
}

#[derive(Debug, Clone)]
pub struct Located {
    pub file: FileId,
    pub site: Site,
    /// The path inside its repository.
    pub path: String,
    pub standing: Standing,
}

/// Why a file is not there to be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Gap {
    /// Has to be downloaded, which this program does not do.
    Remote(String),
    /// Part of GitLab itself.
    Template(String),
    /// No checkout of the project was found. If the server was asked, why it did not help.
    NoProject {
        project: String,
        server: String,
        /// What the variables in the address stand for here, as far as they are known.
        resolved: Vec<(String, String)>,
        /// There were too many folders to look through all of them.
        cut_short: bool,
    },
    /// The GitLab server is being asked.
    Loading,
    /// The GitLab server did not send a file or list of the version that is included.
    NotSent { project: String, why: String },
    /// The version that is included has no such file, says the GitLab server.
    NotOnServer { project: String, path: String },
    /// The repository is there, but not the file.
    NoFile {
        path: String,
        repo: String,
        /// The state it was looked up in is the one that was asked for.
        certain: bool,
        /// It is missing in the repository of the file that includes it.
        own: bool,
    },
    /// The address contains a variable whose value only GitLab knows.
    Variable(String),
    /// Leads out of its repository.
    Outside(String),
    /// Not written completely, or in a form this program does not know.
    Unclear,
    /// The file includes itself, directly or through others.
    Circle(String),
    /// More files than GitLab accepts.
    TooMany,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask {
    Local(String),
    Project {
        project: String,
        file: Option<String>,
        reference: Option<String>,
    },
    Component(String),
    Remote(String),
    Template(String),
    Unclear,
}

/// One file asked for by an `include`.
#[derive(Debug, Clone)]
pub struct Include {
    pub ask: Ask,
    /// What a note about it is attached to.
    pub span: Span,
    /// The whole entry.
    pub entry: Arc<Node>,
    /// Included only under conditions that are known when the pipeline runs.
    pub conditional: bool,
}

/// Reads the value of `include`, which may be one entry or a list.
pub fn includes(node: &Arc<Node>) -> Vec<Include> {
    node.items().into_iter().flat_map(entry).collect()
}

fn entry(node: &Arc<Node>) -> Vec<Include> {
    let include = |ask, span| Include {
        ask,
        span,
        entry: Arc::clone(node),
        conditional: node.get("rules").is_some(),
    };
    if let Some(text) = node.text() {
        let remote = text.starts_with("http://") || text.starts_with("https://");
        let ask = match remote {
            _ if text.is_empty() => Ask::Unclear,
            true => Ask::Remote(text.to_owned()),
            false => Ask::Local(text.to_owned()),
        };
        return vec![include(ask, node.span)];
    }
    let Some(map) = node.map() else {
        return Vec::new();
    };
    let text = |key: &str| {
        let value = map.get(key)?;
        let text = value.text().filter(|text| !text.is_empty())?;
        Some((text.to_owned(), value.span))
    };
    if let Some((project, span)) = text("project") {
        let reference = text("ref").map(|(reference, _)| reference);
        let ask = |file: Option<String>| Ask::Project {
            project: project.clone(),
            file,
            reference: reference.clone(),
        };
        let files = map.get("file").map(Node::items).unwrap_or_default();
        let files: Vec<_> = (files.iter())
            .filter_map(|file| Some((file.text()?.to_owned(), file.span)))
            .collect();
        if files.is_empty() {
            return vec![include(ask(None), span)];
        }
        let files = files.into_iter();
        return files
            .map(|(file, span)| include(ask(Some(file)), span))
            .collect();
    }
    for key in ["local", "component", "remote", "template"] {
        if let Some((value, span)) = text(key) {
            let ask = match key {
                "local" => Ask::Local(value),
                "component" => Ask::Component(value),
                "remote" => Ask::Remote(value),
                _ => Ask::Template(value),
            };
            return vec![include(ask, span)];
        }
    }
    vec![include(Ask::Unclear, node.span)]
}

/// A component address in its parts: `host/group/project/name@version`.
#[derive(Debug, PartialEq, Eq)]
pub struct Component<'a> {
    pub host: &'a str,
    pub project: &'a str,
    pub name: &'a str,
    pub version: &'a str,
}

impl<'a> Component<'a> {
    pub fn parse(address: &'a str) -> Option<Self> {
        let (path, version) = address.split_once('@')?;
        let (host, path) = path.split_once('/')?;
        let (project, name) = path.rsplit_once('/')?;
        let whole =
            !host.is_empty() && project.contains('/') && !name.is_empty() && !version.is_empty();
        whole.then_some(Self {
            host,
            project,
            name,
            version,
        })
    }
}

/// The variables that name the server a pipeline runs on.
const SERVER_NAMES: [&str; 2] = ["CI_SERVER_FQDN", "CI_SERVER_HOST"];

/// Files, repositories and settings: everything an answer is made of.
#[derive(Default)]
pub struct Workspace {
    pub files: FileStore,
    pub repos: Repos,
    pub settings: Settings,
    /// The images that local pipelines use.
    pub images: Images,
    /// The repositories of open files, found by going up from them.
    around: HashMap<PathBuf, Option<Arc<Repo>>>,
    /// The YAML files of a commit; `None` if Git cannot read it.
    commits: HashMap<(PathBuf, String), Option<Listing>>,
    /// Which state of a repository a `ref` stands for, looked up again after a moment.
    states: HashMap<(PathBuf, Option<String>), (Instant, At, Standing)>,
    /// What the GitLab server said about what is not here.
    pub answers: Answers,
    /// The search for repositories is not over, so nothing can be called missing.
    pub is_looking: bool,
}

/// Paths in order.
pub type Listing = Arc<Vec<String>>;

impl Workspace {
    pub fn set_repos(&mut self, repos: Repos) {
        self.repos = repos;
        self.around.clear();
        self.states.clear();
        // What could not be read may have been fetched since.
        self.commits.retain(|_, listing| listing.is_some());
    }

    /// Where the file at `path` belongs, with its path there.
    pub fn site_of(&mut self, path: &Path) -> (Site, String) {
        let folder = path.parent().unwrap_or(path);
        let repo = if let Some(repo) = self.around.get(folder) {
            repo.clone()
        } else {
            let found = self.repos.around(path);
            self.around.insert(folder.to_owned(), found.clone());
            found
        };
        let root = repo.as_ref().map_or(folder, |repo| &repo.root).to_owned();
        let inside = path.strip_prefix(&root).unwrap_or(path);
        let parts: Vec<_> = inside.iter().map(|part| part.to_string_lossy()).collect();
        let inside = parts.join("/");
        let at = At::Working;
        (Site { repo, root, at }, inside)
    }

    /// Reads `path` of `site`. `None` if it is not there or leads out of it.
    pub fn read(&mut self, site: &Site, path: &str) -> Result<FileId, Gap> {
        let missing = |certain| Gap::NoFile {
            path: path.to_owned(),
            repo: site.label().unwrap_or_default(),
            certain,
            own: false,
        };
        let parts = inside(path).ok_or_else(|| Gap::Outside(path.to_owned()))?;
        if parts.is_empty() {
            return Err(Gap::Unclear);
        }
        if let At::Server { from, commit } = &site.at {
            return self.served(from, commit, &parts.join("/"));
        }
        if let (At::Commit(id), Some(repo)) = (&site.at, &site.repo) {
            let path = parts.join("/");
            let place = Place::Commit {
                repo: repo.root.clone(),
                id: id.clone(),
                path: path.clone(),
            };
            if let Some(file) = self.files.known(&place) {
                return Ok(file);
            }
            let Some(listing) = self.commit(repo, id) else {
                return Err(missing(false));
            };
            if is_yaml(&path) && listing.binary_search(&path).is_err() {
                return Err(missing(true));
            }
            match repo.git.read(id, &path) {
                Ok(Some(text)) => Ok(self.files.put_commit(place, text)),
                Ok(None) => Err(missing(true)),
                Err(_) => Err(missing(false)),
            }
        } else {
            let full = parts
                .iter()
                .fold(site.root.clone(), |path, part| path.join(part));
            // A file that is open but was never saved has no other name yet.
            let real = dunce::canonicalize(&full).unwrap_or(full);
            if !real.starts_with(&site.root) {
                return Err(Gap::Outside(path.to_owned()));
            }
            self.files
                .read(&real)
                .ok_or_else(|| missing(!real.exists()))
        }
    }

    fn served(&mut self, from: &Target, commit: &str, path: &str) -> Result<FileId, Gap> {
        let place = Place::Server {
            project: from.project.clone(),
            id: commit.to_owned(),
            path: path.to_owned(),
        };
        if let Some(file) = self.files.known(&place) {
            return Ok(file);
        }
        let what = What::File {
            commit: commit.to_owned(),
            path: path.to_owned(),
        };
        match self.sent(from, what)? {
            Answer::File(text) => Ok(self.files.put_commit(place, text)),
            _ => Err(Gap::NotOnServer {
                project: from.project.clone(),
                path: path.to_owned(),
            }),
        }
    }

    fn sent(&mut self, from: &Target, what: What) -> Result<Answer, Gap> {
        let from = from.clone();
        let project = from.project.clone();
        match self.answers.about(Question { from, what }) {
            Known::Answer(answer) => Ok(answer),
            Known::Waiting => Err(Gap::Loading),
            Known::Refused(why) => Err(Gap::NotSent { project, why }),
            Known::Off => Err(Gap::NotSent {
                project,
                why: String::new(),
            }),
        }
    }

    /// The address of a component without its variables, and whether the server in it has a name.
    pub fn component_path(&self, path: &str, root: &Site) -> Result<(String, bool), Gap> {
        match self.expand(path, root) {
            // The own server, whatever it is called: this repository has no remote.
            Err(Gap::Variable(name)) if SERVER_NAMES.contains(&name.as_str()) => {
                let (_, rest) = path.split_once('/').ok_or(Gap::Unclear)?;
                Ok((format!("own/{}", self.expand(rest, root)?), false))
            }
            path => {
                let path = path?;
                // A server below a path has it in the address of a component.
                let below = root.repo.as_ref().and_then(|repo| repo.below.as_deref());
                let plain = path.split_once('/').and_then(|(host, project)| {
                    Some(format!("{host}/{}", after(below?, project)?))
                });
                Ok((plain.unwrap_or(path), true))
            }
        }
    }

    /// The tags of the project an include names, here and on the server, the newest first.
    pub fn versions(&mut self, ask: &Ask, root: &Site) -> Vec<String> {
        let project = match ask {
            Ask::Component(address) => {
                let path = address.split('@').next().unwrap_or(address);
                let path = self.component_path(path, root);
                path.ok().and_then(|(path, _)| {
                    let parsed = format!("{path}@x");
                    Some(Component::parse(&parsed)?.project.to_owned())
                })
            }
            Ask::Project { project, .. } => self.expand(project, root).ok(),
            _ => None,
        };
        project.map_or_else(Vec::new, |project| self.tags_of(&project, root))
    }

    pub fn tags_of(&mut self, project: &str, root: &Site) -> Vec<String> {
        let host = root.repo.as_ref().and_then(|repo| repo.host());
        let found = self.repos.find(project, host, None);
        let mut tags = found.map_or_else(Vec::new, |found| found.repo.git.ref_names(RefKind::Tag));
        tags.extend(self.names_of_server(root, Some(project), What::Versions));
        tags.sort_by_cached_key(|tag| std::cmp::Reverse(version_key(tag)));
        tags.dedup();
        tags
    }

    /// What the server says about the project a pipeline is in, as far as it is there.
    pub fn of_server(&mut self, root: &Site, project: Option<&str>, what: What) -> Option<Answer> {
        let own = root.repo.as_ref()?;
        let project = project.or(own.project())?.to_owned();
        let from = Target {
            root: own.root.clone(),
            host: None,
            project,
        };
        self.sent(&from, what).ok()
    }

    /// Tags, branches of a project, environments or projects, as the server has them.
    pub fn names_of_server(
        &mut self,
        root: &Site,
        project: Option<&str>,
        what: What,
    ) -> Vec<String> {
        match self.of_server(root, project, what) {
            Some(Answer::Names(names)) => names,
            _ => Vec::new(),
        }
    }

    /// The variables set in GitLab for the project and its groups. Values are never known.
    pub fn variables_of_server(&mut self, root: &Site) -> Vec<ServerVariable> {
        match self.of_server(root, None, What::Variables) {
            Some(Answer::Variables(variables)) => variables,
            _ => Vec::new(),
        }
    }

    /// Finds everything `ask` names. `from` is the file it is written in, `root` the one the
    /// pipeline starts with, whose project the variables in an address are about.
    pub fn locate(&mut self, ask: &Ask, from: &Site, root: &Site) -> Result<Vec<Located>, Gap> {
        let found = self.locate_plainly(ask, from, root);
        found.map_err(|gap| match (gap, ask) {
            (
                Gap::NoProject {
                    project,
                    server,
                    cut_short,
                    ..
                },
                Ask::Component(written)
                | Ask::Project {
                    project: written, ..
                },
            ) => Gap::NoProject {
                project,
                server,
                resolved: self.resolved(written, root),
                cut_short,
            },
            (gap, _) => gap,
        })
    }

    fn locate_plainly(&mut self, ask: &Ask, from: &Site, root: &Site) -> Result<Vec<Located>, Gap> {
        match ask {
            Ask::Unclear | Ask::Project { file: None, .. } => Err(Gap::Unclear),
            Ask::Remote(address) => Err(Gap::Remote(address.clone())),
            Ask::Template(name) => Err(Gap::Template(name.clone())),
            Ask::Local(path) => {
                let path = self.expand(path, root)?;
                self.local(&path, from)
            }
            Ask::Project {
                project,
                file: Some(file),
                reference,
            } => {
                let (project, file) = (self.expand(project, root)?, self.expand(file, root)?);
                let (site, standing) = self.project(&project, None, reference.as_deref(), root)?;
                let file = self.named(&site, &file, standing)?;
                Ok(vec![file])
            }
            Ask::Component(address) => {
                let (path, version) = address.split_once('@').ok_or(Gap::Unclear)?;
                let (path, is_named) = self.component_path(path, root)?;
                let address = format!("{path}@{version}");
                let component = Component::parse(&address).ok_or(Gap::Unclear)?;
                let host = is_named.then_some(component.host);
                let (site, standing) =
                    self.project(component.project, host, Some(version), root)?;
                let short = format!("templates/{}.yml", component.name);
                let long = format!("templates/{}/template.yml", component.name);
                let file = match self.named(&site, &long, standing.clone()) {
                    Ok(file) => Ok(file),
                    Err(first) => {
                        self.named(&site, &short, standing)
                            .map_err(|second| match first {
                                // As long as one of the two is not known, neither is missing.
                                Gap::Loading | Gap::NotSent { .. } => first,
                                _ => second,
                            })
                    }
                };
                file.map(|file| vec![file])
            }
        }
    }

    fn local(&mut self, path: &str, from: &Site) -> Result<Vec<Located>, Gap> {
        if path.contains('*') {
            let listing = self.try_listing(from)?;
            let pattern = path.trim_start_matches('/');
            let paths: Vec<_> = (listing.iter())
                .filter(|path| is_yaml(path) && matches(pattern, path))
                .cloned()
                .collect();
            let mut found = Vec::new();
            let mut open = None;
            for path in &paths {
                match self.named(from, path, Standing::Beside) {
                    Ok(file) => found.push(file),
                    // Without one of them nobody may say that something is missing.
                    Err(gap @ (Gap::Loading | Gap::NotSent { .. })) => open = Some(gap),
                    Err(_) => {}
                }
            }
            return open.map_or(Ok(found), Err);
        }
        let own = |gap| match gap {
            Gap::NoFile {
                path,
                repo,
                certain,
                ..
            } => Gap::NoFile {
                path,
                repo,
                certain,
                own: true,
            },
            gap => gap,
        };
        let file = self.named(from, path, Standing::Beside).map_err(own)?;
        Ok(vec![file])
    }

    fn named(&mut self, site: &Site, path: &str, standing: Standing) -> Result<Located, Gap> {
        let certain_state = !matches!(standing, Standing::Other { .. } | Standing::Loading { .. });
        match self.read(site, path) {
            Ok(file) => Ok(Located {
                file,
                site: site.clone(),
                path: path.trim_start_matches('/').to_owned(),
                standing,
            }),
            Err(Gap::NoFile {
                path,
                repo,
                certain,
                own,
            }) => Err(Gap::NoFile {
                path,
                repo,
                certain: certain && certain_state,
                own,
            }),
            Err(gap) => Err(gap),
        }
    }

    /// The checkout of `project` in the state `reference` asks for, or the next best.
    pub fn project(
        &mut self,
        project: &str,
        host: Option<&str>,
        reference: Option<&str>,
        root: &Site,
    ) -> Result<(Site, Standing), Gap> {
        let own_host = root
            .repo
            .as_ref()
            .and_then(|repo| repo.host())
            .map(str::to_owned);
        let host = host.map(str::to_ascii_lowercase).or(own_host);
        // The commit the pipeline runs on is what is being edited.
        let current = ["$CI_COMMIT_SHA", "$CI_COMMIT_REF_NAME", "$CI_COMMIT_BRANCH"];
        let is_current =
            reference.is_some_and(|name| current.contains(&&*name.replace(['{', '}'], "")));
        let is_root = |repo: &Repo| root.repo.as_ref().is_some_and(|own| own.root == repo.root);
        if is_current {
            let own = root.repo.as_ref().filter(|own| {
                own.project()
                    .is_some_and(|name| name.eq_ignore_ascii_case(project.trim_matches('/')))
            });
            if own.is_some() {
                return Ok((root.clone(), Standing::Beside));
            }
        }
        let reference = match reference {
            Some(name) if !is_current => Some(self.expand(name, root)?),
            _ => None,
        };
        let project = project.trim_matches('/');
        let own_root = root.repo.as_ref().map(|own| own.root.clone());
        let is_known = self.repos.find(project, None, None).is_some();
        if let (false, Some(root)) = (is_known, &own_root) {
            self.repos.look_beside(root, project);
        }
        let given = root.repo.as_ref().and_then(|repo| repo.host());
        let from = own_root.map(|root| Target {
            root,
            host: host.clone().filter(|host| given != Some(host.as_str())),
            project: project.to_owned(),
        });
        let branch = reference
            .as_deref()
            .map(|name| name.trim_start_matches("refs/heads/"));
        let found = (self.repos.find(project, host.as_deref(), branch))
            .or_else(|| {
                let own = root.repo.as_ref()?;
                self.repos.find_behind(project, own, branch)
            })
            .or_else(|| self.repos.by_folder(project));
        let Some(found) = found else {
            return self.elsewhere(from, project, reference);
        };
        let repo = if is_root(&found.repo) {
            root.repo.clone().unwrap_or(found.repo)
        } else {
            found.repo
        };
        let (at, standing) = self.state(&repo, reference.clone());
        let is_behind = found.behind.is_some();
        let standing = match standing {
            Standing::Other { .. } => standing,
            _ if found.by_folder => Standing::Other {
                wanted: project.to_owned(),
                why: format!(
                    "the checkout in {} has no remote, so only the name of the folder speaks for it",
                    code(&repo.root.display().to_string())
                ),
            },
            _ if found.behind.is_some() => Standing::Other {
                wanted: project.to_owned(),
                why: format!(
                    "the address of the checkout has {} in front of the project. If that is where \
                     your GitLab is and not a group, sign in to it, and it is known",
                    code(&found.behind.unwrap_or_default())
                ),
            },
            _ if found.other_host => Standing::Other {
                wanted: host.unwrap_or_default(),
                why: format!(
                    "the checkout names another server, {}",
                    repo.host().unwrap_or("none")
                ),
            },
            standing => standing,
        };
        let may_differ = found.other_host || found.by_folder || is_behind;
        // The newest release this machine knows may not be the newest there is.
        let is_partial = matches!(&standing, Standing::Fetched { name, .. }
            if reference.as_ref().is_some_and(|wanted| !names(wanted, name)));
        if let (true, Some(from)) = (
            is_partial || matches!(standing, Standing::Other { .. }),
            from,
        ) {
            return Ok(self.or_served((&repo, may_differ), from, reference, at, standing));
        }
        let site = Site {
            root: repo.root.clone(),
            repo: Some(repo),
            at,
        };
        Ok((site, standing))
    }

    /// A project that is not on this machine, as the server has it.
    fn elsewhere(
        &mut self,
        from: Option<Target>,
        project: &str,
        reference: Option<String>,
    ) -> Result<(Site, Standing), Gap> {
        let cut_short = self.repos.cut_short;
        let missing = |server: String| Gap::NoProject {
            project: project.to_owned(),
            server,
            resolved: Vec::new(),
            cut_short,
        };
        if self.is_looking {
            return Err(Gap::Loading);
        }
        let from = from.ok_or_else(|| missing(String::new()))?;
        let wanted = reference
            .clone()
            .unwrap_or_else(|| "the default branch".to_owned());
        match self.sent(&from, What::Version(reference)) {
            Ok(Answer::Version { commit, name }) => {
                Ok((served_site(None, from, commit), Standing::Served { name }))
            }
            Ok(_) => Err(Gap::NotSent {
                project: project.to_owned(),
                why: format!("The GitLab server has no version {}.", code(&wanted)),
            }),
            Err(Gap::NotSent { why, .. }) => Err(missing(why)),
            Err(gap) => Err(gap),
        }
    }

    /// The state the server names, if it can say better than this machine. The checkout
    /// `may_differ` from the project if its address does not say that it is the same.
    fn or_served(
        &mut self,
        (repo, may_differ): (&Arc<Repo>, bool),
        from: Target,
        reference: Option<String>,
        at: At,
        standing: Standing,
    ) -> (Site, Standing) {
        let site = |at| Site {
            root: repo.root.clone(),
            repo: Some(Arc::clone(repo)),
            at,
        };
        let answer = self.sent(&from, What::Version(reference));
        let standing = match (answer, standing) {
            (Ok(Answer::Version { commit, name }), standing) => {
                let is_here = self.commit(repo, &commit).is_some();
                // Whoever works on the branch that is meant sees their own changes.
                let branch = repo.git.branch().filter(|branch| *branch == name);
                if let Some(branch) = branch.filter(|_| is_here || !may_differ) {
                    return (site(At::Working), Standing::CheckedOut { branch });
                }
                // What is here needs no network, not even the next time.
                if is_here {
                    let kind = match standing {
                        Standing::Fetched { kind, .. } => kind,
                        _ => RefKind::Commit,
                    };
                    return (site(At::Commit(commit)), Standing::Fetched { name, kind });
                }
                let site = served_site(Some(Arc::clone(repo)), from, commit);
                return (site, Standing::Served { name });
            }
            (Err(Gap::Loading), Standing::Other { wanted, .. }) => Standing::Loading { wanted },
            (Ok(_), Standing::Other { wanted, why }) => Standing::Other {
                wanted,
                why: format!("{why}. The GitLab server does not have it either"),
            },
            (Err(Gap::NotSent { why: server, .. }), Standing::Other { wanted, why })
                if !server.is_empty() =>
            {
                let why = format!("{why}. {}", server.trim_end_matches('.'));
                Standing::Other { wanted, why }
            }
            (_, standing) => standing,
        };
        (site(at), standing)
    }

    /// Replaces the variables GitLab knows before a pipeline exists. The error names the first
    /// one whose value is not known here.
    pub fn expand(&self, text: &str, root: &Site) -> Result<String, Gap> {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(at) = rest.find('$') {
            out.push_str(&rest[..at]);
            rest = &rest[at + 1..];
            let braced = rest.strip_prefix('{');
            let name = braced.unwrap_or(rest);
            let length = name
                .bytes()
                .take_while(|&byte| byte == b'_' || byte.is_ascii_alphanumeric());
            let (name, after) = name.split_at(length.count());
            if name.is_empty() {
                out.push('$');
                continue;
            }
            rest = if braced.is_some() {
                after.strip_prefix('}').unwrap_or(after)
            } else {
                after
            };
            let value = self.value_of(name, root);
            out.push_str(&value.ok_or_else(|| Gap::Variable(name.to_owned()))?);
        }
        out.push_str(rest);
        Ok(out)
    }

    /// The variables in a text with their values, where those are known here.
    fn resolved(&self, text: &str, root: &Site) -> Vec<(String, String)> {
        let names = variables_in(text).into_iter();
        let known = names.filter_map(|name| Some((name.to_owned(), self.value_of(name, root)?)));
        known.collect()
    }

    /// The value of a variable, as far as this machine can know it.
    pub fn value_of(&self, name: &str, root: &Site) -> Option<String> {
        if let Some(value) = self
            .settings
            .variables
            .get(name)
            .and_then(|known| known.value.clone())
        {
            return Some(value);
        }
        let repo = root.repo.as_ref()?;
        let path = repo.project();
        match name {
            "CI_SERVER_FQDN" => repo.server(),
            "CI_SERVER_HOST" => repo
                .host()
                .map(|host| host.split(':').next().unwrap_or(host).to_owned()),
            "CI_PROJECT_PATH" => path.map(str::to_owned),
            "CI_PROJECT_NAME" => path?.rsplit('/').next().map(str::to_owned),
            "CI_PROJECT_NAMESPACE" => path?.rsplit_once('/').map(|(group, _)| group.to_owned()),
            "CI_PROJECT_ROOT_NAMESPACE" => path?.split('/').next().map(str::to_owned),
            "CI_DEFAULT_BRANCH" => repo.git.default_branch(),
            _ => None,
        }
    }

    /// The paths of the YAML files of a repository in the state of `site`.
    pub fn listing(&mut self, site: &Site) -> Listing {
        self.try_listing(site).unwrap_or_default()
    }

    fn try_listing(&mut self, site: &Site) -> Result<Listing, Gap> {
        if let At::Server { from, commit } = &site.at {
            let commit = commit.clone();
            let mut paths = match self.sent(from, What::Files { commit })? {
                Answer::Files(paths) => paths,
                _ => Vec::new(),
            };
            paths.retain(|path| is_yaml(path));
            paths.sort();
            return Ok(Arc::new(paths));
        }
        if let (At::Commit(id), Some(repo)) = (&site.at, &site.repo) {
            return Ok(self.commit(repo, id).unwrap_or_default());
        }
        let mut paths = Vec::new();
        yaml_files(&site.root, "", 0, &mut paths);
        paths.sort();
        Ok(Arc::new(paths))
    }

    fn commit(&mut self, repo: &Repo, id: &str) -> Option<Listing> {
        let key = (repo.root.clone(), id.to_owned());
        let listing = self.commits.entry(key).or_insert_with(|| {
            let mut paths = repo.git.files(id).ok()?;
            paths.retain(|path| is_yaml(path));
            paths.sort();
            Some(Arc::new(paths))
        });
        listing.clone()
    }

    /// Which state of a repository to read for `reference`, and how that relates to what was
    /// asked.
    fn state(&mut self, repo: &Repo, reference: Option<String>) -> (At, Standing) {
        let key = (repo.root.clone(), reference);
        if let Some((when, at, standing)) = self.states.get(&key) {
            if when.elapsed() < STATE_KEPT {
                return (at.clone(), standing.clone());
            }
        }
        let (at, standing) = match wanted_state(&repo.git, key.1.as_deref()) {
            // Git may be missing, or the commit left out when the repository was cloned.
            (At::Commit(id), Standing::Fetched { name, .. })
                if self.commit(repo, &id).is_none() =>
            {
                let why = "Git could not read it, so this is what is in the folder now".to_owned();
                (At::Working, Standing::Other { wanted: name, why })
            }
            found => found,
        };
        self.states
            .insert(key, (Instant::now(), at.clone(), standing.clone()));
        (at, standing)
    }

    /// The components of a repository: name and file.
    pub fn components(&mut self, site: &Site) -> Vec<(String, String)> {
        let listing = self.listing(site);
        let components = listing.iter().filter_map(|path| {
            let inside = path.strip_prefix("templates/")?;
            let name = match inside.split_once('/') {
                Some((name, "template.yml")) => name,
                Some(_) => return None,
                None => inside.strip_suffix(".yml")?,
            };
            Some((name.to_owned(), path.clone()))
        });
        components.collect()
    }
}

/// The names of the variables in a text.
pub fn variables_in(text: &str) -> Vec<&str> {
    let is_name = |c: char| c == '_' || c.is_ascii_alphanumeric();
    text.split('$')
        .skip(1)
        .map(|part| part.trim_start_matches('{'))
        .map(|part| part.split(|c| !is_name(c)).next().unwrap_or(""))
        .collect()
}

/// Whether `found` is the very tag, branch or commit that was asked for.
fn names(wanted: &str, found: &str) -> bool {
    let bare = wanted
        .strip_prefix("refs/heads/")
        .or(wanted.strip_prefix("refs/tags/"));
    wanted == found || bare == Some(found)
}

fn served_site(repo: Option<Arc<Repo>>, from: Target, commit: String) -> Site {
    Site {
        repo,
        // No folder: two versions of a project are two places.
        root: PathBuf::from(format!("{}@{commit}", from.project)),
        at: At::Server { from, commit },
    }
}

fn wanted_state(git: &Git, reference: Option<&str>) -> (At, Standing) {
    let checked_out = git.branch();
    let Some(name) = reference
        .map(str::to_owned)
        .or_else(|| git.default_branch())
    else {
        // Without a remote to ask, the usual names are taken for the default branch.
        return match checked_out {
            Some(branch) if ["main", "master"].contains(&branch.as_str()) => {
                (At::Working, Standing::CheckedOut { branch })
            }
            _ => (
                At::Working,
                Standing::Other {
                    wanted: "the default branch".to_owned(),
                    why: "this repository does not say which branch that is".to_owned(),
                },
            ),
        };
    };
    let plain = name.trim_start_matches("refs/heads/");
    let found = git.resolve(&name);
    let is_tag = found
        .as_ref()
        .is_some_and(|found| found.kind == RefKind::Tag);
    if !is_tag && checked_out.as_deref() == Some(plain) {
        let branch = plain.to_owned();
        return (At::Working, Standing::CheckedOut { branch });
    }
    let found = found.map(|found| (found, name.clone())).or_else(|| {
        let tag = newest(&git.ref_names(RefKind::Tag), &name)?;
        Some((git.resolve(&tag)?, tag))
    });
    if let Some((found, name)) = found {
        let kind = found.kind;
        return (At::Commit(found.commit), Standing::Fetched { name, kind });
    }
    let instead = checked_out.map_or_else(
        || "what is in the folder now".to_owned(),
        |branch| format!("`{branch}`, which is checked out"),
    );
    let why = format!("it is not in the local repository, so this is {instead}");
    (At::Working, Standing::Other { wanted: name, why })
}

/// The newest released version that `1`, `1.2` or `~latest` stands for.
pub fn newest(tags: &[String], wanted: &str) -> Option<String> {
    let numbers = |text: &str| -> Option<Vec<u64>> {
        text.split('.').map(|part| part.parse().ok()).collect()
    };
    let start = if wanted == "~latest" {
        Vec::new()
    } else {
        numbers(wanted)?
    };
    let versions = tags.iter().filter_map(|tag| {
        let version = numbers(tag.strip_prefix('v').unwrap_or(tag))?;
        (version.len() == 3 && version.starts_with(&start)).then_some((version, tag))
    });
    versions.max().map(|(_, tag)| tag.clone())
}

/// The parts of a path inside a repository, or `None` if it leaves it.
fn inside(path: &str) -> Option<Vec<&str>> {
    let parts = path
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".");
    // On Windows, a backslash or a drive would make a different path of one part.
    let parts =
        parts.map(|part| (part != ".." && !part.contains(['\\', ':', '\0'])).then_some(part));
    parts.collect()
}

fn is_yaml(path: &str) -> bool {
    let extension = Path::new(path).extension();
    extension.is_some_and(|end| end.eq_ignore_ascii_case("yml") || end.eq_ignore_ascii_case("yaml"))
}

/// Links are not followed: they may lead anywhere.
pub(crate) fn yaml_files(folder: &Path, prefix: &str, depth: usize, paths: &mut Vec<String>) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        if paths.len() >= MAX_LISTED {
            return;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = format!("{prefix}{name}");
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => {
                let skip = name == ".git" || name == "node_modules" || depth == MAX_FOLDER_DEPTH;
                if !skip {
                    yaml_files(&entry.path(), &format!("{path}/"), depth + 1, paths);
                }
            }
            Ok(kind) if kind.is_file() && is_yaml(&name) => paths.push(path),
            _ => {}
        }
    }
}

/// GitLab's wildcards: `*` stays inside a folder, `**` does not.
fn matches(pattern: &str, path: &str) -> bool {
    // Remembers where the last star of each kind may try again, so the work stays bounded.
    let (pattern, path) = (pattern.as_bytes(), path.as_bytes());
    let mut reachable = vec![false; path.len() + 1];
    reachable[0] = true;
    let mut at = 0;
    while at < pattern.len() {
        let star = pattern[at] == b'*';
        let deep = star && pattern.get(at + 1) == Some(&b'*');
        let mut next = vec![false; path.len() + 1];
        for place in 0..=path.len() {
            if star {
                let more = place > 0 && next[place - 1] && (deep || path[place - 1] != b'/');
                next[place] = reachable[place] || more;
            } else {
                next[place] = place > 0 && reachable[place - 1] && path[place - 1] == pattern[at];
            }
        }
        reachable = next;
        at += if deep { 2 } else { 1 };
    }
    reachable[path.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcards_match_as_gitlab_documents_them() {
        let cases = [
            ("configs/*.yml", "configs/a.yml", true),
            ("configs/*.yml", "configs/sub/a.yml", false),
            ("configs/**.yml", "configs/a.yml", true),
            ("configs/**.yml", "configs/sub/a.yml", true),
            ("configs/**/*.yml", "configs/a.yml", false),
            ("configs/**/*.yml", "configs/sub/deep/a.yml", true),
            ("*.yml", "a.yaml", false),
        ];
        for (pattern, path, expected) in cases {
            assert_eq!(matches(pattern, path), expected, "{pattern} {path}");
        }
    }

    #[test]
    fn a_partial_version_means_the_newest_release() {
        let tags = [
            "1.0.0",
            "1.10.0",
            "1.2.0",
            "v2.0.0",
            "2.1.0-rc.1",
            "nightly",
        ];
        let tags = tags.map(str::to_owned);
        assert_eq!(newest(&tags, "1").as_deref(), Some("1.10.0"));
        assert_eq!(newest(&tags, "1.2").as_deref(), Some("1.2.0"));
        assert_eq!(newest(&tags, "~latest").as_deref(), Some("v2.0.0"));
        assert_eq!(newest(&tags, "3"), None);
        assert_eq!(newest(&tags, "main"), None);
    }

    #[test]
    fn a_path_stays_in_its_repository() {
        assert_eq!(inside("/ci/./a.yml"), Some(vec!["ci", "a.yml"]));
        for path in ["../a.yml", "ci/../../a.yml", "..\\a.yml", "C:/a.yml"] {
            assert_eq!(inside(path), None, "{path}");
        }
    }

    #[test]
    fn a_component_address_has_four_parts() {
        let parsed = Component::parse("git.example.com/a/b/c/lint@1.0").unwrap();
        assert_eq!((parsed.host, parsed.project), ("git.example.com", "a/b/c"));
        assert_eq!((parsed.name, parsed.version), ("lint", "1.0"));
        for text in [
            "",
            "a/b@1",
            "git.example.com/a/b/c",
            "git.example.com/a/b/c@",
        ] {
            assert_eq!(Component::parse(text), None, "{text}");
        }
    }
}
