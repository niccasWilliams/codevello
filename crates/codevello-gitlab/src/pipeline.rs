//! A pipeline as GitLab would put it together from a file and everything it includes.

use crate::include::{includes, Gap, Include, Located, Site, Standing, Workspace};
use crate::merge::{self, Budget};
use crate::yaml::{FileId, Map, Node, Parsed, Span, Value};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// GitLab accepts 150 by default, and an administrator can raise it.
const MAX_INCLUDES: usize = 400;
/// GitLab stops at eleven levels.
const MAX_EXTENDS: usize = 11;
const MAX_REFERENCES: usize = 10;

/// Top-level keys that are no jobs.
pub const GLOBAL_KEYS: [&str; 11] = [
    "after_script",
    "before_script",
    "cache",
    "default",
    "image",
    "include",
    "services",
    "spec",
    "stages",
    "variables",
    "workflow",
];

pub const DEFAULT_STAGES: [&str; 3] = ["build", "test", "deploy"];

/// An input a file declares in its `spec` header.
#[derive(Debug, Clone)]
pub struct Input {
    pub name: String,
    pub key_span: Span,
    pub description: Option<String>,
    pub default: Option<Arc<Node>>,
    pub options: Vec<String>,
    /// `string` unless something else is written.
    pub kind: String,
    pub regex: Option<String>,
    /// Default and options depend on other inputs.
    pub has_rules: bool,
}

impl Input {
    pub fn is_required(&self) -> bool {
        self.default.is_none() && !self.has_rules
    }
}

/// The inputs of a file. `complete` is false if some are declared where nobody could look.
#[derive(Debug, Clone, Default)]
pub struct Inputs {
    pub list: Vec<Input>,
    pub complete: bool,
}

impl Inputs {
    pub fn get(&self, name: &str) -> Option<&Input> {
        self.list.iter().find(|input| input.name == name)
    }
}

/// An `include` that led to a file.
#[derive(Debug, Clone)]
pub struct Included {
    pub include: Include,
    pub located: Located,
}

/// A place where a job is written, whole or in part.
#[derive(Debug, Clone)]
pub struct Definition {
    pub key_span: Span,
    pub value: Arc<Node>,
}

#[derive(Debug)]
pub struct Pipeline {
    /// The file it starts with.
    pub entry: FileId,
    /// Everything merged, `include` left out.
    pub root: Arc<Node>,
    /// Every file that takes part.
    pub files: HashSet<FileId>,
    pub included: Vec<Included>,
    /// The includes that led nowhere, wherever they are written.
    pub gaps: Vec<(Include, Gap)>,
    /// Where each top-level key is written; the last place is the one that counts most.
    pub definitions: HashMap<String, Vec<Definition>>,
}

/// The two parts of a file.
pub struct Parts {
    pub spec: Option<Arc<Node>>,
    pub config: Option<Arc<Node>>,
}

pub fn parts(parsed: &Parsed) -> Parts {
    let documents = &parsed.documents;
    let spec = documents
        .first()
        .and_then(|first| first.get("spec"))
        .cloned();
    let config = match documents.len() {
        // A file with nothing but its header so far.
        1 if spec.is_some() && documents[0].map().is_some_and(|map| map.0.len() == 1) => None,
        _ => documents.last().cloned(),
    };
    Parts { spec, config }
}

impl Workspace {
    /// The inputs of a file, including those it takes from others with `spec:include`.
    pub fn inputs(&mut self, file: FileId, site: &Site) -> Inputs {
        let source = Arc::clone(self.files.get(file));
        let Some(spec) = parts(&source.parsed).spec else {
            return Inputs {
                list: Vec::new(),
                complete: true,
            };
        };
        let mut inputs = Inputs {
            list: Vec::new(),
            complete: true,
        };
        for include in spec.get("include").map(includes).unwrap_or_default() {
            let Ok(found) = self.locate(&include.ask, site, site) else {
                inputs.complete = false;
                continue;
            };
            for located in found {
                let source = self.files.get(located.file);
                let declared = source
                    .parsed
                    .documents
                    .last()
                    .and_then(|root| root.get("inputs"));
                inputs
                    .list
                    .extend(declared.map(declarations).unwrap_or_default());
            }
        }
        let own = spec.get("inputs").map(declarations).unwrap_or_default();
        inputs.list.extend(own);
        inputs
    }

    /// Puts together the pipeline that starts with `file`.
    pub fn pipeline(&mut self, file: FileId, site: &Site) -> Pipeline {
        let mut loader = Loader {
            workspace: self,
            root: site.clone(),
            path: Vec::new(),
            count: 0,
            budget: Budget::default(),
            pipeline: Pipeline {
                entry: file,
                root: Arc::new(Node::null(Span {
                    file,
                    start: 0,
                    end: 0,
                })),
                files: HashSet::new(),
                included: Vec::new(),
                gaps: Vec::new(),
                definitions: HashMap::new(),
            },
        };
        let root = loader.load(file, site, None);
        let mut pipeline = loader.pipeline;
        pipeline.root = root;
        pipeline
    }
}

pub fn declarations(node: &Arc<Node>) -> Vec<Input> {
    let entries = node.map().map(Map::iter).into_iter().flatten();
    let declared = entries.map(|entry| {
        let about = &entry.value;
        let text = |key: &str| {
            about
                .get(key)
                .and_then(|value| value.text())
                .map(str::to_owned)
        };
        let options = about.get("options").map(Node::items).unwrap_or_default();
        Input {
            name: entry.key.clone(),
            key_span: entry.key_span,
            description: text("description"),
            default: about.get("default").cloned(),
            options: options
                .iter()
                .filter_map(|option| option.text().map(str::to_owned))
                .collect(),
            kind: text("type").unwrap_or_else(|| "string".to_owned()),
            regex: text("regex"),
            has_rules: about.get("rules").is_some(),
        }
    });
    declared.collect()
}

struct Loader<'a> {
    workspace: &'a mut Workspace,
    root: Site,
    /// The files being loaded, from the entry to the current one.
    path: Vec<FileId>,
    count: usize,
    budget: Budget,
    pipeline: Pipeline,
}

impl Loader<'_> {
    /// The configuration of `file` merged over that of everything it includes.
    fn load(&mut self, file: FileId, site: &Site, given: Option<&Arc<Node>>) -> Arc<Node> {
        self.pipeline.files.insert(file);
        self.path.push(file);
        let source = Arc::clone(self.workspace.files.get(file));
        let nothing = || {
            Arc::new(Node {
                value: Value::Map(Map::default()),
                span: Span {
                    file,
                    start: 0,
                    end: 0,
                },
                tag: None,
            })
        };
        let Parts { spec, config } = parts(&source.parsed);
        let mut config = config
            .filter(|config| config.map().is_some())
            .unwrap_or_else(nothing);
        if spec.is_some() {
            let inputs = self.workspace.inputs(file, site);
            let mut values = HashMap::new();
            for input in &inputs.list {
                let given = given.and_then(|given| given.get(&input.name));
                if let Some(value) = given.or(input.default.as_ref()) {
                    values.insert(input.name.clone(), Arc::clone(value));
                }
            }
            config = merge::fill(&config, &values, &mut self.budget);
        }
        let mut merged = nothing();
        for include in config.get("include").map(includes).unwrap_or_default() {
            match self.include(&include, site) {
                Ok(parts) => {
                    for part in parts {
                        merged = merge::deep(&merged, &part, &mut self.budget);
                    }
                }
                Err(gap) => self.pipeline.gaps.push((include, gap)),
            }
        }
        let mut own = Map::default();
        for entry in config.map().into_iter().flatten() {
            if entry.key == "include" {
                continue;
            }
            own.0.push(entry.clone());
            let definitions = self
                .pipeline
                .definitions
                .entry(entry.key.clone())
                .or_default();
            // The same file included twice defines nothing twice.
            definitions.retain(|known| known.key_span != entry.key_span);
            definitions.push(Definition {
                key_span: entry.key_span,
                value: Arc::clone(&entry.value),
            });
        }
        let own = Arc::new(Node {
            value: Value::Map(own),
            span: config.span,
            tag: None,
        });
        self.path.pop();
        merge::deep(&merged, &own, &mut self.budget)
    }

    fn include(&mut self, include: &Include, site: &Site) -> Result<Vec<Arc<Node>>, Gap> {
        let found = self.workspace.locate(&include.ask, site, &self.root)?;
        let mut parts = Vec::new();
        for located in found {
            self.count += 1;
            if self.count > MAX_INCLUDES {
                return Err(Gap::TooMany);
            }
            self.pipeline.included.push(Included {
                include: include.clone(),
                located: located.clone(),
            });
            if self.path.contains(&located.file) {
                return Err(Gap::Circle(located.path));
            }
            let inputs = include.entry.get("inputs");
            parts.push(self.load(located.file, &located.site, inputs));
        }
        Ok(parts)
    }
}

/// Something wrong with the `extends` of a job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExtendsProblem {
    /// The base, and where it is named.
    Unknown {
        name: String,
        span: Span,
    },
    Circle {
        name: String,
        span: Span,
    },
    TooDeep {
        span: Span,
    },
}

/// A job with everything it extends.
#[derive(Debug, Clone)]
pub struct Job {
    pub node: Arc<Node>,
    /// The jobs it takes from, nearest first.
    pub bases: Vec<String>,
    pub problems: Vec<ExtendsProblem>,
}

impl Pipeline {
    pub fn get(&self, key: &str) -> Option<&Arc<Node>> {
        self.root.get(key)
    }

    /// The jobs in order, the hidden ones that start with a dot among them.
    pub fn jobs(&self) -> impl Iterator<Item = (&str, &Arc<Node>)> {
        let entries = self.root.map().into_iter().flatten();
        entries
            .filter(|entry| is_job(&entry.key, &entry.value))
            .map(|entry| (entry.key.as_str(), &entry.value))
    }

    pub fn has_job(&self, name: &str) -> bool {
        self.get(name).is_some_and(|node| is_job(name, node))
    }

    pub fn definitions(&self, key: &str) -> &[Definition] {
        self.definitions.get(key).map_or(&[], Vec::as_slice)
    }

    /// The stages in order, with those GitLab adds.
    pub fn stages(&self) -> Vec<String> {
        let mut stages = vec![".pre".to_owned()];
        match self.get("stages") {
            Some(node) if !node.is_null() => {
                let named = node.items().into_iter().filter_map(|stage| stage.text());
                let named = named.filter(|stage| ![".pre", ".post"].contains(stage));
                stages.extend(named.map(str::to_owned));
            }
            _ => stages.extend(DEFAULT_STAGES.map(str::to_owned)),
        }
        stages.push(".post".to_owned());
        stages
    }

    /// Whether everything the pipeline is made of was found in the state GitLab would take, so
    /// that what is missing here is missing there too.
    pub fn is_whole(&self) -> bool {
        let known = |gap: &Gap| {
            matches!(
                gap,
                Gap::NoFile { certain: true, .. }
                    | Gap::NotOnServer { .. }
                    | Gap::Outside(_)
                    | Gap::Circle(_)
            )
        };
        let exact = |included: &Included| {
            !matches!(
                included.located.standing,
                Standing::Other { .. } | Standing::Loading { .. }
            )
        };
        self.gaps.iter().all(|(_, gap)| known(gap))
            && self.included.iter().all(exact)
            && !self
                .root
                .map()
                .into_iter()
                .flatten()
                .any(|entry| merge::is_open(&entry.key))
    }

    /// Whether everything comes from the repository of the entry file itself.
    pub fn is_own(&self) -> bool {
        (self.included.iter()).all(|included| included.located.standing == Standing::Beside)
    }

    /// The job as it runs, before `!reference` and `default` are looked at.
    pub fn job(&self, name: &str) -> Option<Job> {
        let mut resolver = Resolver {
            pipeline: self,
            path: Vec::new(),
            bases: Vec::new(),
            problems: Vec::new(),
            budget: Budget::default(),
        };
        let node = resolver.resolve(name)?;
        Some(Job {
            node,
            bases: resolver.bases,
            problems: resolver.problems,
        })
    }

    /// What `!reference [job, key, …]` stands for.
    pub fn reference(&self, path: &[&str]) -> Option<Arc<Node>> {
        let (first, rest) = path.split_first()?;
        let mut node = self
            .job(first)
            .map_or_else(|| self.get(first).cloned(), |job| Some(job.node))?;
        for key in rest {
            node = match &node.value {
                Value::Seq(items) => items.get(key.parse::<usize>().ok()?)?.clone(),
                _ => node.get(key)?.clone(),
            };
        }
        Some(node)
    }

    /// `node` with every `!reference` in it replaced by what it stands for.
    pub fn without_references(&self, node: &Arc<Node>) -> Arc<Node> {
        self.replace(node, 0, &mut Budget::default())
    }

    fn replace(&self, node: &Arc<Node>, depth: usize, budget: &mut Budget) -> Arc<Node> {
        if !budget.spend(1) {
            return Arc::clone(node);
        }
        if let Some(path) = node.reference() {
            let target = (depth < MAX_REFERENCES)
                .then(|| self.reference(&path))
                .flatten();
            return target.map_or_else(
                || Arc::clone(node),
                |target| self.replace(&target, depth + 1, budget),
            );
        }
        let value = match &node.value {
            Value::Seq(items) => {
                let mut all = Vec::with_capacity(items.len());
                for item in items {
                    let new = self.replace(item, depth, budget);
                    match &new.value {
                        Value::Seq(more) if item.reference().is_some() => {
                            all.extend(more.iter().cloned());
                        }
                        _ => all.push(new),
                    }
                }
                Value::Seq(all)
            }
            Value::Map(map) => {
                let mut map = map.clone();
                for entry in &mut map.0 {
                    entry.value = self.replace(&entry.value, depth, budget);
                }
                Value::Map(map)
            }
            _ => return Arc::clone(node),
        };
        Arc::new(Node {
            value,
            span: node.span,
            tag: node.tag.clone(),
        })
    }
}

pub fn is_job(key: &str, value: &Node) -> bool {
    !GLOBAL_KEYS.contains(&key) && value.map().is_some()
}

struct Resolver<'a> {
    pipeline: &'a Pipeline,
    path: Vec<String>,
    bases: Vec<String>,
    problems: Vec<ExtendsProblem>,
    budget: Budget,
}

impl Resolver<'_> {
    fn resolve(&mut self, name: &str) -> Option<Arc<Node>> {
        let own = self.pipeline.get(name).filter(|node| is_job(name, node))?;
        let Some(extends) = own.get("extends") else {
            return Some(Arc::clone(own));
        };
        self.path.push(name.to_owned());
        let mut merged: Option<Arc<Node>> = None;
        for base in extends.items() {
            let Some(name) = base.text().filter(|name| !name.is_empty()) else {
                continue;
            };
            let (name, span) = (name.to_owned(), base.span);
            if self.path.contains(&name) {
                self.problems.push(ExtendsProblem::Circle { name, span });
                continue;
            }
            if self.path.len() > MAX_EXTENDS || !self.budget.spend(100) {
                self.problems.push(ExtendsProblem::TooDeep { span });
                continue;
            }
            if !self.bases.contains(&name) {
                self.bases.push(name.clone());
            }
            let Some(node) = self.resolve(&name) else {
                self.bases.retain(|known| *known != name);
                self.problems.push(ExtendsProblem::Unknown { name, span });
                continue;
            };
            merged = Some(match merged {
                Some(before) => merge::deep(&before, &node, &mut self.budget),
                None => node,
            });
        }
        self.path.pop();
        let whole = match merged {
            Some(merged) => merge::deep(&merged, own, &mut self.budget),
            None => Arc::clone(own),
        };
        let mut map = whole.map()?.clone();
        map.0.retain(|entry| entry.key != "extends");
        Some(Arc::new(Node {
            value: Value::Map(map),
            span: own.span,
            tag: None,
        }))
    }
}
