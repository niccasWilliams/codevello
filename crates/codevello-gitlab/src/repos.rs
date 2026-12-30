//! Which GitLab project a local folder is a checkout of.

use crate::git::Git;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};
use url::Url;

/// How deep below a folder repositories are looked for: `root/group/subgroup/…/project`.
const MAX_DEPTH: usize = 6;
/// How deep inside a repository that was itself asked for: some keep their parts beside them.
const MAX_DEPTH_INSIDE: usize = 2;
/// Folders looked at in one search. A home directory by mistake must not take minutes.
const MAX_FOLDERS: usize = 30_000;
/// Folders that hold copies of other people's code and never a checkout one works in.
const SKIPPED: [&str; 4] = ["node_modules", "venv", "__pycache__", "site-packages"];

/// A project as its address names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Project {
    /// In lower case, with the port if the address has one that is not the usual one.
    pub host: String,
    /// `group/subgroup/project`
    pub path: String,
}

impl Project {
    /// Reads `https://`, `ssh://` and `user@host:path` addresses. What was in front of the host,
    /// which may be a password, is dropped here and kept nowhere.
    pub fn from_address(address: &str) -> Option<Self> {
        let address = address.trim();
        let (host, path) = if address.contains("://") {
            let url = Url::parse(address).ok()?;
            if !["https", "http", "ssh", "git", "git+ssh"].contains(&url.scheme()) {
                return None;
            }
            let host = url.host_str()?;
            // The port of SSH says nothing about the address GitLab has in a browser.
            let host = match url.port() {
                Some(port) if url.scheme().starts_with("http") => format!("{host}:{port}"),
                _ => host.to_owned(),
            };
            (host, url.path().to_owned())
        } else {
            let (host, path) = address.split_once(':')?;
            let host = host.rsplit('@').next()?;
            // One letter is a drive on Windows, not a host.
            if host.len() < 2 || host.contains(['/', '\\']) {
                return None;
            }
            (host.to_owned(), path.to_owned())
        };
        let path = path.trim_matches('/');
        let path = path.strip_suffix(".git").unwrap_or(path);
        let named = path.split('/').filter(|part| !part.is_empty()).count();
        (named >= 2 && !host.is_empty()).then(|| Self {
            host: host.to_ascii_lowercase(),
            path: path.to_owned(),
        })
    }
}

/// A GitLab server that is below a path: `https://example.com/gitlab`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerBelow {
    pub host: String,
    /// Without slashes around it.
    pub path: String,
}

#[derive(Debug)]
pub struct Repo {
    pub root: PathBuf,
    pub git: Git,
    /// From the remotes, `origin` first.
    pub projects: Vec<Project>,
    /// The project path a user gave this folder in the settings.
    pub named: Option<String>,
    /// The path its server is below, if that is known.
    pub below: Option<String>,
}

/// The server behind a name that `~/.ssh/config` gives it, if `host` is such a name.
pub fn behind_ssh_name(host: &str) -> Option<String> {
    static CONFIG: LazyLock<String> = LazyLock::new(|| {
        let path = std::env::home_dir().map(|home| home.join(".ssh/config"));
        path.and_then(|path| fs::read_to_string(path).ok())
            .unwrap_or_default()
    });
    host_name_in(&CONFIG, host)
}

/// The first `HostName` of a block for exactly this name. Blocks with patterns are about many
/// servers and say nothing about one.
fn host_name_in(config: &str, host: &str) -> Option<String> {
    let mut is_meant = false;
    for line in config.lines() {
        let mut words = line.split(|c: char| c.is_whitespace() || c == '=');
        let mut words = words.by_ref().filter(|word| !word.is_empty());
        let Some(keyword) = words.next() else {
            continue;
        };
        if keyword.eq_ignore_ascii_case("host") {
            is_meant = words.any(|name| name.eq_ignore_ascii_case(host));
        } else if keyword.eq_ignore_ascii_case("match") {
            is_meant = false;
        } else if is_meant && keyword.eq_ignore_ascii_case("hostname") {
            let name = words.next()?.to_ascii_lowercase();
            // `%h` is the name itself.
            return (!name.contains('%')).then_some(name);
        }
    }
    None
}

/// Whether two names stand for one server. An address for SSH does not name the port the
/// server has in a browser.
fn is_same_server(one: &str, other: &str) -> bool {
    let (name, port) = one.split_once(':').unwrap_or((one, ""));
    let (other_name, other_port) = other.split_once(':').unwrap_or((other, ""));
    name == other_name && (port == other_port || port.is_empty() || other_port.is_empty())
}

/// What stands behind the folder `below` in `path`.
pub fn after<'a>(below: &str, path: &'a str) -> Option<&'a str> {
    let (start, rest) = path.split_at_checked(below.len())?;
    let rest = rest.strip_prefix('/')?;
    start.eq_ignore_ascii_case(below).then_some(rest)
}

impl Repo {
    pub fn open(root: &Path) -> Option<Self> {
        let git = Git::open(root)?;
        let projects = git.remotes().into_iter().filter_map(|remote| {
            let mut project = Project::from_address(&remote.url)?;
            if !remote.url.trim_start().starts_with("http") {
                if let Some(host) = behind_ssh_name(&project.host) {
                    project.host = host;
                }
            }
            Some(project)
        });
        Some(Self {
            root: root.to_owned(),
            projects: projects.collect(),
            named: None,
            below: None,
            git,
        })
    }

    /// Takes the path a server is below out of the projects: only addresses of the web carry it,
    /// and GitLab leaves it out where it names a project.
    #[must_use]
    pub fn on(mut self, servers: &[ServerBelow]) -> Self {
        for project in &mut self.projects {
            let mut servers = servers.iter();
            let Some(server) = servers.find(|one| is_same_server(&one.host, &project.host)) else {
                continue;
            };
            if let Some(path) = after(&server.path, &project.path) {
                project.path = path.to_owned();
            }
            self.below.get_or_insert_with(|| server.path.clone());
        }
        self
    }

    /// The server as `CI_SERVER_FQDN` names it, with the path it is below.
    pub fn server(&self) -> Option<String> {
        let host = self.host()?;
        Some(match &self.below {
            Some(below) => format!("{host}/{below}"),
            None => host.to_owned(),
        })
    }

    /// The repository `path` is in.
    pub fn around(path: &Path) -> Option<Self> {
        path.ancestors().skip(1).find_map(Self::open)
    }

    /// The project path this repository is known by.
    pub fn project(&self) -> Option<&str> {
        let own = self.projects.first().map(|project| project.path.as_str());
        self.named.as_deref().or(own)
    }

    pub fn host(&self) -> Option<&str> {
        self.projects.first().map(|project| project.host.as_str())
    }

    /// What to call it in a sentence.
    pub fn label(&self) -> String {
        let folder = || {
            let name = self.root.file_name().unwrap_or(self.root.as_os_str());
            name.to_string_lossy().into_owned()
        };
        self.project().map_or_else(folder, str::to_owned)
    }
}

/// What a search for a project came to.
#[derive(Debug, Clone)]
pub struct Match {
    pub repo: Arc<Repo>,
    /// The address of the checkout names another server than the one that was looked for. It is
    /// often the same GitLab under its name for SSH, but nothing says so for certain.
    pub other_host: bool,
    /// The checkout has no remote, and only its folder is called like the project.
    pub by_folder: bool,
    /// The address of the checkout has this in front of the project, like that of the repository
    /// that asks: the path of the server, or a group.
    pub behind: Option<String>,
}

#[derive(Debug, Default)]
pub struct Repos {
    all: Vec<Arc<Repo>>,
    by_path: HashMap<String, Vec<usize>>,
    /// The servers below a path that are known.
    servers: Vec<ServerBelow>,
    /// The search ended at a limit, so a project that is missing may be there after all.
    pub cut_short: bool,
}

impl Repos {
    /// Looks through `roots`, and adds the folders the user assigned to a project by hand.
    pub fn discover(roots: &[PathBuf], named: &BTreeMap<String, PathBuf>) -> Self {
        Self::discover_on(roots, named, Vec::new())
    }

    /// The same where some servers are known to be below a path.
    pub fn discover_on(
        roots: &[PathBuf],
        named: &BTreeMap<String, PathBuf>,
        servers: Vec<ServerBelow>,
    ) -> Self {
        let (folders, cut_short) = checkouts(roots);
        let open = |root: &PathBuf| Some(Repo::open(root)?.on(&servers));
        let mut all: Vec<Repo> = folders.iter().filter_map(open).collect();
        for (project, folder) in named {
            let folder = dunce::canonicalize(folder).unwrap_or_else(|_| folder.clone());
            let known = all.iter().position(|repo| repo.root == folder);
            let place = known.or_else(|| {
                all.push(open(&folder)?);
                Some(all.len() - 1)
            });
            if let Some(place) = place {
                all[place].named = Some(project.trim_matches('/').to_owned());
            }
        }
        // Of several checkouts of a project the original one comes before its worktrees.
        all.sort_by_cached_key(|repo| (repo.git.is_worktree(), repo.root.clone()));
        let mut repos = Self {
            servers,
            cut_short,
            ..Self::default()
        };
        for repo in all {
            repos.add(Arc::new(repo));
        }
        repos
    }

    pub fn add(&mut self, repo: Arc<Repo>) {
        let place = self.all.len();
        let paths = repo.projects.iter().map(|project| project.path.as_str());
        let paths: HashSet<_> = (paths.chain(repo.named.as_deref()))
            .map(str::to_ascii_lowercase)
            .collect();
        for path in paths {
            self.by_path.entry(path).or_default().push(place);
        }
        self.all.push(repo);
    }

    pub fn all(&self) -> &[Arc<Repo>] {
        &self.all
    }

    pub fn at(&self, root: &Path) -> Option<&Arc<Repo>> {
        self.all.iter().find(|repo| repo.root == root)
    }

    /// The checkout of `project` on `host`. Among several, one that has `branch` checked out.
    pub fn find(&self, project: &str, host: Option<&str>, branch: Option<&str>) -> Option<Match> {
        let path = project.trim_matches('/').to_ascii_lowercase();
        let places = self.by_path.get(&path)?;
        let mut best: Option<((bool, bool), &Arc<Repo>)> = None;
        for repo in places.iter().map(|&place| &self.all[place]) {
            let by_hand =
                (repo.named.as_deref()).is_some_and(|name| name.eq_ignore_ascii_case(&path));
            let here = by_hand
                || host.is_none()
                || (repo.projects.iter()).any(|known| {
                    known.path.eq_ignore_ascii_case(&path)
                        && host.is_some_and(|host| is_same_server(&known.host, host))
                });
            let checked_out = branch.is_some() && repo.git.branch().as_deref() == branch;
            let rank = (!here, !checked_out);
            if best.as_ref().is_none_or(|(known, _)| rank < *known) {
                best = Some((rank, repo));
            }
        }
        best.map(|((other_host, _), repo)| Match {
            repo: Arc::clone(repo),
            other_host,
            by_folder: false,
            behind: None,
        })
    }

    /// The repository `path` is in.
    pub fn around(&self, path: &Path) -> Option<Arc<Repo>> {
        let repo = Repo::around(path)?;
        // The one from the search knows the name given to it in the settings.
        let known = self.at(&repo.root).cloned();
        Some(known.unwrap_or_else(|| Arc::new(repo.on(&self.servers))))
    }

    /// The checkout of `project` whose address has the same folder in front of it as that of
    /// `own`. It is the path of the server if GitLab is below one, which no address says.
    pub fn find_behind(&self, project: &str, own: &Repo, branch: Option<&str>) -> Option<Match> {
        // Whether the server is below a path is known.
        if own.below.is_some() {
            return None;
        }
        let first = own.projects.first()?;
        let behind = first.path.split('/').next()?;
        let path = format!("{behind}/{}", project.trim_matches('/'));
        let found = self.find(&path, Some(&first.host), branch)?;
        (!found.other_host).then(|| Match {
            behind: Some(behind.to_owned()),
            ..found
        })
    }

    /// A checkout without a remote whose folder is called like the project.
    pub fn by_folder(&self, project: &str) -> Option<Match> {
        let name = project.rsplit('/').next()?;
        let mut found = self.all.iter().filter(|repo| {
            let folder = repo.root.file_name().unwrap_or_default();
            repo.project().is_none() && folder.eq_ignore_ascii_case(name)
        });
        // Of two, nobody can say which one is meant.
        let repo = found.next().filter(|_| found.next().is_none())?;
        Some(Match {
            repo: Arc::clone(repo),
            other_host: false,
            by_folder: true,
            behind: None,
        })
    }

    /// Looks for a checkout of `project` where people who keep one beside the other have it:
    /// next to the repository at `root`, or in the folders of its group. Only names that fit are
    /// tried, and a checkout counts only if its remote names the project.
    pub fn look_beside(&mut self, root: &Path, project: &str) -> bool {
        let project = project.trim_matches('/');
        let parts: Vec<&str> = project.split('/').collect();
        if parts
            .iter()
            .any(|part| part.is_empty() || part.starts_with('.'))
        {
            return false;
        }
        for above in root.ancestors().skip(1).take(MAX_DEPTH) {
            for first in 0..parts.len() {
                let folder =
                    (parts[first..].iter()).fold(above.to_owned(), |at, part| at.join(part));
                if self.at(&folder).is_some() || !folder.join(".git").exists() {
                    continue;
                }
                let is_meant = |repo: &Repo| {
                    let mut known = repo.projects.iter().map(|known| known.path.as_str());
                    known.any(|path| {
                        // The server may be below a path.
                        let behind = path.split_once('/').map_or("", |(_, behind)| behind);
                        [path, behind]
                            .iter()
                            .any(|path| path.eq_ignore_ascii_case(project))
                    })
                };
                let repo = Repo::open(&folder).map(|repo| repo.on(&self.servers));
                let repo = repo.filter(is_meant);
                if let Some(repo) = repo {
                    self.add(Arc::new(repo));
                    return true;
                }
            }
        }
        false
    }
}

/// The folders below `roots` that hold a checkout. Links are not followed, and a checkout that
/// was found on the way is not searched for further ones inside it.
fn checkouts(roots: &[PathBuf]) -> (Vec<PathBuf>, bool) {
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    let mut waiting: VecDeque<(PathBuf, usize)> = VecDeque::new();
    for root in roots {
        let Ok(root) = dunce::canonicalize(root) else {
            continue;
        };
        // A folder inside a repository stands for the repository as well.
        let around = root
            .ancestors()
            .skip(1)
            .find(|folder| folder.join(".git").exists());
        found.extend(around.map(Path::to_owned));
        waiting.push_back((root, 0));
    }
    let mut looked_at = 0;
    while let Some((folder, depth)) = waiting.pop_front() {
        if !seen.insert(folder.clone()) {
            continue;
        }
        looked_at += 1;
        if looked_at > MAX_FOLDERS {
            return (found, true);
        }
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        let entries: Vec<_> = entries.flatten().collect();
        let mut below = depth + 1;
        if entries.iter().any(|entry| entry.file_name() == ".git") {
            found.push(folder);
            if depth > 0 {
                continue;
            }
            below = MAX_DEPTH - MAX_DEPTH_INSIDE + 1;
        }
        if below > MAX_DEPTH {
            continue;
        }
        for entry in entries {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let is_folder = entry.file_type().is_ok_and(|kind| kind.is_dir());
            if is_folder && !name.starts_with('.') && !SKIPPED.contains(&&*name) {
                waiting.push_back((entry.path(), below));
            }
        }
    }
    found.sort();
    found.dedup();
    (found, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_for_ssh_leads_to_the_server() {
        let config = "Host *\n  User git\nHost work other\n  Port 2222\n  HostName Git.Example.com\n\
                      Host=git.example.org\n  HostName=ssh.example.org\nHost gl\n  HostName %h.example.net\n";
        assert_eq!(
            host_name_in(config, "work").as_deref(),
            Some("git.example.com")
        );
        let other = host_name_in(config, "git.example.org");
        assert_eq!(other.as_deref(), Some("ssh.example.org"));
        assert_eq!(host_name_in(config, "gl"), None);
        assert_eq!(host_name_in(config, "elsewhere"), None);
    }

    #[test]
    fn a_path_is_taken_off_only_where_it_ends() {
        assert_eq!(after("gitlab", "GitLab/a/b"), Some("a/b"));
        assert_eq!(after("gitlab", "gitlab2/a/b"), None);
        assert_eq!(after("gitlab", "a/b"), None);
    }

    #[test]
    fn a_port_only_tells_servers_apart_if_both_addresses_have_one() {
        assert!(is_same_server("git.example.com", "git.example.com:8443"));
        assert!(!is_same_server("git.example.com:1", "git.example.com:8443"));
        assert!(!is_same_server("git.example.com", "example.com"));
    }

    #[test]
    fn addresses_name_host_and_project() {
        let cases = [
            (
                "https://git.example.com/group/project.git",
                "git.example.com",
                "group/project",
            ),
            (
                "https://git.example.com/group/sub/deep/project",
                "git.example.com",
                "group/sub/deep/project",
            ),
            (
                "https://me:s3cret@Git.Example.com:8443/a/b.git/",
                "git.example.com:8443",
                "a/b",
            ),
            (
                "git@git.example.com:group/sub/project.git",
                "git.example.com",
                "group/sub/project",
            ),
            (
                "ssh://git@git.example.com:2222/group/project.git",
                "git.example.com",
                "group/project",
            ),
            ("work:group/project", "work", "group/project"),
        ];
        for (address, host, path) in cases {
            let project = Project::from_address(address).unwrap();
            assert_eq!(
                (project.host.as_str(), project.path.as_str()),
                (host, path),
                "{address}"
            );
        }
        for address in [
            "C:\\repos\\a\\b",
            "C:/repos/a/b",
            "/srv/git/a/b.git",
            "../b",
            "file:///srv/a/b",
            "",
            "https://git.example.com/alone",
        ] {
            assert_eq!(Project::from_address(address), None, "{address}");
        }
    }
}
