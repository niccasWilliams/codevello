//! An open file together with the pipeline it takes part in.

use crate::include::{includes, At, Include, Site, Standing, Workspace};
use crate::merge::is_open;
use crate::pipeline::{is_job, parts, Pipeline};
use crate::source::Source;
use crate::yaml::{FileId, Map, Node, Span};
use codevello_core::SecretRedactor;
use regex::Regex;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, LazyLock};

/// The file GitLab starts with unless a project says otherwise.
pub const ENTRY: &str = ".gitlab-ci.yml";
/// Shown in place of a value that looks like a credential.
pub const HIDDEN: &str = "(hidden)";

pub struct View {
    pub file: FileId,
    pub source: Arc<Source>,
    pub site: Site,
    /// The path inside the repository.
    pub path: String,
    pub pipeline: Pipeline,
    /// The pipeline starts with this very file. What is missing in the pipeline of another file
    /// may be brought in by whoever includes that file.
    pub is_entry: bool,
    /// Where the files of the pipeline are, by their id.
    places: HashMap<FileId, (Site, String, Standing)>,
}

/// Where something is written, for a person and for an editor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Origin {
    /// `ci/build.yml:12`, with the project in front if it is another one.
    pub label: String,
    pub span: Span,
    /// From the file that is open.
    pub is_here: bool,
}

impl Workspace {
    /// Reads the file at `path` with its pipeline. `None` if it is no pipeline file.
    pub fn view(&mut self, path: &Path) -> Option<View> {
        let file = self.files.read(path)?;
        let (site, inside) = self.site_of(path);
        let source = Arc::clone(self.files.get(file));
        let mut entry = None;
        if inside != ENTRY {
            // A part of the pipeline of its own repository is best seen in there.
            entry = self
                .read(&site, ENTRY)
                .ok()
                .map(|main| self.pipeline(main, &site))
                .filter(|pipeline| pipeline.files.contains(&file));
            if entry.is_none() && !looks_like_pipeline(&inside, &source) {
                return None;
            }
        }
        let is_entry = inside == ENTRY;
        let pipeline = entry.unwrap_or_else(|| self.pipeline(file, &site));
        let mut places = HashMap::new();
        for included in &pipeline.included {
            let located = &included.located;
            let place = (
                located.site.clone(),
                located.path.clone(),
                located.standing.clone(),
            );
            places.entry(located.file).or_insert(place);
        }
        if pipeline.entry != file {
            let place = (site.clone(), ENTRY.to_owned(), Standing::Beside);
            places.insert(pipeline.entry, place);
        }
        places.insert(file, (site.clone(), inside.clone(), Standing::Beside));
        Some(View {
            file,
            source,
            site,
            path: inside,
            pipeline,
            is_entry,
            places,
        })
    }
}

impl View {
    /// The configuration in the file itself, behind its header.
    pub fn config(&self) -> Option<Arc<Node>> {
        parts(&self.source.parsed).config
    }

    pub fn place(&self, file: FileId) -> Option<&(Site, String, Standing)> {
        self.places.get(&file)
    }

    pub fn origin(&self, workspace: &Workspace, span: Span) -> Origin {
        let line = workspace.files.get(span.file).position(span.start).line + 1;
        let label = match self.places.get(&span.file) {
            Some((site, path, _)) => match &site.repo {
                Some(repo) if site.root != self.site.root => {
                    format!("{} {path}:{line}", repo.label())
                }
                _ => format!("{path}:{line}"),
            },
            None => format!("line {line}"),
        };
        Origin {
            label,
            span,
            is_here: span.file == self.file,
        }
    }

    /// The includes written in this file, those of `trigger` among them.
    pub fn includes(&self) -> Vec<Include> {
        let config = self.config();
        let entries = config.iter().filter_map(|config| config.map()).flatten();
        let mut found: Vec<Include> = Vec::new();
        for entry in entries {
            if entry.key == "include" {
                found.extend(includes(&entry.value));
            } else if let Some(node) = entry
                .value
                .get("trigger")
                .and_then(|node| node.get("include"))
            {
                found.extend(includes(node));
            }
        }
        let header = parts(&self.source.parsed).spec;
        found.extend(
            header
                .and_then(|spec| spec.get("include").map(includes))
                .unwrap_or_default(),
        );
        found
    }

    /// The `include` a place belongs to: the last one that starts before it.
    pub fn include_at(&self, offset: usize) -> Option<Include> {
        let before = self.includes().into_iter();
        let before = before.filter(|include| include.entry.span.start <= offset);
        before.max_by_key(|include| {
            (
                include.entry.span.start,
                include.span.start <= offset,
                include.span.start,
            )
        })
    }

    /// The jobs written in this file.
    pub fn own_jobs(&self) -> Vec<(String, Span, Arc<Node>)> {
        let config = self.config();
        let entries = config.iter().filter_map(|config| config.map()).flatten();
        entries
            .filter(|entry| is_job(&entry.key, &entry.value))
            .map(|entry| (entry.key.clone(), entry.key_span, Arc::clone(&entry.value)))
            .collect()
    }
}

/// Tells a pipeline file from the many other files in YAML: by its name and folder, or by what
/// only a pipeline has.
pub fn looks_like_pipeline(path: &str, source: &Source) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    if name.ends_with(".gitlab-ci.yml") || name.ends_with(".gitlab-ci.yaml") {
        return true;
    }
    if path.starts_with(".gitlab/ci/") || path.starts_with(".gitlab-ci/") {
        return true;
    }
    // Kubernetes and Compose files have some of the same words, but always one of these too.
    let others = ["apiVersion", "kind", "services", "jobs", "openapi"];
    let mut documents = source.parsed.documents.iter();
    if documents.any(|root| others.iter().any(|key| root.get(key).is_some())) {
        return false;
    }
    let parts = parts(&source.parsed);
    let header = parts.spec.as_ref().and_then(|spec| spec.map());
    if header.is_some_and(|spec| spec.get("inputs").is_some() || spec.get("component").is_some()) {
        return true;
    }
    let Some(config) = parts.config.as_ref().and_then(|config| config.map()) else {
        return false;
    };
    let is_job = |map: &Map| {
        ["script", "extends", "before_script", "trigger", "rules"]
            .iter()
            .any(|key| map.get(key).is_some())
    };
    config
        .iter()
        .any(|entry| entry.value.map().is_some_and(is_job))
}

/// Where a variable gets its value from, the strongest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    /// Entered in the settings as one that GitLab knows.
    Settings,
    Matrix,
    Rule,
    Job,
    Workflow,
    Global,
    Predefined,
}

impl Level {
    pub fn describe(self) -> &'static str {
        match self {
            Self::Settings => "set in GitLab, as entered in your settings",
            Self::Matrix => "from the matrix of the job",
            Self::Rule => "from a rule of the job, if it matches",
            Self::Job => "from the job",
            Self::Workflow => "from a rule of the workflow, if it matches",
            Self::Global => "for all jobs",
            Self::Predefined => "set by GitLab",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Variable {
    pub name: String,
    /// `None` for one without a value that can be shown.
    pub value: Option<String>,
    pub about: String,
    pub level: Level,
    pub span: Option<Span>,
}

impl Workspace {
    /// The variables a place in `job` can use, strongest first. A name can be there more than
    /// once.
    pub fn variables(&self, view: &View, job: Option<&str>) -> Vec<Variable> {
        let mut variables = Vec::new();
        for (name, known) in &self.settings.variables {
            variables.push(Variable {
                name: name.clone(),
                value: known.value.as_ref().map(|value| shown(name, value)),
                about: known.description.clone(),
                level: Level::Settings,
                span: None,
            });
        }
        let mut add = |node: Option<&Arc<Node>>, level| {
            for entry in node.and_then(|node| node.map()).into_iter().flatten() {
                variables.push(variable(
                    entry.key.as_str(),
                    entry.key_span,
                    &entry.value,
                    level,
                ));
            }
        };
        let rules = |node: &Arc<Node>, add: &mut dyn FnMut(Option<&Arc<Node>>, Level), level| {
            for rule in node.get("rules").map(Node::items).unwrap_or_default() {
                add(rule.get("variables"), level);
            }
        };
        if let Some(job) = job.and_then(|job| view.pipeline.job(job)) {
            let node = view.pipeline.without_references(&job.node);
            let matrix = node
                .get("parallel")
                .and_then(|parallel| parallel.get("matrix"));
            for row in matrix.map(Node::items).unwrap_or_default() {
                add(Some(row), Level::Matrix);
            }
            rules(&node, &mut add, Level::Rule);
            add(node.get("variables"), Level::Job);
        }
        if let Some(workflow) = view.pipeline.get("workflow") {
            rules(workflow, &mut add, Level::Workflow);
        }
        let global = view
            .pipeline
            .get("variables")
            .map(|node| view.pipeline.without_references(node));
        add(global.as_ref(), Level::Global);
        variables
    }
}

fn variable(name: &str, span: Span, node: &Node, level: Level) -> Variable {
    let text = |key: &str| {
        node.get(key)
            .and_then(|node| node.text())
            .map(str::to_owned)
    };
    let list = || {
        let items = node.seq()?.iter().filter_map(|item| item.text());
        Some(items.collect::<Vec<_>>().join(", "))
    };
    let value = node
        .text()
        .map(str::to_owned)
        .or_else(|| text("value"))
        .or_else(list);
    Variable {
        name: name.to_owned(),
        value: value.map(|value| shown(name, &value)),
        about: text("description").unwrap_or_default(),
        level,
        span: Some(span),
    }
}

/// A value as it may be shown: not at all if its name or its form says it is a credential.
pub fn shown(name: &str, value: &str) -> String {
    const SENSITIVE: [&str; 9] = [
        "TOKEN",
        "SECRET",
        "PASSWORD",
        "PASSWD",
        "PASSPHRASE",
        "CREDENTIAL",
        "PRIVATE",
        "APIKEY",
        "_KEY",
    ];
    // Another variable, a file or a switch is no secret, whatever it is called.
    let harmless = value.is_empty()
        || value.starts_with(['$', '/', '.'])
        || ["true", "false"].contains(&value);
    let upper = name.to_ascii_uppercase();
    if !harmless && !is_open(value) && SENSITIVE.iter().any(|word| upper.contains(word)) {
        return HIDDEN.to_owned();
    }
    redacted(value)
}

/// The text without anything that has the form of a credential. GitLab's own tokens are added to
/// the forms all of Codevello knows.
pub fn redacted(text: &str) -> String {
    static GITLAB: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\bgl[a-z]{2,8}-[A-Za-z0-9_.\-]{16,}").expect("the pattern is valid")
    });
    // `https://name:password@host` and `https://token@host`. A variable in there is no secret.
    static IN_ADDRESS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(://(?:[^\s/@:]*:)?)[^\s/@:$][^\s/@:]*@").expect("the pattern is valid")
    });
    static NAME: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"://[^\s/@:]{1,15}@").expect("the pattern is valid"));
    let text = GITLAB.replace_all(text, HIDDEN);
    let text = IN_ADDRESS.replace_all(&text, |found: &regex::Captures| {
        // `ssh://git@host` only says who asks.
        if NAME.is_match(&found[0]) {
            found[0].to_owned()
        } else {
            format!("{}{HIDDEN}@", &found[1])
        }
    });
    SecretRedactor::new().redact(&text)
}

/// Whether `site` is the folder as it is, which an editor can open.
pub fn is_on_disk(site: &Site) -> bool {
    site.at == At::Working
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_looks_like_a_credential_is_not_shown() {
        for (name, value) in [
            ("DEPLOY_TOKEN", "abc"),
            ("db_password", "hunter2"),
            ("API_KEY", "x1"),
        ] {
            assert_eq!(shown(name, value), HIDDEN, "{name}");
        }
        let hidden = format!("git::https://ci:{HIDDEN}@git.example.com/a?ref=v1");
        let address = "git::https://ci:hunter2@git.example.com/a?ref=v1";
        assert_eq!(redacted(address), hidden);
        let token = redacted("https://0123456789abcdef0@git.example.com/a");
        assert_eq!(token, format!("https://{HIDDEN}@git.example.com/a"));
        for fine in [
            "ssh://git@git.example.com/a",
            "https://ci:${TOKEN}@git.example.com/a",
            "https://git.example.com/@group/a",
        ] {
            assert_eq!(redacted(fine), fine);
        }
        let form = ["glpat", "abcdefghij0123456789"].join("-");
        assert!(
            !shown("PLAIN", &form).contains("abcdefghij"),
            "recognised by its form"
        );
        for (name, value) in [
            ("IMAGE", "ruby:3"),
            ("TOKEN", "$CI_JOB_TOKEN"),
            ("USE_TOKEN", "true"),
        ] {
            assert_eq!(shown(name, value), value, "{name}");
        }
    }
}
