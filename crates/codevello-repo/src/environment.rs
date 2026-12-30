//! Where the jobs of a repository run: with or without internet, and with images from where.
//!
//! The user says it once for a folder, and it holds for everything below. A repository can bring
//! a file with the same rules. That file is not trusted: it may take away from what the user's
//! own rules allow and never add to it.

use crate::model::{tidy, Finding, Place, Severity};
use crate::plan::{is_inside, replace, unchanged, Plan, Step};
use crate::store::{self, Private, Trouble, FORM, PRIVATE_FILE};
use crate::template::{
    read_intended, read_standard, read_templates, Intended, Standard, Templates, INTENDED,
    STANDARD, TEMPLATES,
};
use crate::Error;
use codevello_gitlab::images::{is_allowed, registry, DOCKER_HUB};
use codevello_gitlab::source::read_text;
use codevello_gitlab::view::redacted;
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// The rules a repository brings along.
pub const SHARED_FILE: &str = ".codevello/repository.json";
const ENVIRONMENT: &str = "environment";
const STRATEGY: &str = "strategy";
const MAX_SHARED_BYTES: u64 = 256 * 1024;
const MAX_LIST: usize = 100;
const MAX_NAME: usize = 80;
const MAX_NOTES: usize = 1000;

/// Registries that are on the internet for everybody.
const PUBLIC_REGISTRIES: [&str; 10] = [
    DOCKER_HUB,
    "gcr.io",
    "ghcr.io",
    "mcr.microsoft.com",
    "nvcr.io",
    "public.ecr.aws",
    "quay.io",
    "registry.access.redhat.com",
    "registry.gitlab.com",
    "registry.k8s.io",
];

/// From the least to the most that is possible.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Internet {
    No,
    Proxy,
    Yes,
}

impl Internet {
    fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "no" => Self::No,
            "proxy" => Self::Proxy,
            "yes" => Self::Yes,
            _ => return None,
        })
    }

    fn word(self) -> &'static str {
        match self {
            Self::No => "no",
            Self::Proxy => "proxy",
            Self::Yes => "yes",
        }
    }
}

/// Rules for everything below a folder. What is `None` is not said here. An empty list says
/// nothing either: "from nowhere" is no rule anybody can work with.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Rules {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub internet: Option<Internet>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub registries: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reachable: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
}

const KEYS: [&str; 5] = ["name", "internet", "registries", "reachable", "notes"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Origin {
    Private,
    Shared,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Layer {
    pub folder: String,
    pub origin: Origin,
    pub rules: Rules,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Environment {
    pub rules: Rules,
    pub origins: BTreeMap<&'static str, Origin>,
    pub layers: Vec<Layer>,
    pub suggested: Rules,
    /// What of the files did not count, for the overview.
    #[serde(skip)]
    pub findings: Vec<Finding>,
}

/// Brings an address of a registry or host to the form it is compared in: `host[:port][/path]`
/// in lower case. `None` for what is none, a way out with `..` among it.
fn clean(entry: &str, with_path: bool) -> Option<String> {
    let entry = entry.trim();
    let entry = (entry.strip_prefix("https://"))
        .or_else(|| entry.strip_prefix("http://"))
        .unwrap_or(entry);
    let entry = entry.trim_end_matches('/').to_ascii_lowercase();
    let (host, path) = match entry.split_once('/') {
        Some((host, path)) => (host, Some(path)),
        None => (entry.as_str(), None),
    };
    let (name, port) = match host.split_once(':') {
        Some((name, port)) => (name, Some(port)),
        None => (host, None),
    };
    let word = |text: &str, more: &str| {
        !text.is_empty()
            && text
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || more.contains(c))
    };
    let any = !with_path && name.starts_with("*.");
    let name = if any { &name[2..] } else { name };
    let fits = name.len() <= 253
        && name.split('.').all(|part| word(part, "-_"))
        && port.is_none_or(|port| port.parse::<u16>().is_ok())
        && path.is_none_or(|path| {
            let is_part = |part: &str| word(part, "-_.") && !part.starts_with('.');
            with_path && path.len() <= 512 && path.split('/').all(is_part)
        });
    fits.then_some(entry)
}

/// Whether everything under `entry` is also under `outer`.
fn lies_under(entry: &str, outer: &str) -> bool {
    if let Some(domain) = outer.strip_prefix('*') {
        return entry.ends_with(domain);
    }
    let rest = entry.strip_prefix(outer);
    rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

pub(crate) fn is_public(host: &str) -> bool {
    PUBLIC_REGISTRIES.contains(&host)
}

fn list(entries: Vec<String>) -> Option<Vec<String>> {
    let mut seen = std::collections::HashSet::new();
    let mut entries = entries;
    entries.retain(|entry| seen.insert(entry.clone()));
    entries.truncate(MAX_LIST);
    (!entries.is_empty()).then_some(entries)
}

impl Rules {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Takes what can be understood of a file and leaves out the rest.
    pub(crate) fn read(value: Option<&Value>) -> Self {
        let get = |key: &str| value.and_then(|value| value.get(key));
        let text = |key: &str, limit| {
            let text = tidy(get(key)?.as_str()?, limit);
            (!text.is_empty()).then_some(text)
        };
        let entries = |key: &str, with_path| {
            let entries = get(key)?.as_array()?.iter().filter_map(Value::as_str);
            list(
                entries
                    .filter_map(|entry| clean(entry, with_path))
                    .collect(),
            )
        };
        Self {
            name: text("name", MAX_NAME),
            internet: get("internet")
                .and_then(Value::as_str)
                .and_then(Internet::parse),
            registries: entries("registries", true),
            reachable: entries("reachable", false),
            notes: text("notes", MAX_NOTES),
        }
    }

    fn says(&self, key: &str) -> bool {
        match key {
            "name" => self.name.is_some(),
            "internet" => self.internet.is_some(),
            "registries" => self.registries.is_some(),
            "reachable" => self.reachable.is_some(),
            _ => self.notes.is_some(),
        }
    }

    /// Lays `nearer` over this, value by value.
    fn lay(&mut self, nearer: &Self) {
        let nearer = nearer.clone();
        self.name = nearer.name.or(self.name.take());
        self.internet = nearer.internet.or(self.internet);
        self.registries = nearer.registries.or(self.registries.take());
        self.reachable = nearer.reachable.or(self.reachable.take());
        self.notes = nearer.notes.or(self.notes.take());
    }

    /// Whether a job gets to `host` in spite of what is said about the internet.
    pub(crate) fn reaches(&self, host: &str) -> bool {
        let hosts = self.reachable.iter().flatten();
        let mut hosts = hosts.map(String::as_str);
        hosts.any(|known| lies_under(host, known))
    }

    /// Whether these rules say that a job cannot get `image`. A registry nobody knows anything
    /// about is not called out of reach.
    pub fn forbids_image(&self, image: &str) -> bool {
        let Some(host) = registry(image) else {
            return false;
        };
        if let Some(registries) = &self.registries {
            let first = image.split('/').next().unwrap_or("");
            let is_short = host == DOCKER_HUB && first != DOCKER_HUB;
            // Docker Hub keeps its own images, those without a group, under `library`.
            let official = is_short && !image.contains('/');
            let long = format!("{DOCKER_HUB}/library/{image}");
            return !(is_allowed(image, registries) || official && is_allowed(&long, registries));
        }
        self.internet == Some(Internet::No) && is_public(host) && !self.reaches(host)
    }

    /// Whether these rules say that a job cannot get to `host`, one that is on the internet.
    pub(crate) fn forbids_host(&self, host: &str) -> bool {
        self.internet == Some(Internet::No) && !self.reaches(host)
    }

    fn describe(&self) -> Vec<(&'static str, String)> {
        let list = |entries: &Option<Vec<String>>| entries.as_ref().map(|list| list.join(", "));
        let said = [
            ("Name", self.name.clone()),
            (
                "Internet",
                self.internet.map(|internet| internet.word().to_owned()),
            ),
            ("Registries", list(&self.registries)),
            ("Reachable all the same", list(&self.reachable)),
            ("Notes", self.notes.clone()),
        ];
        said.into_iter()
            .filter_map(|(name, value)| Some((name, value?)))
            .collect()
    }
}

/// Reads the rules an editor sends. Unlike a file it is told what is wrong with them.
pub fn rules_from(value: &Value) -> Result<Rules, Error> {
    let invalid = |text: String| Err(Error::Invalid(text));
    let Some(map) = value.as_object() else {
        return invalid("`rules` must be an object.".to_owned());
    };
    for (key, value) in map.iter().filter(|(_, value)| !value.is_null()) {
        let list = matches!(key.as_str(), "registries" | "reachable");
        let fits = if list {
            value
                .as_array()
                .is_some_and(|all| all.iter().all(Value::is_string))
        } else {
            value.is_string()
        };
        if KEYS.contains(&key.as_str()) && !fits {
            let kind = if list { "a list of texts" } else { "a text" };
            return invalid(format!("`{key}` must be {kind}."));
        }
        if key == "internet" && value.as_str().and_then(Internet::parse).is_none() {
            return invalid("`internet` is one of `yes`, `no` and `proxy`.".to_owned());
        }
        let entries = value.as_array().map(Vec::as_slice).unwrap_or_default();
        if list && entries.len() > MAX_LIST {
            return invalid(format!("`{key}` takes at most {MAX_LIST} entries."));
        }
        for entry in entries.iter().filter_map(Value::as_str) {
            if clean(entry, key == "registries").is_none() {
                let entry = tidy(entry, 80);
                return invalid(match key.as_str() {
                    "registries" => format!("`{entry}` is no registry. Write a host, with a path if only a part of it is allowed, such as `registry.example.com/base`."),
                    _ => format!("`{entry}` is no host. Write one such as `packages.example.com`."),
                });
            }
        }
        if let Some(text) = value.as_str() {
            if redacted(text) != text {
                return invalid(format!(
                    "`{key}` contains something that looks like a credential. Leave it out."
                ));
            }
        }
    }
    Ok(Rules::read(Some(value)))
}

/// What the user said about folders, ready to be asked about many repositories.
#[derive(Debug, Clone, Default)]
pub struct PrivateRules {
    /// With the folder as it is written and where it leads.
    folders: Vec<(PathBuf, Rules)>,
    findings: Vec<Finding>,
}

pub fn private_rules(config_dir: &Path) -> PrivateRules {
    let private = Private::read(config_dir);
    let path = private.path.display();
    let text = match private.trouble {
        None => None,
        Some(Trouble::Broken) => Some(format!("{path} is damaged, so your own rules do not count. Saving rules starts a new file and keeps this one beside it.")),
        Some(Trouble::Newer) => Some(format!("{path} was written by a newer version of Codevello. What this one does not know is left out.")),
        Some(Trouble::Unreadable) => Some(format!("{path} cannot be read, so your own rules do not count. Check its size and access rights.")),
    };
    let finding = |text| {
        Finding::new("rules-not-read", Severity::Warning, text).at(Place::new(&private.path, None))
    };
    let mut folders: Vec<_> = private
        .folders()
        .filter_map(|(folder, entry)| {
            let folder = PathBuf::from(folder);
            let rules = Rules::read(entry.get(ENVIRONMENT));
            (folder.is_absolute() && !rules.is_empty())
                .then(|| (dunce::canonicalize(&folder).unwrap_or(folder), rules))
        })
        .collect();
    folders.sort_by_key(|(folder, _)| folder.components().count());
    PrivateRules {
        folders,
        findings: text.map(finding).into_iter().collect(),
    }
}

impl PrivateRules {
    /// The outermost folder above `root` that has rules.
    pub(crate) fn outermost(&self, root: &Path) -> Option<&Path> {
        let mut folders = self.folders.iter().map(|(folder, _)| folder.as_path());
        folders.find(|folder| *folder != root && root.starts_with(folder))
    }
}

/// The rules a repository brings, as they are written.
#[derive(Debug, Clone, Default)]
pub(crate) struct Shared {
    pub rules: Rules,
    pub templates: Templates,
    pub intended: Vec<Intended>,
    /// What the repository says it stands for, if it is a template.
    pub standard: Option<Standard>,
    /// Why the file does not count.
    pub trouble: Option<String>,
}

pub(crate) fn read_shared(root: &Path) -> Shared {
    let path = crate::model::join(root, SHARED_FILE);
    let Ok(about) = fs::symlink_metadata(&path) else {
        return Shared::default();
    };
    let ignored = |why: &str| Shared {
        trouble: Some(format!("{SHARED_FILE} {why}, so it does not count.")),
        ..Shared::default()
    };
    if !about.is_file() || !is_real_folder(&root.join(".codevello")) || !is_inside(root, &path) {
        return ignored("is a link or leads out of the repository");
    }
    let Some(text) = read_text(&path, MAX_SHARED_BYTES) else {
        return ignored("cannot be read or is too large");
    };
    match store::parse(&text) {
        (_, Some(Trouble::Broken)) => ignored("is damaged"),
        (document, _) => Shared {
            rules: Rules::read(document.get(ENVIRONMENT)),
            templates: read_templates(document.get(TEMPLATES), false),
            intended: read_intended(document.get(INTENDED)),
            standard: read_standard(document.get(STANDARD)),
            trouble: None,
        },
    }
}

fn is_real_folder(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|about| about.is_dir())
}

/// What of `shared` stays within `own`, and what does not, in words.
fn narrow(shared: &Rules, own: &Rules) -> (Rules, Vec<String>) {
    let mut kept = shared.clone();
    let mut refused = Vec::new();
    if let (Some(wanted), Some(allowed)) = (shared.internet, own.internet) {
        if wanted > allowed {
            kept.internet = None;
            refused.push(format!("internet `{}`", wanted.word()));
        }
    }
    if let Some(wanted) = &shared.registries {
        let mut within = Vec::new();
        for entry in wanted {
            let before = within.len();
            match &own.registries {
                Some(allowed) if allowed.iter().any(|outer| lies_under(entry, outer)) => {
                    within.push(entry.clone());
                }
                Some(allowed) => {
                    let inner = allowed.iter().filter(|inner| lies_under(inner, entry));
                    within.extend(inner.cloned());
                }
                None => {
                    let as_image = format!("{entry}/x");
                    if !own.forbids_image(&as_image) {
                        within.push(entry.clone());
                    }
                }
            }
            if within.len() == before {
                refused.push(format!("registry `{entry}`"));
            }
        }
        kept.registries = list(within);
    }
    if let Some(wanted) = &shared.reachable {
        let is_open = own
            .internet
            .is_none_or(|internet| internet == Internet::Yes);
        let may = |entry: &String| match &own.reachable {
            Some(allowed) => allowed.iter().any(|outer| lies_under(entry, outer)),
            None => is_open,
        };
        let (within, outside): (Vec<_>, Vec<_>) = wanted.iter().cloned().partition(may);
        refused.extend(outside.iter().map(|host| format!("host `{host}`")));
        kept.reachable = list(within);
    }
    (kept, refused)
}

/// What holds for the repository or folder at `root`.
pub(crate) fn effective(private: &PrivateRules, root: &Path, shared: &Shared) -> Environment {
    let mut environment = Environment {
        findings: private.findings.clone(),
        ..Environment::default()
    };
    let above = private.folders.iter();
    let above: Vec<_> = above
        .filter(|(folder, _)| root.starts_with(folder))
        .collect();
    // The shared file has to stay within all of the user's rules, the nearest included.
    let mut own = Rules::default();
    for (_, rules) in &above {
        own.lay(rules);
    }
    let (narrowed, refused) = narrow(&shared.rules, &own);
    let file = Place::new(&crate::model::join(root, SHARED_FILE), None);
    if let Some(trouble) = &shared.trouble {
        let finding = Finding::new("shared-rules-ignored", Severity::Warning, trouble.clone());
        environment.findings.push(finding.at(file.clone()));
    }
    if !refused.is_empty() {
        let text = format!(
            "{SHARED_FILE} allows more than your own rules do, so this part does not count: {}.",
            refused.join(", ")
        );
        let finding = Finding::new("shared-rules-ignored", Severity::Warning, text);
        environment.findings.push(finding.at(file));
    }
    let private_layer = |(folder, rules): &&(PathBuf, Rules)| Layer {
        folder: folder.to_string_lossy().into_owned(),
        origin: Origin::Private,
        rules: rules.clone(),
    };
    let (nearest, outer): (Vec<_>, Vec<_>) =
        above.into_iter().partition(|(folder, _)| folder == root);
    environment.layers.extend(outer.iter().map(private_layer));
    if !narrowed.is_empty() {
        environment.layers.push(Layer {
            folder: root.to_string_lossy().into_owned(),
            origin: Origin::Shared,
            rules: narrowed,
        });
    }
    environment.layers.extend(nearest.iter().map(private_layer));
    for layer in &environment.layers {
        environment.rules.lay(&layer.rules);
        for key in KEYS.into_iter().filter(|key| layer.rules.says(key)) {
            environment.origins.insert(key, layer.origin);
        }
    }
    environment
}

/// What files of a repository show about where its jobs run.
#[derive(Debug, Clone, Default)]
pub(crate) struct Traces {
    /// Registries of images that are used.
    pub registries: Vec<String>,
    /// Hosts of package indexes.
    pub indexes: Vec<String>,
    pub has_proxy: bool,
}

pub(crate) fn is_public_index(host: &str) -> bool {
    [
        "pypi.org",
        "files.pythonhosted.org",
        "registry.npmjs.org",
        "registry.yarnpkg.com",
        "proxy.golang.org",
        "crates.io",
        "index.crates.io",
        "repo.maven.apache.org",
        "repo1.maven.org",
        "rubygems.org",
    ]
    .contains(&host)
}

/// Fills the questions with what the files show. Nothing here is a rule until somebody saves it.
fn suggest(traces: &Traces, known: &Rules) -> Rules {
    let entries = |hosts: &[String], with_path| {
        let hosts = hosts.iter().filter_map(|host| clean(host, with_path));
        list(hosts.collect())
    };
    let registries = entries(&traces.registries, true);
    let internal = |host: &&String| !is_public_index(host);
    let indexes: Vec<_> = traces.indexes.iter().filter(internal).cloned().collect();
    let is_closed = !indexes.is_empty()
        && indexes.len() == traces.indexes.len()
        && (registries.iter().flatten())
            .all(|entry| !is_public(entry.split('/').next().unwrap_or(entry)));
    let internet = if traces.has_proxy {
        Some(Internet::Proxy)
    } else {
        is_closed.then_some(Internet::No)
    };
    Rules {
        name: None,
        internet: internet.filter(|_| known.internet.is_none()),
        registries: registries.filter(|_| known.registries.is_none()),
        reachable: entries(&indexes, false).filter(|_| known.reachable.is_none()),
        notes: None,
    }
}

pub fn environment(private: &PrivateRules, facts: &crate::Facts) -> Environment {
    let mut environment = effective(private, &facts.root, &facts.shared);
    environment.suggested = suggest(&facts.traces, &environment.rules);
    environment
}

/// Prepares the rules of `folder` for the user to look at. Empty rules take away what is there.
pub fn save_rules(config_dir: &Path, folder: &Path, rules: Rules) -> Result<Plan, Error> {
    let private = Private::read(config_dir);
    let (folder, key) = private.entry_of(folder)?;
    let before = private
        .folder(&key)
        .and_then(|entry| entry.get(ENVIRONMENT));
    let before = before.cloned();
    let earlier = Rules::read(before.as_ref());
    let shown = folder.display().to_string();

    let words = |rules: &Rules| {
        let lines: Vec<_> = (rules.describe().into_iter())
            .map(|(name, value)| format!("{name}: {value}"))
            .collect();
        lines.join("\n")
    };
    let (title, text, button) = if rules.is_empty() {
        let title = format!("Remove the rules for {shown}");
        let text = format!("{shown} and everything below it follow the rules further out.");
        (title, text, "Remove rules")
    } else {
        let title = format!("Save rules for {shown}");
        let text = format!("These rules hold for everything below {shown}, unless a nearer folder or a repository says otherwise.");
        (title, text, "Save rules")
    };
    let detail = (!rules.is_empty()).then(|| words(&rules));
    let mut steps = vec![Step { text, detail }];
    if !earlier.is_empty() {
        steps.push(Step {
            text: "They take the place of the rules saved earlier.".to_owned(),
            detail: Some(words(&earlier)),
        });
    }
    let mut warnings = Vec::new();
    if folder.parent().is_none() {
        warnings.push("This is the root of the disk: the rules would hold for everything.".into());
    }
    warnings.extend(private.broken_warning());
    if rules.internet == Some(Internet::Yes) && rules.registries.is_none() {
        warnings
            .push("With internet and without a list of registries, images are not checked.".into());
    }
    let is_same = rules == earlier && private.trouble.is_none();
    let nothing = is_same.then(|| "These rules are saved already.".to_owned());
    let undo = if earlier.is_empty() {
        "Remove the rules of this folder again.".to_owned()
    } else {
        "Save the earlier rules again, as shown above.".to_owned()
    };
    let config_dir = config_dir.to_owned();
    Ok(Plan {
        title,
        steps,
        warnings,
        blocked: private.blocked().or(nothing),
        undo: Some(undo),
        button: button.to_owned(),
        run: Box::new(move || {
            let kept = store::update(&config_dir, &key, |entry| {
                if entry.get(ENVIRONMENT) != before.as_ref() {
                    return Err(Error::Changed(format!(
                        "The rules in {PRIVATE_FILE} were changed since you looked. Look at them again."
                    )));
                }
                write_rules(entry, &rules);
                Ok(())
            })?;
            let kept = kept.map_or(String::new(), |kept| {
                format!(" The damaged file is now {}.", kept.display())
            });
            Ok(if rules.is_empty() {
                format!("The rules for {shown} are removed.{kept}")
            } else {
                format!("The rules for {shown} are saved.{kept}")
            })
        }),
    })
}

/// Puts `rules` into an entry and keeps fields this program does not know.
fn write_rules(entry: &mut Map<String, Value>, rules: &Rules) {
    let mut environment = match entry.remove(ENVIRONMENT) {
        Some(Value::Object(environment)) => environment,
        _ => Map::new(),
    };
    environment.retain(|key, _| !KEYS.contains(&key.as_str()));
    if let Value::Object(new) = json!(rules) {
        environment.extend(new);
    }
    if !environment.is_empty() {
        entry.insert(ENVIRONMENT.to_owned(), Value::Object(environment));
    }
}

fn sharing_warnings(rules: &Rules) -> Vec<String> {
    let public =
        "Everybody who can read the repository can read this, once you commit and push it.";
    let notes = "It contains your notes. Read them once more.";
    let notes = rules.notes.as_ref().map(|_| notes.to_owned());
    std::iter::once(public.to_owned()).chain(notes).collect()
}

/// What the shared file can say besides the rules. `None` leaves what it says, `null` takes it out.
#[derive(Debug, Clone, Default)]
pub struct Also {
    /// How changes travel.
    pub strategy: Option<Value>,
    pub templates: Option<Value>,
    pub intended: Option<Value>,
}

impl Also {
    fn entries(self) -> Vec<(&'static str, Value)> {
        let all = [
            (STRATEGY, self.strategy),
            (TEMPLATES, self.templates),
            (INTENDED, self.intended),
        ];
        let said = all.into_iter();
        said.filter_map(|(key, value)| Some((key, value?)))
            .collect()
    }
}

/// Prepares the file that shares `rules` with everybody who works on the repository at `root`, and
/// what is in `also`.
/// The user sees all of it before it is written; committing it stays with them.
pub fn share_profile(root: &Path, rules: &Rules, also: Also) -> Result<Plan, Error> {
    let also = also.entries();
    let folder = root.join(".codevello");
    let path = crate::model::join(root, SHARED_FILE);
    let is_there = |path: &Path| fs::symlink_metadata(path).is_ok();
    let mut blocked = None;
    if is_there(&folder) && !is_real_folder(&folder)
        || is_there(&path) && !fs::symlink_metadata(&path).is_ok_and(|about| about.is_file())
        || !is_inside(root, &folder)
    {
        blocked = Some(format!(
            "{SHARED_FILE} is a link or leads out of the repository. Remove the link first."
        ));
    }
    let before = blocked
        .is_none()
        .then(|| read_text(&path, MAX_SHARED_BYTES))
        .flatten();
    if blocked.is_none() && before.is_none() && is_there(&path) {
        blocked = Some(format!("{SHARED_FILE} cannot be read or is too large."));
    }
    let (mut document, trouble) = store::parse(before.as_deref().unwrap_or(""));
    match trouble {
        Some(Trouble::Newer) => {
            blocked = Some(format!("{SHARED_FILE} has form {}, and this version of Codevello writes {FORM}. Update it to change the file.", document["version"]));
        }
        Some(_) => {
            blocked = Some(format!(
                "{SHARED_FILE} is damaged. Correct or delete it first."
            ));
        }
        None => {}
    }
    if rules.is_empty() && also.is_empty() {
        blocked = Some("There are no rules to share yet. Save some for this repository or a folder above it first.".to_owned());
    }
    if !rules.is_empty() {
        write_rules(&mut document, rules);
    }
    let title = if also.is_empty() {
        "Share the rules with your team"
    } else {
        "Share how this repository works with your team"
    };
    for (key, value) in also {
        if value.is_null() {
            document.remove(key);
        } else {
            document.insert(key.to_owned(), value);
        }
    }
    let text = store::text_of(document);
    if before.as_deref() == Some(&text) {
        blocked.get_or_insert_with(|| format!("{SHARED_FILE} says exactly this already."));
    }
    let (verb, undo) = match before {
        None => ("Create", format!("Delete {SHARED_FILE}.")),
        Some(_) => ("Replace", "Take the change back in Git.".to_owned()),
    };
    let root = root.to_owned();
    Ok(Plan {
        title: title.to_owned(),
        steps: vec![
            Step {
                text: format!("{verb} {SHARED_FILE} with exactly this content."),
                detail: Some(text.clone()),
            },
            Step {
                text: "Nothing is committed. That stays with you.".to_owned(),
                detail: None,
            },
        ],
        warnings: sharing_warnings(rules),
        blocked,
        undo: Some(undo),
        button: "Write file".to_owned(),
        run: Box::new(move || {
            let failed = |error| Error::File {
                doing: "write",
                path: path.clone(),
                error,
            };
            if !is_there(&folder) {
                fs::create_dir(&folder).map_err(failed)?;
            }
            let is_plain =
                !is_there(&path) || fs::symlink_metadata(&path).is_ok_and(|about| about.is_file());
            if !is_real_folder(&folder) || !is_inside(&root, &folder) || !is_plain {
                return Err(Error::Changed(format!(
                    "{SHARED_FILE} became a link since you looked. Nothing was written."
                )));
            }
            unchanged(&path, before.as_deref())?;
            replace(&path, &text).map_err(failed)?;
            Ok(format!(
                "{SHARED_FILE} is written. Commit it to share the rules."
            ))
        }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules(value: &Value) -> Rules {
        Rules::read(Some(value))
    }

    #[test]
    fn a_shared_file_never_allows_more() {
        let own = rules(&json!({ "internet": "no", "registries": ["registry.example.com/base"] }));
        let shared = rules(&json!({
            "internet": "yes",
            "registries": [
                "docker.io", "registry.example.com", "registry.example.com/baseline",
                "registry.example.com/base/python", "registry.example.com:5000/base",
                "registry.example.com/base/../other", "registry.example.com/base@evil.example.net",
            ],
            "reachable": ["pypi.org"],
        }));
        let (kept, refused) = narrow(&shared, &own);
        assert_eq!(kept.internet, None);
        assert_eq!(kept.reachable, None);
        let registries = [
            "registry.example.com/base",
            "registry.example.com/base/python",
        ];
        assert_eq!(kept.registries.unwrap(), registries);
        assert_eq!(refused.len(), 5, "{refused:?}");
    }

    #[test]
    fn a_shared_list_cannot_open_docker_hub_where_there_is_no_internet() {
        let own = rules(&json!({ "internet": "no" }));
        let shared = rules(&json!({ "registries": ["docker.io/library", "registry.example.com"] }));
        let (kept, _) = narrow(&shared, &own);
        assert_eq!(kept.registries.unwrap(), ["registry.example.com"]);
        let (kept, _) = narrow(&rules(&json!({ "registries": ["docker.io"] })), &own);
        assert_eq!(kept.registries, None, "the user's own rules go on to hold");
    }

    #[test]
    fn a_shared_file_may_allow_less() {
        let own = rules(&json!({ "internet": "yes", "reachable": ["*.example.com"] }));
        let shared = rules(&json!({
            "internet": "no", "registries": ["registry.example.com"],
            "reachable": ["packages.example.com", "example.org"],
        }));
        let (kept, refused) = narrow(&shared, &own);
        assert_eq!(kept.internet, Some(Internet::No));
        assert_eq!(kept.reachable.unwrap(), ["packages.example.com"]);
        assert_eq!(refused, ["host `example.org`"]);
    }

    #[test]
    fn images_are_forbidden_only_where_the_rules_say_so() {
        let closed = rules(&json!({ "internet": "no" }));
        assert!(closed.forbids_image("python:3.12"));
        assert!(closed.forbids_image("quay.io/team/tool:1"));
        assert!(!closed.forbids_image("registry.example.com/python:3.12"));
        assert!(!closed.forbids_image("$IMAGE"));
        assert!(!Rules::default().forbids_image("python:3.12"));
        let library = rules(&json!({ "registries": ["docker.io/library"] }));
        assert!(!library.forbids_image("python:3.12"));
        assert!(library.forbids_image("team/tool:1"));
        let mirror = rules(&json!({ "internet": "no", "registries": ["docker.io"] }));
        assert!(!mirror.forbids_image("python:3.12"), "said by the user");
    }

    #[test]
    fn what_an_editor_sends_is_checked() {
        for bad in [
            json!([]),
            json!({ "internet": "maybe" }),
            json!({ "registries": "x" }),
            json!({ "registries": ["a b"] }),
            json!({ "registries": ["user:pass@registry.example.com"] }),
            json!({ "reachable": ["example.com/path"] }),
        ] {
            assert!(rules_from(&bad).is_err(), "{bad}");
        }
        let good = json!({ "registries": ["https://Registry.Example.com/base/"], "notes": null });
        let good = rules_from(&good).unwrap();
        assert_eq!(good.registries.unwrap(), ["registry.example.com/base"]);
    }
}
