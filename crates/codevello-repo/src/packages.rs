//! Packages a repository publishes and takes from others, as its own files name them.

use crate::uses::{Edit, Raw, Target, UseKind};
use codevello_gitlab::repos::Project;
use codevello_gitlab::yaml::{self, FileId, Node};
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::LazyLock;
use toml::de::{DeTable, DeValue};
use toml::Spanned;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Ecosystem {
    Python,
    Npm,
}

impl Ecosystem {
    pub fn word(self) -> &'static str {
        match self {
            Self::Python => "python",
            Self::Npm => "npm",
        }
    }
}

/// A name as an index compares it: Python takes `My_Sdk` and `my-sdk` for the same.
pub(crate) fn key(ecosystem: Ecosystem, name: &str) -> String {
    static SEPARATORS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new("[-_.]+").expect("the pattern is valid"));
    match ecosystem {
        Ecosystem::Python => SEPARATORS
            .replace_all(&name.to_ascii_lowercase(), "-")
            .into_owned(),
        Ecosystem::Npm => name.to_owned(),
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Published {
    pub ecosystem: Ecosystem,
    pub name: String,
    pub path: String,
    pub line: usize,
    /// The manifest itself says where it goes or that it is built to be handed on.
    pub is_built: bool,
    /// It is handed on, as far as this repository shows. An application has a name in its
    /// manifest too; that one counts only once somebody uses it.
    pub is_evident: bool,
}

/// What one manifest says.
#[derive(Debug, Default)]
pub(crate) struct Manifest {
    pub published: Option<Published>,
    pub description: Option<String>,
    pub uses: Vec<Raw>,
    /// Addresses of indexes.
    pub indexes: Vec<String>,
}

pub(crate) fn line_of(text: &str, at: usize) -> usize {
    text[..at.min(text.len())].matches('\n').count() + 1
}

/// Where `part` is in the source of a value, which may be quoted. `None` if it is written with
/// escapes, and so cannot be replaced safely.
fn find(text: &str, within: &Range<usize>, part: &str) -> Option<Range<usize>> {
    let at = within.start + text.get(within.clone())?.rfind(part)?;
    Some(at..at + part.len())
}

/// The version in a constraint with a single clause, such as the `1.2.0` of `^1.2.0`.
fn version_in(spec: &str) -> Option<Range<usize>> {
    static ONE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^\s*(?:===|==|~=|>=|\^|~|=)?\s*(v?\d[\w.+\-]*)\s*$")
            .expect("the pattern is valid")
    });
    ONE.captures(spec)?.get(1).map(|part| part.range())
}

/// A package that is taken from Git: `git+https://git.example.com/a/b.git@v1`.
pub(crate) fn from_git(address: &str, sign: char) -> Option<(Project, Option<&str>)> {
    let bare = address.strip_prefix("git+").unwrap_or(address);
    let (bare, reference) = if sign == '#' {
        let (bare, reference) = bare
            .split_once('#')
            .map_or((bare, None), |(a, b)| (a, Some(b)));
        (bare, reference)
    } else {
        let bare = bare.split('#').next().unwrap_or(bare);
        // An `@` further in front belongs to the user of the address.
        let slash = bare
            .rfind(".git@")
            .map_or_else(|| bare.rfind('/'), |at| Some(at + 4))?;
        match bare[slash..].find('@') {
            Some(at) => (&bare[..slash + at], Some(&bare[slash + at + 1..])),
            None => (bare, None),
        }
    };
    let bare = bare.split('?').next().unwrap_or(bare);
    Some((Project::from_address(bare)?, reference))
}

pub(crate) struct Taken<'a> {
    pub text: &'a str,
    pub path: &'a str,
    pub ecosystem: Ecosystem,
}

impl Taken<'_> {
    fn raw(&self, name: &str, at: usize) -> Raw {
        Raw {
            kind: UseKind::Package,
            name: name.to_owned(),
            target: Target::Package {
                ecosystem: self.ecosystem,
                key: key(self.ecosystem, name),
            },
            written: None,
            path: self.path.to_owned(),
            line: line_of(self.text, at),
            is_internal: false,
            edit: None,
            whole: None,
            lock: None,
        }
    }

    /// A package with a constraint, written in `within`.
    fn with_spec(&self, name: &str, spec: &str, within: &Range<usize>) -> Raw {
        let mut raw = self.raw(name, within.start);
        let spec = spec.trim();
        raw.written = (!spec.is_empty()).then(|| spec.to_owned());
        raw.edit = version_in(spec).and_then(|part| {
            let place = find(self.text, within, spec)?;
            Some(Edit::replace(
                place.start + part.start..place.start + part.end,
            ))
        });
        raw
    }

    fn with_git(
        &self,
        name: &str,
        (project, reference): (Project, Option<&str>),
        within: &Range<usize>,
    ) -> Raw {
        let mut raw = self.raw(name, within.start);
        raw.is_internal = true;
        raw.target = Target::Project {
            host: Some(project.host),
            path: project.path,
        };
        raw.written = reference.map(str::to_owned);
        raw.edit = reference
            .filter(|reference| !reference.is_empty())
            .and_then(|reference| Some(Edit::replace(find(self.text, within, reference)?)));
        raw
    }

    /// `sdk[http]>=1.2 ; python_version > "3.9"`, as Python writes a dependency.
    pub(crate) fn requirement(&self, line: &str, within: &Range<usize>) -> Option<Raw> {
        let parts = Requirement::of(line)?;
        if let Some(address) = parts.address {
            let git = from_git(address, '@').filter(|_| address.starts_with("git+"))?;
            return Some(self.with_git(parts.name, git, within));
        }
        let mut raw = self.with_spec(parts.name, parts.spec, within);
        if raw.written.is_none() {
            // Behind the name and its extras is the place for a version that is not there.
            raw.edit = find(self.text, within, parts.named).map(|place| Edit {
                range: place.end..place.end,
                before: "==".to_owned(),
                after: String::new(),
                quote: false,
            });
        }
        if parts.has_hash {
            // The hash belongs to the version and would have to change with it.
            raw.edit = None;
        }
        Some(raw)
    }
}

/// A dependency as Python writes it, taken apart.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Requirement<'a> {
    pub name: &'a str,
    pub extras: Vec<&'a str>,
    /// What stands behind `@`: where it comes from in place of an index.
    pub address: Option<&'a str>,
    /// The versions that are allowed. Empty where none is named.
    pub spec: &'a str,
    /// The condition behind `;`.
    pub marker: Option<&'a str>,
    /// The name with its extras, as written.
    named: &'a str,
    has_hash: bool,
}

impl<'a> Requirement<'a> {
    /// `None` for what is no dependency by name: a path, a link, an option.
    pub fn of(line: &'a str) -> Option<Self> {
        static NAME: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"^\s*([A-Za-z0-9][\w.\-]*)\s*(?:\[([^\]]*)\])?\s*")
                .expect("the pattern is valid")
        });
        let found = NAME.captures(line)?;
        let (whole, name) = (found.get(0)?, found.get(1)?);
        let extras = found.get(2).map_or("", |extras| extras.as_str());
        let extras = extras.split(',').map(str::trim);
        let rest = &line[whole.end()..];
        let mut parts = Self {
            name: name.as_str(),
            extras: extras.filter(|extra| !extra.is_empty()).collect(),
            address: None,
            spec: "",
            marker: None,
            named: line[..whole.end()].trim(),
            has_hash: rest.contains("--hash") || rest.trim_end().ends_with('\\'),
        };
        let condition = |marker: &'a str| Some(marker.trim()).filter(|marker| !marker.is_empty());
        if let Some(address) = rest.strip_prefix('@') {
            parts.address = Some(address.split_whitespace().next()?);
            // An address may have a `;` of its own, so the condition stands apart from it.
            parts.marker = address
                .split_once(" ;")
                .and_then(|(_, marker)| condition(marker));
            return Some(parts);
        }
        let mut halves = rest.splitn(2, ';');
        let spec = halves.next()?.split(" --").next()?;
        let is_spec = spec.is_empty()
            || spec
                .trim_start()
                .starts_with(['=', '<', '>', '~', '!', '(']);
        parts.spec = spec;
        parts.marker = halves.next().and_then(condition);
        is_spec.then_some(parts)
    }
}

pub(crate) fn requirements(text: &str, path: &str) -> Manifest {
    let mut manifest = Manifest::default();
    let taken = Taken {
        text,
        path,
        ecosystem: Ecosystem::Python,
    };
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let start = at;
        at += line.len();
        let line = line.trim_end_matches(['\r', '\n']);
        let line = line.split(" #").next().unwrap_or(line);
        let written = line.trim();
        if written.starts_with('#') || written.is_empty() {
            continue;
        }
        if written.starts_with('-') {
            let mut words = written
                .split(['=', ' ', '\t'])
                .filter(|word| !word.is_empty());
            let option = words.next().unwrap_or("");
            if ["-i", "--index-url", "--extra-index-url"].contains(&option) {
                manifest.indexes.extend(words.next().map(str::to_owned));
            }
            continue;
        }
        manifest
            .uses
            .extend(taken.requirement(line, &(start..start + line.len())));
    }
    manifest
}

/// The addresses in `.npmrc` and `pip.conf`; for npm with the scope they are for.
pub(crate) fn index_settings(text: &str) -> Vec<(Option<String>, String)> {
    let lines = text.lines().map(str::trim);
    let settings = lines.filter_map(|line| {
        let (key, value) = line.split_once('=')?;
        let (key, value) = (key.trim(), value.trim().trim_matches('"'));
        let scope = key.strip_suffix(":registry").map(str::to_owned);
        let is_index =
            scope.is_some() || ["registry", "index-url", "extra-index-url"].contains(&key);
        is_index.then(|| (scope, value.to_owned()))
    });
    settings.collect()
}

pub(crate) fn package_json(text: &str, path: &str) -> Manifest {
    // JSON is YAML, and this reader knows where every value stands.
    let parsed = yaml::parse(text, FileId::default());
    let mut manifest = Manifest::default();
    let Some(root) = parsed.documents.first() else {
        return manifest;
    };
    let word = |key: &str| root.get(key).and_then(|node| node.text());
    manifest.description = word("description").map(str::to_owned);
    if let Some(name) = word("name").filter(|_| word("private") != Some("true")) {
        let at = root.get("name").map_or(0, |node| node.span.start);
        manifest.published = Some(Published {
            ecosystem: Ecosystem::Npm,
            name: name.to_owned(),
            path: path.to_owned(),
            line: line_of(text, at),
            is_built: root.get("publishConfig").is_some(),
            is_evident: false,
        });
    }
    let registry = root
        .get("publishConfig")
        .and_then(|node| node.get("registry"));
    let registry = registry.and_then(|node| node.text());
    manifest.indexes.extend(registry.map(str::to_owned));
    let taken = Taken {
        text,
        path,
        ecosystem: Ecosystem::Npm,
    };
    for section in [
        "dependencies",
        "devDependencies",
        "optionalDependencies",
        "peerDependencies",
    ] {
        let entries = root.get(section).and_then(|node| node.map());
        for entry in entries.into_iter().flatten() {
            manifest
                .uses
                .extend(npm_use(&taken, &entry.key, &entry.value));
        }
    }
    manifest
}

fn npm_use(taken: &Taken, name: &str, value: &Node) -> Option<Raw> {
    let spec = value.text()?;
    let within = value.span.start..value.span.end;
    if spec.starts_with("git") || spec.contains(".git#") {
        let (project, reference) = from_git(spec, '#')?;
        // `#semver:^1` is a range over tags.
        let reference = reference.map(|text| text.strip_prefix("semver:").unwrap_or(text));
        return Some(taken.with_git(name, (project, reference), &within));
    }
    // Paths, links and other names are no versions.
    (!spec.contains([':', '/'])).then(|| taken.with_spec(name, spec, &within))
}

pub(crate) type Value<'a> = Spanned<DeValue<'a>>;

pub(crate) fn table<'a, 'b>(value: Option<&'b Value<'a>>) -> Option<&'b DeTable<'a>> {
    value?.get_ref().as_table()
}

pub(crate) fn text_of<'b>(value: Option<&'b Value<'_>>) -> Option<&'b str> {
    value?.get_ref().as_str()
}

pub(crate) fn pyproject(text: &str, path: &str) -> Manifest {
    let mut manifest = Manifest::default();
    let Ok(document) = DeTable::parse(text) else {
        return manifest;
    };
    let root = document.get_ref();
    let taken = Taken {
        text,
        path,
        ecosystem: Ecosystem::Python,
    };
    let project = table(root.get("project"));
    let tools = table(root.get("tool"));
    let poetry = tools.and_then(|tools| table(tools.get("poetry")));
    let uv = tools.and_then(|tools| table(tools.get("uv")));

    for about in [project, poetry].into_iter().flatten() {
        manifest.description = manifest
            .description
            .or(text_of(about.get("description")).map(str::to_owned));
        if let Some(name) = about.get("name").filter(|_| manifest.published.is_none()) {
            let shown = name.get_ref().as_str().unwrap_or_default().to_owned();
            manifest.published = Some(Published {
                ecosystem: Ecosystem::Python,
                name: shown,
                path: path.to_owned(),
                line: line_of(text, name.span().start),
                is_built: root.get("build-system").is_some(),
                is_evident: false,
            });
        }
    }

    // What uv is told about where single packages come from.
    let mut elsewhere = HashSet::new();
    let sources = uv.and_then(|uv| table(uv.get("sources")));
    let mut from_index = HashSet::new();
    for (name, source) in sources.into_iter().flatten() {
        let name = name.get_ref().as_ref();
        let Some(about) = source.get_ref().as_table() else {
            continue;
        };
        if about.get("index").is_some() {
            from_index.insert(key(Ecosystem::Python, name));
        } else {
            elsewhere.insert(key(Ecosystem::Python, name));
            manifest.uses.extend(git_table(&taken, name, source));
        }
    }

    let mut lists: Vec<&Value> = Vec::new();
    if let Some(project) = project {
        lists.extend(project.get("dependencies"));
        let optional = table(project.get("optional-dependencies"));
        lists.extend(optional.into_iter().flatten().map(|(_, list)| list));
    }
    let groups = table(root.get("dependency-groups"));
    lists.extend(groups.into_iter().flatten().map(|(_, list)| list));
    for item in lists
        .into_iter()
        .filter_map(|list| list.get_ref().as_array())
        .flatten()
    {
        let Some(line) = item.get_ref().as_str() else {
            continue;
        };
        let Some(mut raw) = taken.requirement(line, &item.span()) else {
            continue;
        };
        if let Target::Package { key, .. } = &raw.target {
            if elsewhere.contains(key) {
                continue;
            }
            raw.is_internal |= from_index.contains(key);
        }
        manifest.uses.push(raw);
    }

    if let Some(poetry) = poetry {
        let mut tables: Vec<&DeTable> = Vec::new();
        tables.extend(table(poetry.get("dependencies")));
        tables.extend(table(poetry.get("dev-dependencies")));
        let groups = table(poetry.get("group"));
        let groups = groups.into_iter().flatten();
        tables.extend(
            groups.filter_map(|(_, group)| table(group.get_ref().as_table()?.get("dependencies"))),
        );
        for (name, value) in tables.into_iter().flatten() {
            manifest
                .uses
                .extend(poetry_use(&taken, name.get_ref().as_ref(), value));
        }
    }

    let lists = [
        uv.and_then(|uv| uv.get("index")),
        poetry.and_then(|poetry| poetry.get("source")),
    ];
    let indexes = lists.into_iter().flatten();
    let indexes = indexes
        .filter_map(|list| list.get_ref().as_array())
        .flatten();
    let addresses = indexes.filter_map(|index| text_of(index.get_ref().as_table()?.get("url")));
    manifest.indexes.extend(addresses.map(str::to_owned));
    let single = uv.and_then(|uv| text_of(uv.get("index-url")));
    manifest.indexes.extend(single.map(str::to_owned));
    manifest
}

pub(crate) fn git_table(taken: &Taken, name: &str, value: &Value) -> Option<Raw> {
    let about = value.get_ref().as_table()?;
    let project = Project::from_address(text_of(about.get("git"))?)?;
    let reference = ["tag", "rev", "branch"]
        .iter()
        .find_map(|key| about.get(*key));
    let within = reference.map_or_else(|| value.span(), Spanned::span);
    let git = (project, text_of(reference));
    Some(taken.with_git(name, git, &within))
}

pub(crate) fn poetry_use(taken: &Taken, name: &str, value: &Value) -> Option<Raw> {
    if name == "python" {
        return None;
    }
    if let Some(spec) = value.get_ref().as_str() {
        return Some(taken.with_spec(name, spec, &value.span()));
    }
    let about = value.get_ref().as_table()?;
    if about.get("git").is_some() {
        return git_table(taken, name, value);
    }
    let version = about.get("version")?;
    let mut raw = taken.with_spec(name, version.get_ref().as_str()?, &version.span());
    raw.is_internal = about.get("source").is_some();
    Some(raw)
}

/// Marks the npm packages whose scope `.npmrc` sends to a registry of its own.
pub(crate) fn mark_scopes(uses: &mut [Raw], scopes: &HashMap<String, String>) {
    for raw in uses {
        if let Target::Package {
            ecosystem: Ecosystem::Npm,
            key,
        } = &raw.target
        {
            let scope = key.split('/').next().unwrap_or_default();
            raw.is_internal |= scopes.contains_key(scope);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn summary(text: &str, uses: &[Raw]) -> Vec<(String, Option<String>, Option<String>)> {
        let part = |raw: &Raw| {
            let edit = raw.edit.as_ref()?;
            Some(text[edit.range.clone()].to_owned())
        };
        uses.iter()
            .map(|raw| (raw.name.clone(), raw.written.clone(), part(raw)))
            .collect()
    }

    fn row(
        name: &str,
        written: &str,
        part: Option<&str>,
    ) -> (String, Option<String>, Option<String>) {
        let some = |text: &str| (!text.is_empty()).then(|| text.to_owned());
        (name.to_owned(), some(written), part.map(str::to_owned))
    }

    #[test]
    fn requirements_name_versions_in_many_ways() {
        let text = "# own\n--extra-index-url https://packages.example.com/simple\r\nacme-sdk==1.2.0  # keep\r\nAcme_Tools[http] ~= 2.1 ; python_version > '3.9'\nother>=1,<2\nbare\nlocked==1.0 --hash=sha256:ab\ngit-sdk @ git+https://git.example.com/sdk/py.git@v1.4.0\n-e .\n./local\n";
        let manifest = requirements(text, "requirements.txt");
        assert_eq!(manifest.indexes, ["https://packages.example.com/simple"]);
        let expected = [
            row("acme-sdk", "==1.2.0", Some("1.2.0")),
            row("Acme_Tools", "~= 2.1", Some("2.1")),
            row("other", ">=1,<2", None),
            row("bare", "", Some("")),
            row("locked", "==1.0", None),
            row("git-sdk", "v1.4.0", Some("v1.4.0")),
        ];
        assert_eq!(summary(text, &manifest.uses), expected);
        assert_eq!(manifest.uses[0].line, 3);
    }

    #[test]
    fn a_package_json_is_read_with_tabs_and_places() {
        let text = "{\n\t\"name\": \"@acme/ui\",\n\t\"publishConfig\": {\"registry\": \"https://packages.example.com/npm/\"},\n\t\"dependencies\": {\n\t\t\"@acme/sdk\": \"^1.2.0\",\n\t\t\"near\": \"workspace:*\",\n\t\t\"wide\": \">=1 <2\"\n\t},\n\t\"devDependencies\": { \"tool\": \"git+ssh://git@git.example.com/platform/tool.git#v3.0.0\" }\n}\n";
        let manifest = package_json(text, "package.json");
        let published = manifest.published.unwrap();
        assert_eq!((published.name.as_str(), published.line), ("@acme/ui", 2));
        assert!(published.is_built);
        let expected = [
            row("@acme/sdk", "^1.2.0", Some("1.2.0")),
            row("wide", ">=1 <2", None),
            row("tool", "v3.0.0", Some("v3.0.0")),
        ];
        assert_eq!(summary(text, &manifest.uses), expected);
        assert_eq!(manifest.uses[0].line, 5);
    }

    #[test]
    fn a_pyproject_names_packages_for_uv_and_poetry() {
        let text = r#"[project]
name = "storefront"
dependencies = [
  "acme-sdk==1.2.0", # the SDK
  "from-git",
  'plain>=3',
]
[project.optional-dependencies]
extra = ["acme-tools~=2.0"]
[tool.uv.sources]
acme-sdk = { index = "internal" }
from-git = { git = "https://git.example.com/sdk/py.git", tag = "v1.0.0" }
[[tool.uv.index]]
name = "internal"
url = "https://packages.example.com/simple"
[tool.poetry.dependencies]
python = "^3.11"
other = { version = "^4.1", source = "internal" }
"#;
        let manifest = pyproject(text, "pyproject.toml");
        let expected = [
            row("from-git", "v1.0.0", Some("v1.0.0")),
            row("acme-sdk", "==1.2.0", Some("1.2.0")),
            row("plain", ">=3", Some("3")),
            row("acme-tools", "~=2.0", Some("2.0")),
            row("other", "^4.1", Some("4.1")),
        ];
        assert_eq!(summary(text, &manifest.uses), expected);
        let internal: Vec<_> = manifest.uses.iter().map(|raw| raw.is_internal).collect();
        assert_eq!(internal, [true, true, false, false, true]);
        assert_eq!(manifest.indexes, ["https://packages.example.com/simple"]);
    }
}
