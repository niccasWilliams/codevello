//! A small made-up company on disk: two groups, five repositories, and the ways they use each
//! other's pipeline files.
#![allow(dead_code)] // Every test file uses its own part of this.

use codevello_gitlab::complete::{complete, Item};
use codevello_gitlab::include::Workspace;
use codevello_gitlab::repos::Repos;
use codevello_gitlab::settings::Settings;
use codevello_gitlab::source::Source;
use codevello_gitlab::view::View;
use codevello_gitlab::yaml::Span;
use codevello_gitlab::{check, images, look};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use tempfile::TempDir;

pub const PYTHON: &str = r#"# Jobs for Python projects.
variables:
  PIP_CACHE_DIR: "$CI_PROJECT_DIR/.cache/pip"
  REGISTRY_PASSWORD: "hunter2hunter2"

# Installs the packages a project names.
# Meant to be extended.
.python:
  image: registry.example.com/python:3.12
  before_script:
    - pip install -r requirements.txt
  variables:
    PYTHONUNBUFFERED: "1"

.python-test:
  extends: .python
  stage: test
  script:
    - pytest
"#;

pub const DEPLOY: &str = r#"spec:
  inputs:
    environment:
      description: "Where to deploy to"
      options: [staging, production]
    replicas:
      type: number
      default: 2
    dry-run:
      type: boolean
      default: false
---
# Rolls out the application.
"deploy-$[[ inputs.environment ]]":
  stage: deploy
  image: registry.example.com/deployer:1
  script:
    - ./deploy --to $[[ inputs.environment ]] --replicas $[[ inputs.replicas ]]
  environment: $[[ inputs.environment ]]
"#;

pub const LINT: &str = r"spec:
  description: Checks the style of the code.
  inputs:
    stage:
      default: test
---
lint:
  stage: $[[ inputs.stage ]]
  script: [make lint]
";

pub const LOCAL_BUILD: &str = r"# What every build has in common.
.build:
  stage: build
  tags: [docker]
  script:
    - make build
";

pub const STOREFRONT: &str = r"include:
  - local: /ci/build.yml
  - project: platform/ci-modules
    ref: v1.0.0
    file: /python.yml
  - project: platform/ci-modules
    ref: v1.0.0
    file: /deploy.yml
    inputs:
      environment: staging

stages: [build, test, deploy]

variables:
  APP: storefront

package:
  extends: .build
  variables:
    TARGET: web

unit:
  extends: .python-test
  needs: [package]
";

pub struct World {
    pub dir: TempDir,
    pub workspace: Workspace,
}

pub fn git(folder: &Path, arguments: &[&str]) {
    let run = Command::new("git")
        .arg("-C")
        .arg(folder)
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "tag.gpgsign=false",
            "-c",
            "core.autocrlf=false",
        ])
        .args(arguments)
        .output()
        .expect("git runs");
    assert!(
        run.status.success(),
        "{arguments:?}: {}",
        String::from_utf8_lossy(&run.stderr)
    );
}

pub fn write(folder: &Path, files: &[(&str, &str)]) {
    for (path, text) in files {
        let path = folder.join(path);
        fs::create_dir_all(path.parent().expect("a folder")).expect("a folder to write to");
        fs::write(path, text).expect("a file to write");
    }
}

/// Makes a repository with one commit, as if it had just been cloned from `address`.
pub fn repo(folder: &Path, address: &str, files: &[(&str, &str)]) {
    fs::create_dir_all(folder).expect("a folder to write to");
    git(folder, &["init", "--quiet", "--initial-branch=main"]);
    git(folder, &["remote", "add", "origin", address]);
    write(folder, files);
    commit(folder, "First");
    git(
        folder,
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/main",
        ],
    );
}

/// Commits everything on the current branch and marks it as fetched.
pub fn commit(folder: &Path, message: &str) {
    git(folder, &["add", "--all"]);
    git(
        folder,
        &["commit", "--quiet", "--allow-empty", "--message", message],
    );
    let branch = Command::new("git")
        .arg("-C")
        .arg(folder)
        .args(["branch", "--show-current"])
        .output();
    let branch = String::from_utf8(branch.expect("git runs").stdout).expect("a name");
    git(
        folder,
        &[
            "update-ref",
            &format!("refs/remotes/origin/{}", branch.trim()),
            "HEAD",
        ],
    );
}

impl World {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().expect("a folder");
        let at = |path: &str| dir.path().join(path);
        let modules = at("platform/ci-modules");
        repo(
            &modules,
            "https://git.example.com/platform/ci-modules.git",
            &[
                ("python.yml", PYTHON),
                ("deploy.yml", DEPLOY),
                ("README.md", "# Modules\n"),
            ],
        );
        git(&modules, &["tag", "v1.0.0"]);
        // The branch went on since: a new template, and a new input without a default.
        write(
            &modules,
            &[
                (
                    "python.yml",
                    &format!(
                        "{PYTHON}\n.python-audit:\n  extends: .python\n  script: [pip-audit]\n"
                    ),
                ),
                (
                    "deploy.yml",
                    &DEPLOY.replace(
                        "    replicas:",
                        "    region:\n      description: \"Which data centre\"\n    replicas:",
                    ),
                ),
            ],
        );
        commit(&modules, "Second");
        git(&modules, &["tag", "v1.1.0"]);
        repo(
            &at("platform/tools/components"),
            "git@git.example.com:platform/tools/components.git",
            &[
                ("templates/lint.yml", LINT),
                ("templates/scan/template.yml", LINT),
                ("templates/scan/notes.yml", "a: 1\n"),
            ],
        );
        git(&at("platform/tools/components"), &["tag", "2.3.0"]);
        repo(
            &at("shop/storefront"),
            "ssh://git@git.example.com:2222/shop/storefront.git",
            &[
                (".gitlab-ci.yml", STOREFRONT),
                ("ci/build.yml", LOCAL_BUILD),
            ],
        );
        repo(
            &at("shop/payments"),
            "https://git.example.com/shop/payments.git",
            &[(
                ".gitlab-ci.yml",
                "stages: [build]\nbuild:\n  stage: build\n  image: registry.example.com/python:3.12\n  services:\n    - name: $DB_IMAGE\n    - postgres:16\n  script: [make]\n",
            )],
        );
        repo(
            &at("shop/unnamed"),
            "/srv/git/unnamed.git",
            &[("jobs.yml", ".odd:\n  script: [x]\n")],
        );
        let mut world = Self {
            dir,
            workspace: Workspace::default(),
        };
        world.discover();
        world
    }

    pub fn discover(&mut self) {
        let repos = Repos::discover(
            &[self.dir.path().to_owned()],
            &self.workspace.settings.projects,
        );
        self.workspace.images = images::collect(&repos);
        self.workspace.set_repos(repos);
    }

    /// Puts the checkouts of the platform where no one would look for them.
    pub fn move_platform(&mut self) -> PathBuf {
        let away = self.dir.path().join("mine/checkouts");
        fs::create_dir_all(away.parent().expect("a folder")).expect("a folder to write to");
        fs::rename(self.dir.path().join("platform"), &away).expect("a folder to move");
        self.path("mine/checkouts")
    }

    pub fn settings(&mut self, settings: &str) {
        let root = serde_json::to_string(&self.path("")).expect("a path");
        let settings = settings.replace("ROOT", root.trim_matches('"'));
        self.workspace.settings = serde_json::from_str::<Settings>(&settings).expect("settings");
        self.discover();
    }

    pub fn path(&self, path: &str) -> PathBuf {
        let root = dunce::canonicalize(self.dir.path()).expect("the folder");
        path.split('/')
            .filter(|part| !part.is_empty())
            .fold(root, |folder, part| folder.join(part))
    }

    /// Opens `text` as the file at `path`. A `|` in it is taken out and gives the place.
    pub fn open(&mut self, path: &str, text: &str) -> (View, usize) {
        let at = text.find('|').unwrap_or(0);
        let path = self.path(path);
        self.workspace
            .files
            .open(path.clone(), text.replacen('|', "", 1));
        let view = self.workspace.view(&path).expect("a pipeline file");
        (view, at)
    }

    pub fn suggestions(&mut self, path: &str, text: &str) -> Vec<Item> {
        let (view, at) = self.open(path, text);
        complete(&mut self.workspace, &view, at)
    }

    pub fn labels(&mut self, path: &str, text: &str) -> Vec<String> {
        let items = self.suggestions(path, text).into_iter();
        items.map(|item| item.label).collect()
    }

    /// The text after choosing the suggestion called `label`.
    pub fn choose(&mut self, path: &str, text: &str, label: &str) -> String {
        let items = self.suggestions(path, text);
        let item = items.iter().find(|item| item.label == label);
        let item = item.unwrap_or_else(|| panic!("no {label} in {items:#?}"));
        let text = text.replacen('|', "", 1);
        format!(
            "{}{}{}",
            &text[..item.start],
            item.insert,
            &text[item.end..]
        )
    }

    pub fn hover(&mut self, path: &str, text: &str) -> Option<String> {
        let (view, at) = self.open(path, text);
        look::hover(&mut self.workspace, &view, at).map(|(text, _)| text)
    }

    /// The places something is defined at: the file, and the line there.
    pub fn definitions(&mut self, path: &str, text: &str) -> Vec<String> {
        let (view, at) = self.open(path, text);
        let places = look::definition(&mut self.workspace, &view, at);
        places.into_iter().map(|span| self.line(span)).collect()
    }

    pub fn line(&self, span: Span) -> String {
        let source: &Arc<Source> = self.workspace.files.get(span.file);
        source
            .line(source.position(span.start).line)
            .trim()
            .to_owned()
    }

    /// The findings as `code: what they are attached to`.
    pub fn findings(&mut self, path: &str, text: &str) -> Vec<String> {
        let (view, _) = self.open(path, text);
        let findings = check::check(&mut self.workspace, &view);
        let source = &view.source;
        findings
            .iter()
            .map(|finding| format!("{}: {}", finding.code, source.slice(finding.span)))
            .collect()
    }
}
