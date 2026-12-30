//! `pyproject.toml` as it reads, for the ways such a file is written.
#![allow(
    clippy::unwrap_used,
    reason = "a failed setup step should fail the test"
)]

mod common;

use codevello_repo::{private_rules, pyproject, Index, Look};
use common::{repo, write};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

/// A project for uv, with all that such a file usually holds.
const SERVICE: &str = r#"[project]
name = "storefront"
version = "2.4.0"
description = "Takes orders and hands them to the warehouse."
requires-python = ">=3.11,<3.14"
license = "MIT"
authors = [{ name = "Shop Team", email = "shop@example.com" }]
dependencies = [
    "fastapi>=0.110",
    "httpx[http2]~=0.27.0",
    "acme-sdk==1.2.0",
    "pywin32>=306 ; sys_platform == 'win32'",
    "rich",
    "tools @ git+https://deploy:s3cr3t-value@git.example.com/platform/tools.git@v1.4.0",
]

[project.optional-dependencies]
postgres = ["psycopg[binary]>=3.1"]

[project.scripts]
storefront = "storefront.cli:main"

[project.entry-points."storefront.plugins"]
csv = "storefront.export:Csv"

[dependency-groups]
dev = ["pytest>=8", "ruff==0.6.9", { include-group = "docs" }]
docs = ["mkdocs>=1.6"]

[build-system]
requires = ["hatchling>=1.25"]
build-backend = "hatchling.build"

[tool.uv]
default-groups = ["dev"]

[[tool.uv.index]]
name = "internal"
url = "https://reader:glpat-0123456789abcdefghij@packages.example.com/api/v4/projects/7/packages/pypi/simple"
publish-url = "https://packages.example.com/api/v4/projects/7/packages/pypi"
explicit = true

[tool.uv.sources]
acme-sdk = { index = "internal" }
shared = { path = "../shared", editable = true }

[tool.ruff]
line-length = 100
target-version = "py311"

[tool.ruff.lint]
select = ["F", "E", "I"]
ignore = ["E501"]

[tool.pytest.ini_options]
testpaths = ["tests"]
addopts = "-ra --strict-markers"

[tool.mypy]
strict = true
python_version = "3.11"

[tool.acme-deploy]
region = "eu"
password = "hunter2-hunter2"

[custom]
note = "ours"
"#;

const PIPELINE: &str = r"stages: [check, build, release]

default:
  image: python:3.12

install:
  stage: check
  script:
    - uv sync --frozen --group dev --extra postgres

test:
  stage: check
  script:
    - uv run pytest --cov
    - uv run ruff check .

types:
  stage: check
  script: [make types]

package:
  stage: build
  script: [uv build]

release:
  stage: release
  script: [uv publish --index internal]
  rules:
    - if: $CI_COMMIT_TAG
";

struct World {
    dir: TempDir,
    index: Index,
}

impl World {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let world = Self {
            dir,
            index: Index::default(),
        };
        fs::create_dir_all(world.work()).unwrap();
        let sdk = "[project]\nname = \"acme-sdk\"\n[build-system]\nrequires = []\n";
        let publish = "publish:\n  script: [uv publish]\n  rules:\n    - if: $CI_COMMIT_TAG\n";
        repo(
            &world.work(),
            "sdk/python-sdk",
            &[("pyproject.toml", sdk), (".gitlab-ci.yml", publish)],
            &["v1.2.0", "v1.3.0"],
        );
        repo(
            &world.work(),
            "platform/tools",
            &[("README.md", "Tools.\n")],
            &["v1.0.0", "v1.5.0"],
        );
        world
    }

    fn work(&self) -> PathBuf {
        dunce::canonicalize(self.dir.path()).unwrap().join("work")
    }

    fn project(&self, files: &[(&str, &str)]) -> PathBuf {
        repo(&self.work(), "shop/storefront", files, &[])
    }

    /// The answer for `text` as the file `inside` the project.
    fn read(&self, folder: &Path, inside: &str, text: &str) -> Value {
        let look = Look {
            cwd: folder.to_owned(),
            folders: Vec::new(),
        };
        let config = self.work().join("no-rules");
        let snapshot = self.index.look(&look, &private_rules(&config));
        json!(pyproject(
            &self.index,
            &snapshot,
            &folder.join(inside),
            text
        ))
    }
}

/// The answer for a file that stands alone in a repository.
fn alone(text: &str) -> Value {
    let world = World::new();
    let folder = world.project(&[("pyproject.toml", text)]);
    world.read(&folder, "pyproject.toml", text)
}

fn named<'a>(list: &'a Value, name: &str) -> &'a Value {
    let list = list.as_array().unwrap();
    let found = list.iter().find(|one| one["name"] == name);
    found.unwrap_or_else(|| panic!("no `{name}` in {list:#?}"))
}

fn line_of(text: &str, part: &str) -> usize {
    let at = text
        .find(part)
        .unwrap_or_else(|| panic!("no `{part}` in the text"));
    text[..at].matches('\n').count() + 1
}

#[test]
fn a_project_is_told_most_important_first() {
    let answer = alone(SERVICE);
    assert_eq!(answer["broken"], Value::Null);
    let about = &answer["about"];
    assert_eq!(about["name"]["text"], "storefront");
    assert_eq!(about["version"]["text"], "2.4.0");
    assert_eq!(about["version"]["line"], 3);
    assert_eq!(about["python"]["says"], "Python 3.11 or newer, below 3.14");
    assert_eq!(about["python"]["line"], 5);
    let more: Vec<_> = about["more"].as_array().unwrap().iter().collect();
    assert_eq!(more[0]["text"], "Licence");
    assert_eq!(more[0]["says"], "MIT");
    assert_eq!(more[1]["says"], "Shop Team");
    assert_eq!(answer["writtenFor"], json!(["PEP 621", "uv"]));
}

#[test]
fn every_dependency_says_what_its_version_means() {
    let answer = alone(SERVICE);
    let groups = answer["groups"].as_array().unwrap();
    let kinds: Vec<_> = groups
        .iter()
        .map(|group| {
            (
                group["kind"].as_str().unwrap(),
                group["name"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        kinds,
        [
            ("main", ""),
            ("optional", "postgres"),
            ("group", "dev"),
            ("group", "docs")
        ]
    );
    let main = &groups[0]["items"];
    let fastapi = named(main, "fastapi");
    assert_eq!(
        (&fastapi["held"], &fastapi["means"], &fastapi["written"]),
        (&json!("open"), &json!("0.110 or newer"), &json!(">=0.110"))
    );
    assert_eq!(fastapi["line"], line_of(SERVICE, "\"fastapi"));
    let httpx = named(main, "httpx");
    assert_eq!(httpx["extras"], json!(["http2"]));
    assert_eq!(httpx["held"], "bounded");
    assert_eq!(httpx["means"], "0.27.0 or newer, below 0.28");
    assert_eq!(named(main, "rich")["held"], "any");
    assert_eq!(named(main, "pywin32")["only"], "only on Windows");
    let tools = named(main, "tools");
    assert_eq!(tools["held"], "fixed");
    assert_eq!(tools["from"], "Git");
    assert_eq!(tools["means"], "`v1.4.0` of git.example.com/platform/tools");
    // What uv is told about a package counts for it wherever it is named.
    assert_eq!(named(main, "acme-sdk")["from"], "internal");
    assert_eq!(groups[1]["how"], "uv sync --extra postgres");
    assert_eq!(groups[2]["how"], "uv sync --group dev");
    assert_eq!(groups[2]["includes"], json!(["docs"]));
    assert_eq!(groups[2]["origin"], "dependency-groups.dev");
    assert_eq!(named(&groups[2]["items"], "ruff")["held"], "fixed");
}

#[test]
fn what_signs_in_is_never_part_of_an_answer() {
    let answer = alone(SERVICE);
    let text = answer.to_string();
    for secret in [
        "s3cr3t-value",
        "glpat-0123456789abcdefghij",
        "hunter2-hunter2",
        "reader:",
    ] {
        assert!(!text.contains(secret), "{secret} is told: {text}");
    }
    let internal = named(&answer["sources"], "internal");
    assert_eq!(internal["kind"], "index");
    assert_eq!(internal["hidden"], true);
    assert_eq!(
        internal["address"],
        "https://packages.example.com/api/v4/projects/7/packages/pypi/simple"
    );
    assert_eq!(internal["says"], "Only for the packages that name it.");
    assert_eq!(internal["packages"], json!(["acme-sdk"]));
    let sources = answer["sources"].as_array().unwrap();
    let kinds: Vec<_> = sources
        .iter()
        .map(|one| one["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["index", "publish", "git", "folder"]);
    assert_eq!(sources[1]["packages"], json!([]));
    // A dependency that names a repository is a source too, without what signs in there.
    assert_eq!(sources[2]["name"], "tools");
    assert_eq!(sources[2]["hidden"], true);
    assert_eq!(
        sources[2]["address"],
        "git+https://git.example.com/platform/tools.git@v1.4.0"
    );
    assert_eq!(sources[3]["name"], "shared");
    assert_eq!(
        sources[3]["says"],
        "The folder `../shared`, and what changes there counts at once."
    );
    // A setting whose name says it is a secret is told to be there, and no more.
    let deploy = answer["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["key"] == "acme-deploy")
        .unwrap();
    let password = named(&deploy["settings"], "password");
    assert_ne!(password["value"], "");
    assert_eq!(password["line"], line_of(SERVICE, "password ="));
}

#[test]
fn tools_are_a_sentence_and_nothing_is_swallowed() {
    let answer = alone(SERVICE);
    let tools = answer["tools"].as_array().unwrap();
    let keys: Vec<_> = tools
        .iter()
        .map(|tool| tool["key"].as_str().unwrap())
        .collect();
    assert_eq!(keys, ["uv", "ruff", "pytest", "mypy", "acme-deploy"]);
    let ruff = &tools[1];
    assert_eq!(ruff["name"], "Ruff");
    assert_eq!(ruff["known"], true);
    let says = ruff["says"].as_str().unwrap();
    assert!(says.contains("100"), "{says}");
    assert!(says.contains("Python 3.11"), "{says}");
    assert_eq!(ruff["untold"], 0, "{ruff:#}");
    assert_eq!(ruff["line"], line_of(SERVICE, "[tool.ruff]"));
    // A list is shown in the order it is written in.
    let select = named(&ruff["settings"], "lint.select");
    assert_eq!(select["value"], "F, E, I");
    let length = named(&ruff["settings"], "line-length");
    assert_eq!(length["value"], "100");
    assert_eq!(length["line"], line_of(SERVICE, "line-length"));
    let mypy = tools[3]["says"].as_str().unwrap();
    assert!(mypy.to_lowercase().contains("strict"), "{mypy}");
    // A tool nobody knows is listed with what it sets, and no sentence is made up for it.
    let unknown = &tools[4];
    assert_eq!(unknown["known"], false);
    assert_eq!(unknown["says"], "");
    assert_eq!(unknown["count"], 2);
    assert_eq!(unknown["untold"], 2);
    assert_eq!(named(&unknown["settings"], "region")["value"], "eu");
    let rest = answer["rest"].as_array().unwrap();
    assert_eq!(rest.len(), 1, "{rest:#?}");
    assert_eq!(rest[0]["name"], "custom");
    assert_eq!(rest[0]["line"], line_of(SERVICE, "[custom]"));
    let build = &answer["build"];
    assert_eq!(build["backend"], "hatchling.build");
    assert_eq!(build["says"], "Hatchling builds the package.");
    assert_eq!(build["requires"][0]["name"], "hatchling");
    let commands = answer["commands"].as_array().unwrap();
    assert_eq!(commands[0]["kind"], "script");
    assert_eq!(commands[0]["says"], "Calls `main` in `storefront.cli`.");
    assert_eq!(commands[0]["how"], "uv run storefront");
    assert_eq!(commands[1]["kind"], "plugin");
    assert_eq!(commands[1]["says"], "Offered to `storefront.plugins`.");
}

#[test]
fn findings_stand_at_the_dependency_they_are_about() {
    let world = World::new();
    let folder = world.project(&[("pyproject.toml", SERVICE)]);
    let answer = world.read(&folder, "pyproject.toml", SERVICE);
    let main = &answer["groups"][0]["items"];
    let sdk = named(main, "acme-sdk");
    assert_eq!(sdk["state"], "outdated");
    assert_eq!(sdk["newest"], "1.3.0");
    assert!(sdk["use"]
        .as_str()
        .unwrap()
        .starts_with("package|pyproject.toml|acme-sdk|"));
    // A tag that the repository on this machine does not have.
    let tools = named(main, "tools");
    assert_eq!(tools["state"], "missing");
    assert_eq!(tools["newest"], "v1.5.0");
    // No registry is asked, so a package from elsewhere has no finding.
    assert_eq!(named(main, "fastapi")["state"], Value::Null);
    // The text need not be saved: the finding follows what is typed, and a change is only
    // offered for an entry the file on disk has too.
    let typed = SERVICE.replace("acme-sdk==1.2.0", "acme-sdk==1.3.0");
    let answer = world.read(&folder, "pyproject.toml", &typed);
    let sdk = named(&answer["groups"][0]["items"], "acme-sdk");
    assert_eq!(sdk["state"], "current");
    assert_eq!(sdk["use"], Value::Null);
}

#[test]
fn the_pipeline_says_what_it_uses_and_marks_a_guess() {
    let world = World::new();
    let files = [("pyproject.toml", SERVICE), (".gitlab-ci.yml", PIPELINE)];
    let folder = world.project(&files);
    let answer = world.read(&folder, "pyproject.toml", SERVICE);
    let pipeline = &answer["pipeline"];
    assert_eq!(pipeline["incomplete"], false);
    let uses = pipeline["uses"].as_array().unwrap();
    let told: Vec<_> = uses
        .iter()
        .map(|one| {
            let job = one["job"].as_str().unwrap();
            (
                job,
                one["does"].as_str().unwrap(),
                one["certainty"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        told,
        [
            ("install", "install", "read"),
            ("test", "test", "read"),
            ("test", "lint", "read"),
            ("types", "types", "guessed"),
            ("package", "build", "read"),
            ("release", "publish", "read"),
        ]
    );
    let install = &uses[0];
    assert_eq!(
        install["says"],
        "installs the dependencies, with the group `dev`, with the optional part `postgres`, as the lock file has them"
    );
    assert_eq!(
        install["runs"],
        "uv sync --frozen --group dev --extra postgres"
    );
    assert_eq!(
        install["about"],
        json!([{ "kind": "group", "name": "dev" }, { "kind": "extra", "name": "postgres" }])
    );
    assert_eq!(install["place"]["line"], line_of(PIPELINE, "install:"));
    // Only the name says what `types` is for: a guess, with no line to show for it.
    assert_eq!(uses[3]["runs"], Value::Null);
    assert_eq!(
        uses[3]["about"],
        json!([{ "kind": "tool", "name": "mypy" }])
    );
    // Without a pipeline there is nothing to say about one.
    assert_eq!(alone(SERVICE)["pipeline"], Value::Null);
}

#[test]
fn a_file_in_a_folder_counts_where_a_job_works_there() {
    let world = World::new();
    let pipeline =
        "api:\n  script:\n    - cd services/api\n    - uv sync\nother:\n  script: [uv sync]\n";
    let files = [
        ("services/api/pyproject.toml", SERVICE),
        (".gitlab-ci.yml", pipeline),
    ];
    let folder = world.project(&files);
    let answer = world.read(&folder, "services/api/pyproject.toml", SERVICE);
    let uses = answer["pipeline"]["uses"].as_array().unwrap();
    assert_eq!(
        (&uses[0]["job"], &uses[0]["certainty"]),
        (&json!("api"), &json!("read"))
    );
    assert_eq!(
        (&uses[1]["job"], &uses[1]["certainty"]),
        (&json!("other"), &json!("guessed"))
    );
}

#[test]
fn poetry_has_words_of_its_own() {
    let text = r#"[tool.poetry]
name = "ledger"
version = "0.9.1"
description = "Keeps the books."

[tool.poetry.dependencies]
python = "^3.11"
requests = "^2.31"
pendulum = { version = "~3.0", optional = true }
sdk = { git = "https://git.example.com/sdk/python-sdk.git", branch = "main" }
numpy = [{ version = "^1.26", python = "<3.13" }, { version = "^2.1", python = ">=3.13" }]

[tool.poetry.group.dev.dependencies]
pytest = "*"

[tool.poetry.extras]
dates = ["pendulum"]

[tool.poetry.scripts]
ledger = "ledger.cli:main"

[[tool.poetry.source]]
name = "internal"
url = "https://packages.example.com/simple"
priority = "supplemental"

[build-system]
requires = ["poetry-core>=1.9"]
build-backend = "poetry.core.masonry.api"
"#;
    let answer = alone(text);
    assert_eq!(answer["about"]["name"]["text"], "ledger");
    assert_eq!(
        answer["about"]["python"]["says"],
        "Python 3.11 or newer, below 4"
    );
    assert_eq!(answer["writtenFor"], json!(["Poetry"]));
    let groups = answer["groups"].as_array().unwrap();
    let main = &groups[0]["items"];
    // The Python is told with the project, not as a dependency.
    assert_eq!(main.as_array().unwrap().len(), 4);
    let requests = named(main, "requests");
    assert_eq!(requests["means"], "2.31 or newer, below 3");
    assert_eq!(requests["held"], "bounded");
    assert_eq!(requests["line"], 8);
    let pendulum = named(main, "pendulum");
    assert_eq!(pendulum["means"], "3.0 or newer, below 3.1");
    assert_eq!(pendulum["only"], "only with an optional part that names it");
    let sdk = named(main, "sdk");
    assert_eq!(sdk["held"], "open");
    assert_eq!(
        sdk["means"],
        "the branch `main` of git.example.com/sdk/python-sdk: every commit there"
    );
    assert_eq!(named(main, "numpy")["held"], "unknown");
    assert_eq!(groups[1]["kind"], "optional");
    assert_eq!(groups[1]["how"], "poetry install --extras dates");
    assert_eq!(groups[2]["kind"], "group");
    assert_eq!(groups[2]["how"], "poetry install --with dev");
    assert_eq!(named(&groups[2]["items"], "pytest")["held"], "any");
    let sources = answer["sources"].as_array().unwrap();
    assert_eq!(sources[0]["says"], "Asked for what the others do not have.");
    assert_eq!(sources[1]["kind"], "git");
    assert_eq!(answer["commands"][0]["how"], "poetry run ledger");
    assert_eq!(answer["build"]["says"], "Poetry builds the package.");
    // Poetry is told in its parts, so its table is no tool with loose settings besides.
    let poetry = &answer["tools"][0];
    assert_eq!(poetry["key"], "poetry");
    assert_eq!(poetry["known"], true);
}

#[test]
fn hatch_and_pdm_are_read_too() {
    let hatch = r#"[project]
name = "gauge"
dynamic = ["version"]

[tool.hatch.version]
path = "src/gauge/__about__.py"

[tool.hatch.envs.default]
dependencies = ["pytest", "coverage[toml]>=7"]

[tool.hatch.envs.default.scripts]
test = "pytest {args:tests}"

[tool.hatch.envs.docs]
dependencies = ["mkdocs"]
scripts = { build = "mkdocs build" }
"#;
    let answer = alone(hatch);
    let version = &answer["about"]["version"];
    assert_eq!(version["text"], "set when it is built");
    assert_eq!(
        version["says"],
        "Hatch reads it from `src/gauge/__about__.py`."
    );
    assert_eq!(version["line"], 3);
    let groups = answer["groups"].as_array().unwrap();
    assert_eq!(groups[0]["kind"], "environment");
    assert_eq!(groups[0]["how"], "hatch shell default");
    assert_eq!(groups[1]["name"], "docs");
    let commands = answer["commands"].as_array().unwrap();
    assert_eq!(commands[0]["how"], "hatch run test");
    assert_eq!(commands[0]["runs"], "pytest {args:tests}");
    assert_eq!(commands[1]["how"], "hatch run docs:build");
    assert_eq!(answer["rest"], json!([]));

    let pdm = r#"[project]
name = "relay"
version = "1.0.0"
dependencies = ["click>=8"]

[tool.pdm.dev-dependencies]
test = ["pytest>=8"]

[tool.pdm.scripts]
_.env_file = ".env"
serve = "uvicorn relay.app:app"
check = { composite = ["ruff check", "pytest"], help = "All checks." }

[[tool.pdm.source]]
name = "pypi"
url = "https://mirror.example.com/simple"
"#;
    let answer = alone(pdm);
    assert_eq!(answer["writtenFor"], json!(["PEP 621", "PDM"]));
    let groups = answer["groups"].as_array().unwrap();
    assert_eq!(groups[1]["origin"], "tool.pdm.dev-dependencies.test");
    assert_eq!(groups[1]["how"], "pdm install -G test");
    let commands = answer["commands"].as_array().unwrap();
    assert_eq!(commands.len(), 2, "{commands:#?}");
    assert_eq!(commands[0]["how"], "pdm run serve");
    assert_eq!(commands[1]["runs"], "ruff check && pytest");
    assert_eq!(commands[1]["says"], "All checks.");
    assert_eq!(answer["sources"][0]["says"], "Takes the place of PyPI.");
}

#[test]
fn a_broken_file_says_where() {
    let text = "[project]\nname = \"storefront\"\nversion = \n";
    let answer = alone(text);
    let broken = &answer["broken"];
    assert_eq!(broken["line"], 3);
    assert_eq!(broken["column"], 11);
    assert_ne!(broken["text"].as_str().unwrap(), "");
    assert_eq!(answer["groups"], json!([]));
    assert_eq!(answer["about"]["name"], Value::Null);
}

#[test]
fn the_lock_file_says_what_is_installed() {
    let world = World::new();
    let lock = "version = 1\n\n[[package]]\nname = \"FastAPI\"\nversion = \"0.115.2\"\n\n[[package]]\nname = \"rich\"\nversion = \"13.9.1\"\n";
    let files = [("pyproject.toml", SERVICE), ("uv.lock", lock)];
    let folder = world.project(&files);
    let answer = world.read(&folder, "pyproject.toml", SERVICE);
    assert_eq!(answer["lock"]["name"], "uv.lock");
    let main = &answer["groups"][0]["items"];
    assert_eq!(named(main, "fastapi")["locked"], "0.115.2");
    assert_eq!(named(main, "rich")["locked"], "13.9.1");
    assert_eq!(named(main, "httpx")["locked"], Value::Null);
    write(&folder, "uv.lock", &lock.replace("13.9.1", "14.0.0-longer"));
    let answer = world.read(&folder, "pyproject.toml", SERVICE);
    let main = &answer["groups"][0]["items"];
    assert_eq!(named(main, "rich")["locked"], "14.0.0-longer");
}

#[test]
fn an_empty_file_has_an_answer_too() {
    let answer = alone("");
    assert_eq!(answer["broken"], Value::Null);
    assert_eq!(answer["groups"], json!([]));
    assert_eq!(answer["tools"], json!([]));
    assert_eq!(answer["build"], Value::Null);
}
