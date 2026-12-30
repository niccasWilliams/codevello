//! Keeps what was read of the repositories on this machine.
//!
//! Hundreds of repositories have thousands of files. They are read once; afterwards a question
//! only looks whether any of them changed since.

use crate::environment::PrivateRules;
use crate::facts::Facts;
use crate::packages::{self, Ecosystem};
use crate::uses::{Raw, Target};
use codevello_gitlab::images::{registry, DOCKER_HUB};
use codevello_gitlab::include::Workspace;
use codevello_gitlab::repos::Repos;
use codevello_terraform::source::PUBLIC_REGISTRY;
use std::collections::{BTreeMap, HashMap};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Instant;

/// Repositories kept; beyond it those not asked about last are read again.
const MAX_KEPT: usize = 3_000;
const MAX_THREADS: usize = 8;
/// Pipelines kept put together, each for one repository.
const MAX_WORKSPACES: usize = 6;

/// What to look at.
#[derive(Debug, Clone, Default)]
pub struct Look {
    /// The folder the user works in; the repository around it counts.
    pub cwd: PathBuf,
    /// Folders to find repositories in, if the user named some.
    pub folders: Vec<PathBuf>,
}

type Workspaces = HashMap<PathBuf, (Instant, Arc<Mutex<Workspace>>)>;

#[derive(Default)]
pub struct Index {
    facts: Mutex<HashMap<PathBuf, Arc<Facts>>>,
    workspaces: Mutex<Workspaces>,
}

/// All that is known at one moment. Answers made from the same one agree with each other.
#[derive(Clone)]
pub struct Snapshot {
    pub(crate) own: Arc<Facts>,
    /// One checkout of every project, the own one among them.
    pub(crate) all: Vec<Arc<Facts>>,
    pub(crate) cut_short: bool,
    by_project: HashMap<String, Vec<usize>>,
    by_package: HashMap<(Ecosystem, String), usize>,
    image_tags: HashMap<String, Vec<String>>,
    /// By the last part of the path of a project.
    by_name: HashMap<String, Vec<usize>>,
    provider_versions: HashMap<String, Vec<String>>,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether two servers are the same one. What nobody knows is no reason to tell two apart.
pub(crate) fn is_same_host(a: Option<&str>, b: Option<&str>) -> bool {
    let without_port = |host: &str| host.split(':').next().unwrap_or(host).to_ascii_lowercase();
    match (a, b) {
        (Some(a), Some(b)) => without_port(a) == without_port(b),
        _ => true,
    }
}

/// Whether a remote may go to `host` by another name: an alias out of the settings of SSH has no
/// dot, and some servers have a name of their own for SSH, such as `ssh.git.example.com`.
pub(crate) fn may_be_same_host(remote: Option<&str>, host: Option<&str>) -> bool {
    let (Some(remote), Some(wanted)) = (remote, host) else {
        return true;
    };
    let is_below = |one: &str, other: &str| {
        one.strip_suffix(other)
            .is_some_and(|before| before.ends_with('.'))
    };
    is_same_host(Some(remote), Some(wanted))
        || !remote.contains('.')
        || !wanted.contains('.')
        || is_below(remote, wanted)
        || is_below(wanted, remote)
}

fn home() -> Option<PathBuf> {
    let home = env::var_os("HOME").or_else(|| env::var_os("USERPROFILE"));
    home.and_then(|home| dunce::canonicalize(home).ok())
}

/// The repository `folder` is in, or the folder itself.
pub(crate) fn root_of(folder: &Path) -> PathBuf {
    let home = home();
    // Some keep the settings in their home directory in Git. That is not what a project in there
    // belongs to.
    let is_home = |at: &Path| at != folder && home.as_deref() == Some(at);
    let mut folders = folder.ancestors().filter(|at| !is_home(at));
    let root = folders.find(|folder| folder.join(".git").exists());
    root.unwrap_or(folder).to_owned()
}

/// Where the other repositories of the user are most likely to be.
fn search_in(own: &Facts, private: &PrivateRules, asked: &[PathBuf]) -> Vec<PathBuf> {
    if !asked.is_empty() {
        return asked.to_vec();
    }
    let home = home();
    // Everything a person has is too much to look through on a click.
    let is_too_wide = |folder: &Path| {
        folder.parent().is_none() || home.as_ref().is_some_and(|home| home.starts_with(folder))
    };
    let mut folders: Vec<PathBuf> = Vec::new();
    let named = private.outermost(&own.root);
    folders.extend(
        named
            .filter(|folder| !is_too_wide(folder))
            .map(Path::to_owned),
    );
    // `work/platform/ci-modules` is a checkout of `platform/ci-modules`: the rest is in `work`.
    let mut above = own.root.parent();
    if let (Some(project), Some(name)) = (own.project(), own.root.file_name()) {
        let mut groups = project.rsplit('/');
        if groups
            .next()
            .is_some_and(|last| name.eq_ignore_ascii_case(last))
        {
            for group in groups {
                let Some(folder) = above.filter(|folder| {
                    folder
                        .file_name()
                        .is_some_and(|name| name.eq_ignore_ascii_case(group))
                }) else {
                    break;
                };
                above = folder.parent();
            }
        }
    }
    let near = own.root.parent();
    let above = above.filter(|folder| !is_too_wide(folder)).or(near);
    match above {
        Some(folder) if !is_too_wide(folder) => folders.push(folder.to_owned()),
        // Beside each other in the home directory: only the neighbours themselves.
        Some(folder) => {
            let entries = fs::read_dir(folder).into_iter().flatten().flatten();
            let entries = entries.map(|entry| entry.path());
            folders.extend(entries.filter(|path| path.join(".git").exists()).take(500));
        }
        None => {}
    }
    folders
}

impl Index {
    /// Looks at the repository around `look.cwd` and all others that can be found.
    pub fn look(&self, look: &Look, private: &PrivateRules) -> Snapshot {
        let own = self.own(&look.cwd);
        let folders = search_in(&own, private, &look.folders);
        self.gather(own, &folders)
    }

    /// Looks at everything below `folder`.
    pub fn look_below(&self, cwd: &Path, folder: &Path) -> Snapshot {
        let own = self.own(cwd);
        self.gather(own, &[folder.to_owned()])
    }

    /// The repository around `cwd` alone.
    pub fn own(&self, cwd: &Path) -> Arc<Facts> {
        self.single(&root_of(cwd))
    }

    fn single(&self, root: &Path) -> Arc<Facts> {
        let mut kept = locked(&self.facts);
        let known = kept.get(root).filter(|facts| facts.stamps.still_hold());
        if let Some(facts) = known {
            return Arc::clone(facts);
        }
        let facts = Arc::new(Facts::read(root));
        kept.insert(root.to_owned(), Arc::clone(&facts));
        facts
    }

    fn gather(&self, own: Arc<Facts>, folders: &[PathBuf]) -> Snapshot {
        let repos = Repos::discover(folders, &BTreeMap::new());
        // Two questions at once wait for each other instead of reading everything twice.
        let mut kept = locked(&self.facts);
        let work: Vec<_> = (repos.all().iter())
            .filter(|repo| repo.root != own.root && !repo.git.is_worktree())
            .map(|repo| (repo, kept.get(&repo.root)))
            .collect();
        let threads = thread::available_parallelism().map_or(1, std::num::NonZero::get);
        let threads = threads.clamp(1, MAX_THREADS);
        let part = work.len().div_ceil(threads).max(1);
        let mut read: Vec<Arc<Facts>> = Vec::with_capacity(work.len());
        thread::scope(|scope| {
            let parts = work.chunks(part).map(|part| {
                scope.spawn(move || {
                    let facts = part.iter().map(|(repo, known)| match known {
                        Some(facts) if facts.stamps.still_hold() => Arc::clone(facts),
                        _ => Arc::new(Facts::of(&repo.root, Some(Arc::clone(repo)))),
                    });
                    facts.collect::<Vec<_>>()
                })
            });
            let running: Vec<_> = parts.collect();
            // A repository that brings the reader down is left out, and the others are shown.
            read.extend(
                running
                    .into_iter()
                    .filter_map(|part| part.join().ok())
                    .flatten(),
            );
        });
        if kept.len() + read.len() > MAX_KEPT {
            kept.clear();
        }
        for facts in &read {
            kept.insert(facts.root.clone(), Arc::clone(facts));
        }
        drop(kept);
        Snapshot::new(own, read, repos.cut_short)
    }

    /// The files of the pipeline of `root`, kept for the next question. Reading them out of Git
    /// takes a process each.
    pub(crate) fn workspace(&self, root: &Path) -> Arc<Mutex<Workspace>> {
        let mut kept = locked(&self.workspaces);
        if !kept.contains_key(root) && kept.len() >= MAX_WORKSPACES {
            let oldest = kept.iter().min_by_key(|(_, (used, _))| *used);
            if let Some(oldest) = oldest.map(|(root, _)| root.clone()) {
                kept.remove(&oldest);
            }
        }
        let entry = kept
            .entry(root.to_owned())
            .or_insert_with(|| (Instant::now(), Arc::default()));
        entry.0 = Instant::now();
        Arc::clone(&entry.1)
    }
}

/// What the lock file holds, and whole versions that are written. The `4.1` of `~> 4.1` need not
/// be one that was ever released.
fn versions_named(raw: &Raw) -> Vec<String> {
    let held = raw.lock.as_ref().and_then(|lock| lock.held.clone());
    let written = raw.written.as_deref().unwrap_or_default().split(',');
    let written = written
        .map(str::trim)
        .filter(|clause| !clause.starts_with(['<', '!']))
        .map(|clause| clause.trim_start_matches(|c: char| !c.is_ascii_digit()))
        .filter(|version| version.split('.').count() > 2);
    held.into_iter().chain(written.map(str::to_owned)).collect()
}

impl Snapshot {
    fn new(own: Arc<Facts>, others: Vec<Arc<Facts>>, cut_short: bool) -> Self {
        let mut seen = std::collections::HashSet::new();
        let mut all = vec![Arc::clone(&own)];
        all.extend(others);
        // Of two checkouts of a project the first one counts, and the own one comes first.
        all.retain(|facts| seen.insert(facts.id()));
        let mut by_project: HashMap<String, Vec<usize>> = HashMap::new();
        let mut by_package = HashMap::new();
        let mut image_tags: HashMap<String, Vec<String>> = HashMap::new();
        let mut by_name: HashMap<String, Vec<usize>> = HashMap::new();
        let mut provider_versions: HashMap<String, Vec<String>> = HashMap::new();
        for (place, facts) in all.iter().enumerate() {
            if let Some(repo) = &facts.repo {
                let mut paths: Vec<_> = (repo.projects.iter())
                    .map(|project| project.path.to_ascii_lowercase())
                    .collect();
                paths.dedup();
                for path in paths {
                    let name = path.rsplit('/').next().unwrap_or_default().to_owned();
                    by_name.entry(name).or_default().push(place);
                    by_project.entry(path).or_default().push(place);
                }
            }
            for one in &facts.published {
                let key = (one.ecosystem, packages::key(one.ecosystem, &one.name));
                by_package.entry(key).or_insert(place);
            }
            for raw in &facts.uses {
                if let Target::Provider { source } = &raw.target {
                    let versions = provider_versions.entry(source.clone()).or_default();
                    for version in versions_named(raw) {
                        if !versions.contains(&version) {
                            versions.push(version);
                        }
                    }
                }
                if let (Target::Image { address }, Some(tag)) = (&raw.target, &raw.written) {
                    let tags = image_tags.entry(address.clone()).or_default();
                    if !tag.contains(['$', '@'])
                        && !tag.starts_with("sha256:")
                        && !tags.contains(tag)
                    {
                        tags.push(tag.clone());
                    }
                }
            }
        }
        Self {
            cut_short: cut_short || all.iter().any(|facts| facts.cut_short),
            own,
            all,
            by_project,
            by_package,
            image_tags,
            by_name,
            provider_versions,
        }
    }

    pub fn own(&self) -> &Facts {
        &self.own
    }

    /// The checkout a use leads to. One on another host counts only if there is no better:
    /// often it is the same server under the name it has for SSH.
    pub(crate) fn target(&self, from: &Facts, raw: &Raw) -> Option<&Facts> {
        if let Target::Package { ecosystem, key } = &raw.target {
            let place = *self.by_package.get(&(*ecosystem, key.clone()))?;
            let found = &self.all[place];
            return (found.root != from.root).then_some(&**found);
        }
        if let Target::Module { .. } = &raw.target {
            return self.module_project(&raw.target);
        }
        let (host, path) = raw.target.project()?;
        self.project(host, path).map(|facts| &**facts)
    }

    /// The checkout of a project.
    pub(crate) fn project(&self, host: Option<&str>, path: &str) -> Option<&Arc<Facts>> {
        let places = self.by_project.get(&path.to_ascii_lowercase())?;
        let found = places.iter().map(|&place| &self.all[place]);
        let on_host = |facts: &&Arc<Facts>| {
            let projects = facts.repo.iter().flat_map(|repo| &repo.projects);
            let mut projects = projects.filter(|known| known.path.eq_ignore_ascii_case(path));
            host.is_none() || projects.any(|known| Some(known.host.as_str()) == host)
        };
        let near = |facts: &&Arc<Facts>| may_be_same_host(facts.host(), host);
        let best = found.clone().find(on_host);
        best.or_else(|| found.clone().find(near))
    }

    /// The repository that publishes a package.
    pub(crate) fn publisher(&self, ecosystem: Ecosystem, key: &str) -> Option<&Arc<Facts>> {
        let place = self.by_package.get(&(ecosystem, key.to_owned()))?;
        self.all.get(*place)
    }

    /// The repository in exactly this folder.
    pub(crate) fn at(&self, folder: &Path) -> Option<Arc<Facts>> {
        let folder = dunce::canonicalize(folder).ok()?;
        let mut all = self.all.iter().filter(|facts| facts.repo.is_some());
        all.find(|facts| dunce::canonicalize(&facts.root).is_ok_and(|root| root == folder))
            .cloned()
    }

    /// The same as seen from another of the repositories.
    pub fn seen_from(&self, folder: &Path) -> Option<Self> {
        let own = self.at(folder)?;
        Some(Self {
            own,
            ..self.clone()
        })
    }

    /// The project that publishes a module: in GitLab it lies anywhere below the namespace, and
    /// is called like the module, or as the public registry wants it.
    fn module_project(&self, module: &Target) -> Option<&Facts> {
        let Target::Module {
            host,
            namespace,
            name,
            system,
        } = module
        else {
            return None;
        };
        let is_public = host == PUBLIC_REGISTRY;
        let wanted = if is_public {
            "github.com"
        } else {
            host.as_str()
        };
        let below = format!("{}/", namespace.to_ascii_lowercase());
        let names = [name.clone(), format!("terraform-{system}-{name}")];
        let places = names
            .iter()
            .filter_map(|name| self.by_name.get(&name.to_ascii_lowercase()))
            .flatten();
        let found: Vec<(&Facts, bool)> = places
            .filter_map(|&place| {
                let facts = &*self.all[place];
                let projects = facts.repo.iter().flat_map(|repo| &repo.projects);
                let mut projects = projects
                    .filter(|known| known.path.to_ascii_lowercase().starts_with(&below))
                    .peekable();
                projects.peek()?;
                let is_there = projects.any(|known| known.host == wanted);
                let is_near = is_there || may_be_same_host(facts.host(), Some(wanted));
                is_near.then_some((facts, is_there))
            })
            .collect();
        let sure = found.iter().find(|(_, is_there)| *is_there);
        // By another name of the host only if there is no better, as for everything else.
        let found = sure.or(found.first().filter(|_| !is_public));
        found.map(|(facts, _)| *facts)
    }

    /// The versions of a provider that repositories on this machine have.
    pub(crate) fn provider_versions(&self, source: &str) -> &[String] {
        self.provider_versions
            .get(source)
            .map_or(&[], Vec::as_slice)
    }

    /// The checkout of a project on exactly this host: a state on another one is another state.
    pub(crate) fn project_on(&self, host: &str, path: &str) -> Option<&Facts> {
        let places = self.by_project.get(&path.to_ascii_lowercase())?;
        let mut found = places.iter().map(|&place| &*self.all[place]);
        found.find(|facts| facts.host() == Some(host))
    }

    /// The tags local pipelines and Dockerfiles use of an image.
    pub(crate) fn image_tags(&self, address: &str) -> &[String] {
        self.image_tags.get(address).map_or(&[], Vec::as_slice)
    }

    /// The address somebody on this machine names for the image at `path` of a registry of
    /// one's own: the first by name, so that it is the same every time.
    pub(crate) fn image_at(&self, path: &str) -> Option<&str> {
        let addresses = self.image_tags.keys().map(String::as_str);
        let fits = |address: &&str| {
            let (host, rest) = address.split_once('/').unwrap_or(("", address));
            let is_own = registry(address) == Some(host) && host != DOCKER_HUB;
            is_own && rest.eq_ignore_ascii_case(path)
        };
        addresses.filter(fits).min()
    }

    /// The repositories for putting a pipeline together.
    pub(crate) fn repos(&self) -> Repos {
        let mut repos = Repos::default();
        for repo in self.all.iter().filter_map(|facts| facts.repo.as_ref()) {
            repos.add(Arc::clone(repo));
        }
        repos.cut_short = self.cut_short;
        repos
    }
}
