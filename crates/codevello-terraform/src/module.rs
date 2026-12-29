//! What the files of one folder say: Terraform takes all of them together for one module.

use crate::hcl::{parse, parse_json, Attribute, Block, Body, Expression, Reference, Value};
use crate::source::Source;
use crate::state::Keeps;
use crate::types::{azure_type, provider_of};
use regex::Regex;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;
use std::path::Path;
use std::sync::{Arc, LazyLock};

/// Steps from a resource over what it hangs on to one that names its group.
const MAX_STEPS: usize = 4;
const MAX_USES: usize = 50;

/// A file, with its path inside the repository and `/` between its parts.
#[derive(Debug, Clone)]
pub struct File {
    pub path: String,
    pub text: String,
}

/// A line of a file, counted from one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct At {
    pub path: Arc<str>,
    pub line: usize,
}

/// Something that is written in quotes, and where, if it can be replaced there.
#[derive(Debug, Clone)]
pub struct Written {
    pub text: String,
    pub inside: Option<Range<usize>>,
    pub at: At,
}

#[derive(Debug, Clone)]
pub struct Provider {
    /// What the module calls it.
    pub name: String,
    /// `hashicorp/azurerm`, or with the host in front if it is not the public registry.
    pub source: String,
    pub written: Option<Written>,
    pub locked: Option<String>,
    pub at: At,
}

#[derive(Debug, Clone)]
pub struct Call {
    pub name: String,
    pub source: Written,
    pub from: Source,
    pub version: Option<Written>,
    /// Where a version can be added to one that has none: the offset, and what goes before it.
    pub new_version: Option<(usize, String)>,
    /// What it is given by name, and where that comes from: `var.region`. A value that stands
    /// there itself is not kept.
    pub gives: Vec<(String, Option<String>)>,
    pub at: At,
}

/// What a resource is part of, as the cloud groups it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Group {
    pub kind: GroupKind,
    pub name: String,
    /// It follows from something the resource hangs on.
    pub is_guess: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum GroupKind {
    ResourceGroup,
    Project,
    Namespace,
    /// None of these: what it is for.
    Service,
}

impl GroupKind {
    /// The setting that names the group of a resource of `provider`.
    pub fn of(provider: &str) -> Option<(Self, &'static str)> {
        Some(match provider {
            "azurerm" | "azapi" | "azurestack" => (Self::ResourceGroup, "resource_group_name"),
            "google" => (Self::Project, "project"),
            "kubernetes" | "helm" | "kubectl" => (Self::Namespace, "namespace"),
            _ => return None,
        })
    }

    /// The type of a resource that is such a group itself.
    pub fn is_group(kind: &str) -> bool {
        [
            "azurerm_resource_group",
            "google_project",
            "kubernetes_namespace",
            "kubernetes_namespace_v1",
        ]
        .contains(&kind)
    }
}

#[derive(Debug, Clone)]
pub struct Resource {
    pub address: String,
    pub kind: String,
    /// For `azapi_resource`: the type of Azure it makes.
    pub azure: Option<String>,
    pub is_data: bool,
    pub many: bool,
    /// Addresses in the same module.
    pub uses: Vec<String>,
    pub group: Option<Group>,
    pub at: At,
}

#[derive(Debug, Clone)]
pub struct Variable {
    pub name: String,
    /// As written.
    pub kind: Option<String>,
    pub description: Option<String>,
    pub default: Option<String>,
    pub is_required: bool,
    pub is_sensitive: bool,
    /// It has one that is not shown, so a secret stands in the file.
    pub hides_default: bool,
    pub at: At,
}

#[derive(Debug, Clone)]
pub struct Output {
    pub name: String,
    pub description: Option<String>,
    pub is_sensitive: bool,
    pub at: At,
}

/// Where a state is, and where that is written.
#[derive(Debug, Clone)]
pub struct Backend {
    pub keeps: Keeps,
    pub at: At,
}

/// A `terraform_remote_state`.
#[derive(Debug, Clone)]
pub struct Read {
    pub name: String,
    pub keeps: Keeps,
    pub at: At,
}

/// One folder.
#[derive(Debug, Clone)]
pub struct Module {
    pub folder: String,
    pub at: At,
    pub requires: Option<String>,
    pub backend: Option<Backend>,
    pub providers: Vec<Provider>,
    /// It says how to reach a provider, which is up to the one that runs Terraform.
    pub sets_up_provider: bool,
    /// The versions the lock file holds by the source of the provider, if there is such a file.
    pub locked: Option<BTreeMap<String, String>>,
    pub calls: Vec<Call>,
    pub resources: Vec<Resource>,
    pub variables: Vec<Variable>,
    pub outputs: Vec<Output>,
    pub reads: Vec<Read>,
    pub uses_workspaces: bool,
    pub is_incomplete: bool,
}

/// A file with its blocks.
struct Parsed<'a> {
    text: &'a str,
    path: Arc<str>,
    /// Where its lines begin.
    lines: Vec<usize>,
    is_json: bool,
    body: Body,
}

impl Parsed<'_> {
    fn at(&self, offset: usize) -> At {
        At {
            path: Arc::clone(&self.path),
            line: self.lines.partition_point(|start| *start <= offset).max(1),
        }
    }

    fn written(&self, value: &Expression) -> Option<Written> {
        Some(Written {
            text: value.text()?.to_owned(),
            inside: value.inside(self.text),
            at: self.at(value.span.start),
        })
    }

    fn raw(&self, value: &Expression) -> String {
        self.text
            .get(value.span.clone())
            .unwrap_or_default()
            .to_owned()
    }
}

fn is_json(path: &str) -> bool {
    let extension = Path::new(path).extension();
    extension.is_some_and(|extension| extension == "json")
}

fn read_file(file: &File) -> (Parsed<'_>, bool) {
    let is_json = is_json(&file.path);
    let document = if is_json {
        parse_json(&file.text)
    } else {
        parse(&file.text)
    };
    let breaks = file.text.match_indices('\n').map(|(at, _)| at + 1);
    let source = Parsed {
        text: &file.text,
        path: file.path.as_str().into(),
        lines: std::iter::once(0).chain(breaks).collect(),
        is_json,
        body: document.body,
    };
    (source, document.is_damaged)
}

/// The versions in a `.terraform.lock.hcl`, by provider.
pub(crate) fn lock_file(text: &str) -> BTreeMap<String, String> {
    let document = parse(text);
    let providers = document.body.blocks("provider");
    let locked = providers.filter_map(|block| {
        let source = provider_source(block.labels.first()?);
        Some((source, block.body.text("version")?.to_owned()))
    });
    locked.collect()
}

/// One way to write the source of a provider.
fn provider_source(written: &str) -> String {
    let written = written.trim().to_ascii_lowercase();
    // OpenTofu has a registry of its own with the same providers.
    let short = ["registry.terraform.io/", "registry.opentofu.org/"]
        .iter()
        .find_map(|host| written.strip_prefix(host));
    let short = short.unwrap_or(&written);
    if short.contains('/') {
        short.to_owned()
    } else {
        format!("hashicorp/{short}")
    }
}

impl Module {
    /// Reads the files of one folder. `None` if there is nothing of Terraform in them.
    pub(crate) fn read(folder: &str, files: &[&File], lock: Option<&File>) -> Option<Self> {
        let first = files.first()?;
        let mut module = Self {
            folder: folder.to_owned(),
            at: At {
                path: first.path.as_str().into(),
                line: 1,
            },
            requires: None,
            backend: None,
            providers: Vec::new(),
            sets_up_provider: false,
            locked: lock.map(|file| lock_file(&file.text)),
            calls: Vec::new(),
            resources: Vec::new(),
            variables: Vec::new(),
            outputs: Vec::new(),
            reads: Vec::new(),
            uses_workspaces: false,
            is_incomplete: false,
        };
        let sources: Vec<Parsed> = files
            .iter()
            .map(|file| {
                let (source, is_damaged) = read_file(file);
                module.is_incomplete |= is_damaged;
                source
            })
            .collect();
        let names = Names::of(&sources);
        for source in &sources {
            for block in &source.body.blocks {
                module.block(source, block, &names);
            }
        }
        module.implied_providers(&sources);
        module.follow_groups(&names);
        Some(module)
    }

    fn block(&mut self, source: &Parsed, block: &Block, names: &Names) {
        let at = source.at(block.start);
        let body = &block.body;
        self.uses_workspaces |= body
            .references()
            .iter()
            .any(|one| one.parts().starts_with(&["terraform", "workspace"]));
        match (block.kind.as_str(), block.labels.as_slice()) {
            ("terraform", _) => self.settings(source, body),
            ("provider", _) => {
                // An empty one stands in a module that is handed its provider.
                self.sets_up_provider |= !body.attributes.is_empty() || !body.blocks.is_empty();
            }
            ("module", [name]) => self.calls.extend(call(source, name, body, at)),
            ("data", [kind, name]) if kind == "terraform_remote_state" => {
                let backend = body.text("backend").unwrap_or("local");
                let settings = body.get("config").and_then(Expression::object);
                let settings = settings.unwrap_or_default().iter();
                let settings = settings.map(|(name, value)| (name.as_str(), value));
                self.reads.push(Read {
                    name: name.clone(),
                    keeps: Keeps::new(backend, settings),
                    at,
                });
            }
            (mode @ ("resource" | "data"), [kind, name]) => {
                self.resources
                    .push(resource(body, kind, name, mode == "data", names, at));
            }
            ("variable", [name]) => self.variables.push(variable(source, name, body, at)),
            ("output", [name]) => self.outputs.push(Output {
                name: name.clone(),
                description: body.text("description").map(str::to_owned),
                is_sensitive: body.is_true("sensitive", source.text),
                at,
            }),
            _ => {}
        }
    }

    fn settings(&mut self, source: &Parsed, body: &Body) {
        self.requires = body
            .text("required_version")
            .map(str::to_owned)
            .or(self.requires.take());
        for block in body.blocks("required_providers") {
            for attribute in &block.body.attributes {
                let provider = provider(source, attribute);
                self.providers.push(provider);
            }
        }
        for block in body.blocks("backend") {
            let Some(kind) = block.labels.first() else {
                continue;
            };
            let settings = block.body.attributes.iter();
            let settings = settings.map(|one| (one.name.as_str(), &one.value));
            self.backend = Some(Backend {
                keeps: Keeps::new(kind, settings),
                at: source.at(block.start),
            });
        }
        for block in body.blocks("cloud") {
            let workspaces = block.body.blocks("workspaces").next();
            let name = workspaces.and_then(|block| block.body.get("name"));
            let own = block.body.attributes.iter();
            let own = own.map(|one| (one.name.as_str(), &one.value));
            self.backend = Some(Backend {
                keeps: Keeps::new("remote", own.chain(name.map(|name| ("name", name)))),
                at: source.at(block.start),
            });
        }
    }

    /// Providers that are used and not named in `required_providers`, and what the lock file
    /// holds for all.
    fn implied_providers(&mut self, sources: &[Parsed]) {
        let mut known: HashSet<String> =
            self.providers.iter().map(|one| one.name.clone()).collect();
        let set_up = sources.iter().flat_map(|source| {
            let blocks = source.body.blocks("provider");
            blocks.filter_map(move |block| {
                let version = block.body.get("version");
                let written = version.and_then(|value| source.written(value));
                Some((
                    block.labels.first()?.clone(),
                    written,
                    source.at(block.start),
                ))
            })
        });
        let used = self.resources.iter().map(|resource| {
            let provider = provider_of(&resource.kind).to_owned();
            (provider, None, resource.at.clone())
        });
        let mut implied = Vec::new();
        for (name, written, at) in set_up.chain(used) {
            // `terraform_data` is part of Terraform itself.
            if name != "terraform" && known.insert(name.clone()) {
                implied.push(Provider {
                    source: provider_source(&name),
                    name,
                    written,
                    locked: None,
                    at,
                });
            }
        }
        self.providers.extend(implied);
        if let Some(locked) = &self.locked {
            for provider in &mut self.providers {
                provider.locked = locked.get(&provider.source).cloned();
            }
        }
    }

    /// Puts what names no group itself where the thing is that it hangs on.
    fn follow_groups(&mut self, names: &Names) {
        for _ in 0..MAX_STEPS {
            let known: HashMap<&str, &Group> = self
                .resources
                .iter()
                .filter_map(|one| Some((one.address.as_str(), one.group.as_ref()?)))
                .collect();
            let mut found = Vec::new();
            for (place, resource) in self.resources.iter().enumerate() {
                if resource.group.is_some() {
                    continue;
                }
                let above = names.above.get(&resource.address);
                let group = above
                    .into_iter()
                    .flatten()
                    .find_map(|one| known.get(one.as_str()));
                if let Some(group) = group {
                    let group = Group {
                        is_guess: true,
                        ..(*group).clone()
                    };
                    found.push((place, group));
                }
            }
            if found.is_empty() {
                return;
            }
            for (place, group) in found {
                self.resources[place].group = Some(group);
            }
        }
    }
}

/// What the parts of a module are called, to find out what an expression stands for.
struct Names {
    addresses: HashSet<String>,
    /// The `name` of resources by address, where it is plain text.
    named: HashMap<String, String>,
    locals: HashMap<String, Expression>,
    /// What a resource names in a setting that says where it belongs, by address.
    above: HashMap<String, Vec<String>>,
}

fn address(kind: &str, name: &str, is_data: bool) -> String {
    let data = if is_data { "data." } else { "" };
    format!("{data}{kind}.{name}")
}

/// The address a reference begins with, if it can be one.
fn address_of(reference: &Reference) -> Option<String> {
    match reference.parts().as_slice() {
        ["data", kind, name, ..] => Some(address(kind, name, true)),
        ["var" | "local" | "each" | "count" | "self" | "path" | "terraform" | "data", ..] => None,
        ["module", name, ..] => Some(format!("module.{name}")),
        [kind, name, ..] => Some(address(kind, name, false)),
        _ => None,
    }
}

impl Names {
    fn of(sources: &[Parsed]) -> Self {
        let mut names = Self {
            addresses: HashSet::new(),
            named: HashMap::new(),
            locals: HashMap::new(),
            above: HashMap::new(),
        };
        for block in sources.iter().flat_map(|source| &source.body.blocks) {
            match (block.kind.as_str(), block.labels.as_slice()) {
                (mode @ ("resource" | "data"), [kind, name]) => {
                    let address = address(kind, name, mode == "data");
                    let metadata = block.body.blocks("metadata").next();
                    let own = metadata.map_or(&block.body, |block| &block.body);
                    let own = own.text("name").or(own.text("project_id"));
                    if let Some(own) = own {
                        names.named.insert(address.clone(), own.to_owned());
                    }
                    let above = block.body.attributes.iter().filter(|one| {
                        one.name.ends_with("_id") || ["scope", "server_name"].contains(&&*one.name)
                    });
                    let above = above
                        .flat_map(|one| one.value.references())
                        .filter_map(address_of);
                    names.above.insert(address.clone(), above.collect());
                    names.addresses.insert(address);
                }
                ("module", [name]) => {
                    names.addresses.insert(format!("module.{name}"));
                }
                ("locals", _) => {
                    let locals = block.body.attributes.iter();
                    let locals = locals.map(|one| (one.name.clone(), one.value.clone()));
                    names.locals.extend(locals);
                }
                _ => {}
            }
        }
        names
    }

    /// What to call the group that `value` names. That of a variable is its name, because the
    /// value is not in the files.
    fn group(&self, value: &Expression) -> Option<String> {
        let mut value = value;
        for _ in 0..MAX_STEPS {
            match &value.value {
                Value::Text(text) | Value::Template(text) => return Some(text.clone()),
                _ => {}
            }
            let references = value.references();
            let first = references.first()?;
            match first.parts().as_slice() {
                ["local", name, ..] => match self.locals.get(*name) {
                    Some(local) => value = local,
                    None => return Some((*name).to_owned()),
                },
                ["var" | "module", name, ..] => return Some((*name).to_owned()),
                ["each" | "count" | "self" | "path" | "terraform", ..] => return None,
                _ => {
                    let address = address_of(first)?;
                    let label = address.rsplit('.').next().map(str::to_owned);
                    return self.named.get(&address).cloned().or(label);
                }
            }
        }
        None
    }
}

fn resource(body: &Body, kind: &str, name: &str, is_data: bool, names: &Names, at: At) -> Resource {
    let address = address(kind, name, is_data);
    let mut uses: Vec<String> = Vec::new();
    for one in body.references().into_iter().filter_map(address_of) {
        let is_new = one != address && names.addresses.contains(&one) && !uses.contains(&one);
        if is_new && uses.len() < MAX_USES {
            uses.push(one);
        }
    }
    let azure = body.text("type").filter(|_| kind == "azapi_resource");
    Resource {
        kind: kind.to_owned(),
        azure: azure.and_then(azure_type).map(str::to_owned),
        is_data,
        many: body.get("count").is_some() || body.get("for_each").is_some(),
        uses,
        group: own_group(body, kind, &address, names),
        at,
        address,
    }
}

fn own_group(body: &Body, kind: &str, address: &str, names: &Names) -> Option<Group> {
    let (group, setting) = GroupKind::of(provider_of(kind))?;
    let found = |name: String| Group {
        kind: group,
        name,
        is_guess: false,
    };
    if GroupKind::is_group(kind) {
        let label = address.rsplit('.').next().unwrap_or(address).to_owned();
        return Some(found(names.named.get(address).cloned().unwrap_or(label)));
    }
    let metadata = body.blocks("metadata").next();
    let value = metadata
        .and_then(|block| block.body.get(setting))
        .or(body.get(setting))
        .or(body
            .get("resource_group_id")
            .filter(|_| group == GroupKind::ResourceGroup));
    if let Some(value) = value {
        return names.group(value).map(found);
    }
    // What `azapi` makes is told where it belongs by the id of what is above it.
    let parent = body
        .get("parent_id")
        .filter(|_| kind.starts_with("azapi_"))?;
    let references = parent.references();
    let above = address_of(references.first()?)?;
    let is_group = above.contains("azurerm_resource_group.");
    let label = above.rsplit('.').next()?.to_owned();
    is_group.then(|| found(names.named.get(&above).cloned().unwrap_or(label)))
}

fn provider(source: &Parsed, attribute: &Attribute) -> Provider {
    let value = &attribute.value;
    // Before 0.13 only the version stood there.
    let version = value.entry("version").unwrap_or(value);
    let written = source.written(version);
    let named = value.entry("source").and_then(Expression::text);
    let at = written.as_ref().map(|written| written.at.clone());
    Provider {
        name: attribute.name.clone(),
        source: provider_source(named.unwrap_or(&attribute.name)),
        written,
        locked: None,
        at: at.unwrap_or_else(|| source.at(attribute.start)),
    }
}

fn call(source: &Parsed, name: &str, body: &Body, at: At) -> Option<Call> {
    let attribute = body.attribute("source")?;
    let written = source.written(&attribute.value).unwrap_or_else(|| Written {
        text: source.raw(&attribute.value).trim_matches('"').to_owned(),
        inside: None,
        at: source.at(attribute.start),
    });
    let from = Source::parse(&written.text);
    let new_version = match &from {
        Source::Git {
            reference: None, ..
        } => written.inside.as_ref().map(|inside| {
            let sign = if written.text.contains('?') { "&" } else { "?" };
            (inside.end, format!("{sign}ref="))
        }),
        Source::Registry { .. } if !source.is_json => new_line(source.text, attribute),
        _ => None,
    };
    let version = body.get("version").and_then(|value| source.written(value));
    Some(Call {
        name: name.to_owned(),
        source: written,
        from,
        version,
        new_version,
        gives: gives(source, body),
        at,
    })
}

/// The arguments of a call that are not Terraform's own.
fn gives(source: &Parsed, body: &Body) -> Vec<(String, Option<String>)> {
    let own = [
        "source",
        "version",
        "count",
        "for_each",
        "providers",
        "depends_on",
    ];
    let given = body
        .attributes
        .iter()
        .filter(|one| !own.contains(&one.name.as_str()));
    let given = given.map(|one| {
        let raw = source.raw(&one.value);
        let is_reference = raw.contains('.')
            && raw.starts_with(|c: char| c.is_ascii_alphabetic())
            && raw
                .chars()
                .all(|c| c.is_alphanumeric() || "_-.[]*".contains(c));
        (one.name.clone(), is_reference.then_some(raw))
    });
    given.take(MAX_USES).collect()
}

/// The end of the line `source = …` stands on, and a `version = "` to go on a line of its own.
fn new_line(text: &str, attribute: &Attribute) -> Option<(usize, String)> {
    let start = text[..attribute.start].rfind('\n').map_or(0, |at| at + 1);
    let indent = &text[start..attribute.start];
    let after = attribute.value.span.end;
    let end = text[after..].find('\n').map_or(text.len(), |at| after + at);
    let rest = text[after..end].trim();
    let is_alone = indent.trim().is_empty() && (rest.is_empty() || rest.starts_with('#'));
    let is_windows = text[after..end].ends_with('\r');
    let (end, line_break) = if is_windows {
        (end - 1, "\r\n")
    } else {
        (end, "\n")
    };
    is_alone.then(|| (end, format!("{line_break}{indent}version = \"")))
}

/// Whether a name says that what is behind it is nobody's business.
fn sounds_secret(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    [
        "password",
        "passwd",
        "passphrase",
        "secret",
        "token",
        "credential",
        "private_key",
        "access_key",
        "api_key",
        "apikey",
        "connection_string",
        "account_key",
        "client_key",
    ]
    .iter()
    .any(|word| name.contains(word))
        || name
            .split(['_', '-'])
            .any(|part| ["sas", "pass", "pwd"].contains(&part))
}

/// `name = value` and `"name": "value"`, wherever they stand.
static ENTRY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#""?([A-Za-z_][\w-]*)"?\s*[=:]\s*("(?:[^"\\]|\\.)*"|\{\}|\[\]|[^\s,}\]]+)"#)
        .expect("the pattern is valid")
});
/// A password in an address or a header.
static CREDENTIAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"://[^\s/"@]*:[^\s/"@]+@|(?i:bearer|basic)\s+[A-Za-z0-9+/=_.-]{8,}|-----BEGIN "#)
        .expect("the pattern is valid")
});
static QUOTED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#""(?:[^"\\]|\\.)*""#).expect("the pattern is valid"));

fn is_empty(text: &str) -> bool {
    ["\"\"", "null", "[]", "{}", ""].contains(&text)
}

/// Whether a secret stands somewhere inside a value, whatever the value is called.
fn holds_secret(value: &str) -> bool {
    CREDENTIAL.is_match(value)
        || ENTRY
            .captures_iter(value)
            .any(|entry| sounds_secret(&entry[1]) && !is_empty(&entry[2]) && !is_flag(&entry[2]))
}

fn variable(source: &Parsed, name: &str, body: &Body, at: At) -> Variable {
    let default = body.get("default").map(|value| source.raw(value));
    let is_sensitive = body.is_true("sensitive", source.text)
        || sounds_secret(name) && default.as_deref().is_none_or(|text| !is_flag(text))
        || default.as_deref().is_some_and(holds_secret);
    let hides_default = is_sensitive && default.as_deref().is_some_and(|text| !is_empty(text));
    Variable {
        hides_default,
        name: name.to_owned(),
        kind: body.get("type").map(|value| shape(&source.raw(value))),
        description: body.text("description").map(str::to_owned),
        is_required: default.is_none(),
        // That a secret has nothing by default is no secret.
        default: default.filter(|text| !is_sensitive || is_empty(text)),
        is_sensitive,
        at,
    }
}

/// A type as written, without the defaults an `optional(string, "…")` in it can have.
fn shape(kind: &str) -> String {
    match kind.find("<<") {
        Some(at) => format!("{}…", &kind[..at]),
        None => QUOTED.replace_all(kind, "\"…\"").into_owned(),
    }
}

/// `true` and numbers: `token_lifetime = 3600` says nothing about a token.
fn is_flag(text: &str) -> bool {
    ["true", "false"].contains(&text) || text.parse::<f64>().is_ok()
}
