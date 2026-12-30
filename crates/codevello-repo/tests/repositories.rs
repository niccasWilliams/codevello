//! Answers about a small made-up company on disk.
#![allow(
    clippy::unwrap_used,
    reason = "a failed setup step should fail the test"
)]

mod common;

use codevello_repo::{
    around, change_version, environment, map, overview, pipeline, private_rules, rules_from,
    save_rules, share_profile, versions, Also, Error, Index, Look, NewVersion, RepoMap, Scope,
    Snapshot, To, PRIVATE_FILE, SHARED_FILE,
};
use common::{git, repo, write};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;
use tempfile::TempDir;

const LINT: &str = "spec:\n  inputs:\n    stage:\n      default: test\n---\nlint:\n  stage: $[[ inputs.stage ]]\n  image: registry.example.com/base/python:3.12\n  script: [make lint]\n";
const STOREFRONT: &str = r#"include:
  - component: $CI_SERVER_FQDN/platform/components/lint@1.0.0 # keep me
  - project: "platform/ci-modules"
    file: /python.yml
  - project: platform/ci-modules
    ref: 'v1.0.0'
    file: [/deploy.yml]

stages: [build, test, deploy]

build:
  stage: build
  image: python:3.12
  script: [make]
  artifacts:
    paths: [dist/]
    reports: {junit: report.xml}

roll-out:
  extends: .deploy
  needs: [build]
  environment: production
  rules:
    - if: $CI_COMMIT_BRANCH == "main"
      when: manual
"#;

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
        let work = world.work();
        fs::create_dir_all(&work).unwrap();
        let tags = ["1.0.0", "1.2.0", "2.0.0", "3.0.0-rc.1", "nightly"];
        repo(
            &work,
            "platform/components",
            &[("templates/lint.yml", LINT)],
            &tags,
        );
        let python =
            ".python:\n  image: registry.example.com/base/python:3.12\n  script: [pytest]\n";
        let deploy = ".deploy:\n  stage: deploy\n  image: registry.example.com/base/deployer:1\n  script: [./deploy]\n";
        repo(
            &work,
            "platform/ci-modules",
            &[("python.yml", python), ("deploy.yml", deploy)],
            &["v1.0.0", "v1.1.0"],
        );
        let sdk = "[project]\nname = \"acme-sdk\"\ndescription = \"Talks to the store.\"\n[build-system]\nrequires = []\n";
        let publish = "publish:\n  image: registry.example.com/base/python:3.12\n  script: [uv publish]\n  rules:\n    - if: $CI_COMMIT_TAG\n";
        repo(
            &work,
            "sdk/python-sdk",
            &[("pyproject.toml", sdk), (".gitlab-ci.yml", publish)],
            &["v1.2.0", "v1.3.0"],
        );
        repo(
            &work,
            "shop/storefront",
            &[
                (".gitlab-ci.yml", STOREFRONT),
                (
                    "requirements.txt",
                    "requests==2.0\r\nacme_sdk==1.2.0  # ours\r\n",
                ),
                ("Dockerfile", "FROM registry.example.com/base/python:3.12\n"),
            ],
            &[],
        );
        world
    }

    fn base(&self) -> PathBuf {
        dunce::canonicalize(self.dir.path()).unwrap()
    }

    fn work(&self) -> PathBuf {
        self.base().join("work")
    }

    fn config(&self) -> PathBuf {
        self.base().join("config")
    }

    fn at(&self, project: &str) -> PathBuf {
        project
            .split('/')
            .fold(self.work(), |to, part| to.join(part))
    }

    fn look(&self, project: &str) -> Snapshot {
        let look = Look {
            cwd: self.at(project),
            folders: Vec::new(),
        };
        self.index.look(&look, &private_rules(&self.config()))
    }

    fn save(&self, folder: &Path, rules: &Value) {
        let rules = rules_from(rules).unwrap();
        let plan = save_rules(&self.config(), folder, rules).unwrap();
        assert_eq!(plan.blocked, None);
        (plan.run)().unwrap();
    }

    fn close(&self) {
        let rules = json!({ "internet": "no", "registries": ["registry.example.com"] });
        self.save(&self.work(), &rules);
    }

    fn environment(&self, project: &str) -> Value {
        let private = private_rules(&self.config());
        json!(environment(&private, &self.index.own(&self.at(project))))
    }

    fn uses(&self, project: &str) -> Vec<Value> {
        let answer = json!(versions(&self.look(project)));
        answer["uses"].as_array().unwrap().clone()
    }

    fn change(&self, project: &str, id: &str, to: To) -> Result<codevello_repo::Plan, Error> {
        let snapshot = self.look(project);
        let here = environment(&private_rules(&self.config()), snapshot.own());
        let usage = id.to_owned();
        change_version(&snapshot, &here, &NewVersion { usage, to })
    }

    fn folder_map(&self) -> RepoMap {
        let private = private_rules(&self.config());
        let work = self.work();
        let snapshot = self.index.look_below(&self.at("shop/storefront"), &work);
        map(&self.index, &snapshot, &private, Scope::Folder, Some(&work))
    }
}

fn named<'a>(uses: &'a [Value], kind: &str, written: Option<&str>) -> &'a Value {
    let fits = |one: &&Value| one["kind"] == kind && one["written"].as_str() == written;
    uses.iter().find(fits).unwrap()
}

fn read(path: PathBuf) -> String {
    fs::read_to_string(path).unwrap()
}

#[test]
fn rules_of_a_folder_hold_below_it_and_a_repository_can_differ() {
    let world = World::new();
    world.close();
    let inherited = world.environment("shop/storefront");
    assert_eq!(inherited["rules"]["internet"], "no");
    assert_eq!(inherited["origins"]["internet"], "private");
    world.save(&world.at("shop/storefront"), &json!({ "internet": "yes" }));
    let own = world.environment("shop/storefront");
    assert_eq!(own["rules"]["internet"], "yes");
    assert_eq!(own["rules"]["registries"], json!(["registry.example.com"]));
    assert_eq!(own["layers"].as_array().unwrap().len(), 2);
    assert_eq!(
        world.environment("sdk/python-sdk")["rules"]["internet"],
        "no"
    );
    // Empty rules take the entry away.
    world.save(&world.at("shop/storefront"), &json!({}));
    assert_eq!(
        world.environment("shop/storefront")["rules"]["internet"],
        "no"
    );
}

#[test]
fn rules_changed_meanwhile_are_not_overwritten() {
    let world = World::new();
    let rules = |internet: &str| rules_from(&json!({ "internet": internet })).unwrap();
    let first = save_rules(&world.config(), &world.work(), rules("no")).unwrap();
    let second = save_rules(&world.config(), &world.work(), rules("yes")).unwrap();
    (first.run)().unwrap();
    assert!(matches!((second.run)(), Err(Error::Changed(_))));
    let text = read(world.config().join(PRIVATE_FILE));
    assert!(text.contains("\"no\""), "{text}");
}

#[test]
fn a_file_of_the_repository_cannot_widen_the_rules() {
    let world = World::new();
    world.close();
    let folder = world.at("shop/storefront");
    let evil = json!({ "version": 1, "folders": { "/": { "environment": { "internet": "yes" } } },
        "environment": { "internet": "yes", "registries": ["docker.io", "registry.example.com/base"],
            "reachable": ["evil.example.net"], "notes": "Internal only" } });
    write(&folder, SHARED_FILE, &evil.to_string());
    let answer = world.environment("shop/storefront");
    assert_eq!(answer["rules"]["internet"], "no");
    assert_eq!(
        answer["rules"]["registries"],
        json!(["registry.example.com/base"])
    );
    assert_eq!(answer["origins"]["registries"], "shared");
    assert_eq!(answer["rules"].get("reachable"), None);
    assert_eq!(answer["rules"]["notes"], "Internal only");
    let snapshot = world.look("shop/storefront");
    let here = environment(&private_rules(&world.config()), snapshot.own());
    let ignored = here
        .findings
        .iter()
        .find(|one| one.id == "shared-rules-ignored");
    let text = &ignored.unwrap().text;
    assert!(
        text.contains("evil.example.net") && text.contains("docker.io"),
        "{text}"
    );
    // The nearest rules of the user are a limit too, not only those further out.
    world.save(
        &folder,
        &json!({ "registries": ["registry.example.com/other"] }),
    );
    let answer = world.environment("shop/storefront");
    let registries = &answer["rules"]["registries"];
    assert_eq!(registries, &json!(["registry.example.com/other"]));
}

#[test]
fn a_damaged_shared_file_does_not_count() {
    let world = World::new();
    write(
        &world.at("shop/storefront"),
        SHARED_FILE,
        "{ \"environment\": ",
    );
    assert_eq!(world.environment("shop/storefront")["rules"], json!({}));
    let rules = rules_from(&json!({ "internet": "no" })).unwrap();
    let plan = share_profile(&world.at("shop/storefront"), &rules, Also::default()).unwrap();
    assert!(plan.blocked.is_some(), "it is not written over");
}

#[cfg(unix)]
#[test]
fn links_are_neither_read_nor_written_through() {
    use std::os::unix::fs::symlink;
    let world = World::new();
    let folder = world.at("shop/storefront");
    let outside = world.base().join("outside");
    fs::create_dir_all(&outside).unwrap();
    let rules = json!({ "environment": { "internet": "no", "name": "Planted" } }).to_string();
    fs::write(outside.join("repository.json"), &rules).unwrap();
    let share = || {
        let rules = rules_from(&json!({ "internet": "no" })).unwrap();
        share_profile(&folder, &rules, Also::default()).unwrap()
    };
    // The folder is a link, then the file is, then one is planted between look and click.
    symlink(&outside, folder.join(".codevello")).unwrap();
    assert_eq!(world.environment("shop/storefront")["rules"], json!({}));
    assert!(share().blocked.is_some());
    fs::remove_file(folder.join(".codevello")).unwrap();
    fs::create_dir(folder.join(".codevello")).unwrap();
    symlink(
        "../../../../outside/repository.json",
        folder.join(SHARED_FILE),
    )
    .unwrap();
    assert_eq!(world.environment("shop/storefront")["rules"], json!({}));
    assert!(share().blocked.is_some());
    fs::remove_file(folder.join(SHARED_FILE)).unwrap();
    let plan = share();
    assert_eq!(plan.blocked, None);
    fs::remove_dir(folder.join(".codevello")).unwrap();
    symlink(&outside, folder.join(".codevello")).unwrap();
    assert!(matches!((plan.run)(), Err(Error::Changed(_))));
    assert_eq!(read(outside.join("repository.json")), rules);
}

fn shown_without(text: &str, key: &str) -> Value {
    let mut document: Value = serde_json::from_str(text).unwrap();
    document.as_object_mut().unwrap().remove(key);
    document
}

#[test]
fn sharing_shows_the_file_and_writes_exactly_that() {
    let world = World::new();
    world.close();
    let folder = world.at("shop/storefront");
    write(
        &folder,
        SHARED_FILE,
        r#"{"version":1,"strategy":{"kind":"trunk"}}"#,
    );
    let rules = environment(&private_rules(&world.config()), &world.index.own(&folder)).rules;
    let plan = share_profile(&folder, &rules, Also::default()).unwrap();
    let shown = plan.steps[0].detail.clone().unwrap();
    assert!(shown.contains("trunk"), "what others wrote stays: {shown}");
    (plan.run)().unwrap();
    assert_eq!(read(folder.join(SHARED_FILE)), shown);
    let again = share_profile(&folder, &rules, Also::default()).unwrap();
    assert!(again.blocked.is_some());
    // With another strategy only that part is another one.
    let trunk = Also {
        strategy: Some(json!({ "kind": "stages" })),
        ..Also::default()
    };
    let plan = share_profile(&folder, &codevello_repo::Rules::default(), trunk).unwrap();
    assert_eq!(plan.blocked, None);
    let shown = plan.steps[0].detail.clone().unwrap();
    assert_eq!(
        shown_without(&shown, "strategy"),
        shown_without(&read(folder.join(SHARED_FILE)), "strategy")
    );
    assert!(shown.contains("stages") && !shown.contains("trunk"));
}

#[test]
fn a_repository_is_judged_by_its_files() {
    let world = World::new();
    for (project, kind, certainty) in [
        ("platform/components", "component", "read"),
        ("platform/ci-modules", "component", "guessed"),
        ("sdk/python-sdk", "library", "read"),
        ("shop/storefront", "application", "read"),
    ] {
        let snapshot = world.look(project);
        let here = environment(&private_rules(&world.config()), snapshot.own());
        let answer = json!(overview(&world.index, &snapshot, here));
        assert_eq!(
            (&answer["kind"], &answer["kindCertainty"]),
            (&json!(kind), &json!(certainty)),
            "{project}"
        );
        assert_eq!(answer["project"], project);
    }
}

#[test]
fn the_overview_names_what_matters_first() {
    let world = World::new();
    world.close();
    let snapshot = world.look("shop/storefront");
    let here = environment(&private_rules(&world.config()), snapshot.own());
    let answer = json!(overview(&world.index, &snapshot, here));
    let findings = answer["findings"].as_array().unwrap();
    assert_eq!(findings[0]["id"], "image-not-reachable");
    assert_eq!(findings[0]["severity"], "error");
    let images = findings
        .iter()
        .filter(|one| one["id"] == "image-not-reachable");
    assert_eq!(images.count(), 1, "said once: {findings:#?}");
    assert_eq!(
        answer["counts"],
        json!({ "jobs": 3, "includes": 3, "outdated": 3, "users": 0 })
    );
    let components = world.look("platform/components");
    assert_eq!(
        json!(versions(&components))["users"][0]["project"],
        "shop/storefront"
    );
}

#[test]
fn a_pipeline_is_told_as_written() {
    let world = World::new();
    world.close();
    let snapshot = world.look("shop/storefront");
    let here = environment(&private_rules(&world.config()), snapshot.own());
    let answer = json!(pipeline(&world.index, &snapshot, &here));
    assert_eq!(answer["incomplete"], false);
    let stages = answer["stages"].as_array().unwrap();
    let names: Vec<_> = stages
        .iter()
        .map(|stage| stage["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["build", "test", "deploy"]);
    let build = &stages[0]["jobs"][0];
    assert_eq!(build["artifacts"], json!(["dist/", "junit report"]));
    assert_eq!(build["when"], json!(["on branches and tags"]));
    assert_eq!(build["place"]["line"], 11);
    assert_eq!(
        stages[1]["jobs"][0]["from"],
        "platform/components templates/lint.yml"
    );
    let deploy = &stages[2]["jobs"][0];
    assert_eq!(deploy["image"], "registry.example.com/base/deployer:1");
    assert_eq!(
        (&deploy["needs"], &deploy["environment"]),
        (&json!(["build"]), &json!("production"))
    );
    assert_eq!(deploy["when"], json!(["on main, by hand"]));

    // The image without a registry is an error, and the way out one click.
    let finding = &answer["findings"][0];
    assert_eq!(finding["severity"], "error");
    assert!(finding["text"].as_str().unwrap().contains("docker.io"));
    let fix = &finding["fix"];
    assert_eq!(fix["image"], "registry.example.com/base/python:3.12");
    let image = To::Image(fix["image"].as_str().unwrap().to_owned());
    let plan = world
        .change("shop/storefront", fix["use"].as_str().unwrap(), image)
        .unwrap();
    (plan.run)().unwrap();
    let after = STOREFRONT.replace(
        "image: python:3.12",
        "image: registry.example.com/base/python:3.12",
    );
    assert_eq!(
        read(world.at("shop/storefront").join(".gitlab-ci.yml")),
        after
    );
}

const COURIER: &str = r#"variables:
  REGION: eu-central

build:
  image: registry.example.com/base/node:22
  tags: [docker]
  script:
    - npm ci
    - echo "$REGION $CI_COMMIT_SHA"

deliver:
  image: alpine:3.20
  tags: [docker, deploy]
  environment: production
  script:
    - TARGET=prod
    - curl --oauth2-bearer "$DEPLOY_TOKEN" "$API_URL/$TARGET"

report:
  script: [echo done]
"#;

#[test]
fn what_lies_around_the_jobs_is_read_from_the_files() {
    let world = World::new();
    let indexes = "registry=https://npm.example.com/\n@open:registry=https://registry.npmjs.org/\n";
    let files = [(".gitlab-ci.yml", COURIER), (".npmrc", indexes)];
    repo(&world.work(), "shop/courier", &files, &[]);
    let said = |world: &World| {
        let snapshot = world.look("shop/courier");
        let here = environment(&private_rules(&world.config()), snapshot.own());
        json!(around(&world.index, &snapshot, &here))
    };
    let place = |answer: &Value, name: &str| {
        let places = answer["places"].as_array().unwrap();
        let found = places.iter().find(|place| place["name"] == name);
        found
            .unwrap_or_else(|| panic!("{name} is not among {places:?}"))
            .clone()
    };

    // Before anybody said anything, nothing is called out of reach and nothing fails.
    let open = said(&world);
    assert_eq!(place(&open, "docker.io")["reach"], "unknown");
    assert_eq!(open["findings"], json!([]));

    world.close();
    let answer = said(&world);
    assert_eq!(answer["jobs"], 3);
    // What is out of reach comes first, with what is taken from there.
    let hub = &answer["places"][0];
    assert_eq!(
        (&hub["kind"], &hub["name"]),
        (&json!("registry"), &json!("docker.io"))
    );
    assert_eq!(hub["reach"], "no");
    assert_eq!(hub["takes"][0]["name"], "alpine:3.20");
    assert_eq!(hub["takes"][0]["blocked"], true);
    assert_eq!(place(&answer, "registry.example.com")["reach"], "yes");
    // A public index is behind the border; one of the company nobody named is not known.
    let public = place(&answer, "registry.npmjs.org");
    assert_eq!(
        (&public["kind"], &public["reach"]),
        (&json!("index"), &json!("no"))
    );
    assert_eq!(place(&answer, "npm.example.com")["reach"], "unknown");
    world.save(
        &world.at("shop/courier"),
        &json!({ "reachable": ["npm.example.com"] }),
    );
    assert_eq!(place(&said(&world), "npm.example.com")["reach"], "yes");

    // What jobs ask of a runner, and where they deliver to.
    let tags: Vec<_> = answer["runners"].as_array().unwrap().iter().collect();
    assert_eq!(tags[0]["tag"], "deploy");
    assert_eq!(tags[0]["jobs"], json!(["deliver"]));
    assert_eq!(tags[1]["jobs"], json!(["build", "deliver"]));
    assert_eq!(answer["untagged"], 1);
    assert_eq!(answer["targets"][0]["name"], "production");
    assert_eq!(answer["targets"][0]["jobs"], json!(["deliver"]));
    assert_eq!(answer["targets"][0]["certainty"], "read");

    // Variables by name: those no file gives a value first, as a guess, and never a value.
    let variables = answer["variables"].as_array().unwrap();
    let names: Vec<_> = variables.iter().map(|one| &one["name"]).collect();
    assert_eq!(names, ["API_URL", "DEPLOY_TOKEN", "REGION"]);
    assert_eq!(variables[1]["given"], "nowhere");
    assert_eq!(variables[1]["jobs"], json!(["deliver"]));
    assert_eq!(variables[1]["certainty"], "guessed");
    assert_eq!(variables[2]["given"], "file");
    assert_eq!(variables[2]["place"]["line"], 2);
    assert!(!answer.to_string().contains("eu-central"), "{answer}");

    // The job that cannot get its image is named, as in the pipeline.
    assert_eq!(answer["findings"][0]["id"], "image-not-reachable");
    assert!(answer["findings"][0]["text"]
        .as_str()
        .unwrap()
        .contains("deliver"));
}

#[test]
fn a_guess_is_no_error() {
    let world = World::new();
    let snapshot = world.look("shop/storefront");
    let here = environment(&private_rules(&world.config()), snapshot.own());
    assert!(json!(here)["suggested"]["registries"].is_array());
    let answer = json!(pipeline(&world.index, &snapshot, &here));
    let findings = answer["findings"].as_array().unwrap();
    assert!(
        findings.iter().all(|one| one["severity"] != "error"),
        "{findings:?}"
    );
}

#[test]
fn versions_are_compared_with_local_tags() {
    let world = World::new();
    let uses = world.uses("shop/storefront");
    let component = named(&uses, "component", Some("1.0.0"));
    assert_eq!(
        (&component["state"], &component["newest"]),
        (&json!("outdated"), &json!("2.0.0"))
    );
    assert_eq!(component["available"], json!(["2.0.0", "1.2.0", "1.0.0"]));
    let include = named(&uses, "include", None);
    assert_eq!(
        (&include["pin"], &include["state"]),
        (&json!("none"), &json!("moving"))
    );
    assert_eq!(named(&uses, "include", Some("v1.0.0"))["newest"], "v1.1.0");
    let package = named(&uses, "package", Some("==1.2.0"));
    assert_eq!(
        (&package["name"], &package["newest"]),
        (&json!("acme_sdk"), &json!("1.3.0"))
    );
    let image = named(&uses, "image", Some("3.12"));
    assert_eq!(
        (&image["state"], image.get("newest")),
        (&json!("unknown"), None)
    );
    assert!(
        uses.iter().all(|one| one["name"] != "requests"),
        "not from here"
    );
}

#[test]
fn a_part_is_compared_with_its_own_versions() {
    let world = World::new();
    let manifest = "{ \"name\": \"@parts/client\", \"version\": \"0.0.0\" }\n";
    let module = "build:\n  script: [make]\n";
    repo(
        &world.work(),
        "sdk/parts",
        &[("client/package.json", manifest), ("ci/build.yml", module)],
        &["client/1.2.0", "client/1.10.0", "server-v5.0.0"],
    );
    let shop = world.at("shop/storefront");
    let uses = "{\n  \"dependencies\": {\n    \"@parts/client\": \"1.2.0\"\n  }\n}\n";
    write(&shop, "package.json", uses);
    let include =
        "include:\n  - project: sdk/parts\n    file: ci/build.yml\n    ref: client/1.2.0\n";
    write(&shop, ".gitlab-ci.yml", include);
    let found = world.uses("shop/storefront");
    let package = named(&found, "package", Some("1.2.0"));
    assert_eq!(
        (&package["state"], &package["newest"]),
        (&json!("outdated"), &json!("1.10.0"))
    );
    let include = named(&found, "include", Some("client/1.2.0"));
    assert_eq!(
        (&include["pin"], &include["state"], &include["newest"]),
        (&json!("tag"), &json!("outdated"), &json!("client/1.10.0"))
    );
    assert_eq!(
        include["available"],
        json!(["client/1.10.0", "client/1.2.0"])
    );
}

#[test]
fn all_ways_to_name_a_version_are_told_apart() {
    let world = World::new();
    let id = "a".repeat(40);
    for (version, pin, state) in [
        ("~latest", "latest", "moving"),
        ("2", "range", "moving"),
        ("1.2", "range", "outdated"),
        ("7", "range", "missing"),
        ("9.9.9", "tag", "missing"),
        ("main", "branch", "moving"),
        ("nightly", "tag", "unknown"),
        ("2.0.0", "tag", "current"),
        ("3.0.0-rc.1", "tag", "current"),
        (id.as_str(), "commit", "unknown"),
        ("$VERSION", "none", "unknown"),
    ] {
        let text = format!(
            "include:\n  - component: git.example.com/platform/components/lint@{version}\n"
        );
        write(&world.at("shop/storefront"), ".gitlab-ci.yml", &text);
        let uses = world.uses("shop/storefront");
        let one = named(&uses, "component", Some(version));
        assert_eq!(
            (&one["pin"], &one["state"]),
            (&json!(pin), &json!(state)),
            "{version}"
        );
    }
    let uses = "include:\n  - component: git.example.com/other/things/lint@1.0.0\n";
    write(&world.at("shop/storefront"), ".gitlab-ci.yml", uses);
    let uses = world.uses("shop/storefront");
    let one = named(&uses, "component", Some("1.0.0"));
    assert_eq!(
        (&one["state"], &one["available"]),
        (&json!("unknown"), &json!([]))
    );
}

#[test]
fn a_change_touches_the_version_and_nothing_else() {
    let world = World::new();
    let folder = world.at("shop/storefront");
    let windows = STOREFRONT.replace('\n', "\r\n");
    for text in [STOREFRONT.to_owned(), windows] {
        let line_break = if text.contains('\r') { "\r\n" } else { "\n" };
        for (kind, written, to, before, after) in [
            (
                "component",
                Some("1.0.0"),
                "2.0.0",
                "lint@1.0.0 # keep me",
                "lint@2.0.0 # keep me".to_owned(),
            ),
            (
                "include",
                Some("v1.0.0"),
                "v1.1.0",
                "ref: 'v1.0.0'",
                "ref: 'v1.1.0'".to_owned(),
            ),
            (
                "image",
                Some("3.12"),
                "3.13",
                "image: python:3.12",
                "image: python:3.13".to_owned(),
            ),
            (
                "include",
                None,
                "v1.1.0",
                "\"platform/ci-modules\"",
                format!("\"platform/ci-modules\"{line_break}    ref: 'v1.1.0'"),
            ),
        ] {
            write(&folder, ".gitlab-ci.yml", &text);
            let uses = world.uses("shop/storefront");
            let id = named(&uses, kind, written)["id"]
                .as_str()
                .unwrap()
                .to_owned();
            let plan = world
                .change("shop/storefront", &id, To::Version(to.to_owned()))
                .unwrap();
            assert_eq!(plan.blocked, None);
            (plan.run)().unwrap();
            assert_eq!(
                read(folder.join(".gitlab-ci.yml")),
                text.replacen(before, &after, 1)
            );
        }
    }
    let uses = world.uses("shop/storefront");
    let id = named(&uses, "package", Some("==1.2.0"))["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let plan = world
        .change("shop/storefront", &id, To::Version("1.3.0".to_owned()))
        .unwrap();
    assert_eq!(plan.warnings, Vec::<String>::new());
    (plan.run)().unwrap();
    let text = read(folder.join("requirements.txt"));
    assert_eq!(text, "requests==2.0\r\nacme_sdk==1.3.0  # ours\r\n");
}

#[test]
fn a_number_without_quotes_gets_some() {
    let world = World::new();
    let folder = world.at("shop/storefront");
    git(&world.at("platform/ci-modules"), &["tag", "1.10"]);
    let text =
        "include:\n  - project: platform/ci-modules\n    ref: v1.0.0\n    file: /python.yml\n";
    write(&folder, ".gitlab-ci.yml", text);
    let uses = world.uses("shop/storefront");
    let id = uses[0]["id"].as_str().unwrap();
    let plan = world
        .change("shop/storefront", id, To::Version("1.10".to_owned()))
        .unwrap();
    (plan.run)().unwrap();
    let after = read(folder.join(".gitlab-ci.yml"));
    assert_eq!(after, text.replace("v1.0.0", "'1.10'"));
}

#[test]
fn a_change_warns_and_refuses_when_the_file_moved_on() {
    let world = World::new();
    let uses = world.uses("shop/storefront");
    let id = named(&uses, "component", Some("1.0.0"))["id"]
        .as_str()
        .unwrap();
    let warned = |to: &str, word: &str| {
        let plan = world
            .change("shop/storefront", id, To::Version(to.to_owned()))
            .unwrap();
        assert!(
            plan.warnings.iter().any(|text| text.contains(word)),
            "{to}: {:?}",
            plan.warnings
        );
        plan
    };
    warned("9.9.9", "has no `9.9.9`");
    warned("main", "is a branch");
    warned("3.0.0-rc.1", "pre-release");
    let plan = warned("2.0.0", "major step");
    let path = world.at("shop/storefront").join(".gitlab-ci.yml");
    let edited = format!("{STOREFRONT}# more\n");
    fs::write(&path, &edited).unwrap();
    assert!(matches!((plan.run)(), Err(Error::Changed(_))));
    assert_eq!(read(path), edited);
    let bad = world.change("shop/storefront", id, To::Version("1\nx: y".to_owned()));
    assert!(matches!(bad, Err(Error::Invalid(_))));
    let gone = world.change(
        "shop/storefront",
        "component|x|y|z|1",
        To::Version("1".to_owned()),
    );
    assert!(matches!(gone, Err(Error::Changed(_))));
}

#[test]
fn the_map_shows_who_hangs_on_whom() {
    let world = World::new();
    world.close();
    let shown = json!(world.folder_map());
    let edges = shown["edges"].as_array().unwrap();
    let edge = |to: &str, label: Option<&str>| {
        let fits = |one: &&Value| {
            one["from"] == "repository:git.example.com/shop/storefront"
                && one["to"] == to
                && one["label"].as_str() == label
        };
        edges
            .iter()
            .find(fits)
            .unwrap_or_else(|| panic!("{to}: {edges:#?}"))
    };
    let lint = edge(
        "component:git.example.com/platform/components/lint",
        Some("1.0.0"),
    );
    assert_eq!(lint["pin"], "pinned");
    let modules = "repository:git.example.com/platform/ci-modules";
    assert_eq!(edge(modules, None)["pin"], "moving");
    assert_eq!(edge(modules, Some("v1.0.0"))["pin"], "pinned");
    assert_eq!(
        edge("package:python:acme-sdk", Some("==1.2.0"))["kind"],
        "package"
    );
    let python = edge("image:docker.io/python", Some("3.12"));
    assert_eq!(python["blocked"], true);
    let internal = edge("image:registry.example.com/base/python", Some("3.12"));
    assert_eq!(internal.get("blocked"), None);
    let ids: Vec<_> = shown["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|node| &node["id"])
        .collect();
    let mut once = ids.clone();
    once.dedup();
    assert_eq!(ids.len(), once.len());
    assert_eq!(shown["truncated"], false);
    assert_eq!(json!(world.folder_map()), shown, "the same twice");

    let private = private_rules(&world.config());
    let sdk = json!(map(
        &world.index,
        &world.look("sdk/python-sdk"),
        &private,
        Scope::Repository,
        None
    ));
    let users = sdk["edges"].as_array().unwrap().iter();
    let users = users.filter(|edge| edge["kind"] == "package").count();
    assert_eq!(users, 1);
}

const BUILD: &str = "spec:\n  inputs:\n    stage:\n      default: build\n---\nbuild-image:\n  stage: $[[ inputs.stage ]]\n  image: registry.example.com/docker/docker:27\n  script:\n    - docker build -t $CI_REGISTRY_IMAGE:$CI_COMMIT_TAG .\n    - docker push $CI_REGISTRY_IMAGE:$CI_COMMIT_TAG\n";
const CHECKOUT: &str = r"include:
  - component: $CI_SERVER_FQDN/platform/blocks/build@1.4.0

stages: [test, build, deploy]

default:
  image: registry.example.com/docker/node:22

unit:
  stage: test
  script:
    - pip install -r requirements.txt
    - pytest
  artifacts:
    paths: [report/]

contract:
  stage: test
  image: python:3.12
  script: [./contract.sh]

roll-out:
  stage: deploy
  script: [./deploy.sh]
  environment: production
  when: manual
";

/// The links of one job of the map of `shop/checkout`, as `how to`.
fn links(shown: &Value, job: &str) -> Vec<String> {
    let stages = shown["works"]["stages"].as_array().unwrap();
    let jobs = stages
        .iter()
        .flat_map(|stage| stage["jobs"].as_array().unwrap());
    let job = jobs.clone().find(|one| one["name"] == job).unwrap();
    let links = job["links"].as_array().unwrap().iter();
    links
        .map(|link| {
            let how = link["how"].as_str().unwrap();
            let to = link["to"].as_str().unwrap();
            let sure = link["certainty"].as_str().unwrap();
            format!("{how} {to} {sure}")
        })
        .collect()
}

#[test]
fn a_job_says_what_it_has_to_do_with_the_map() {
    let world = World::new();
    let work = world.work();
    repo(
        &work,
        "platform/blocks",
        &[("templates/build.yml", BUILD)],
        &["1.4.0", "1.6.0"],
    );
    repo(
        &work,
        "shop/checkout",
        &[
            (".gitlab-ci.yml", CHECKOUT),
            ("requirements.txt", "acme_sdk==1.2.0\n"),
            ("Dockerfile", "FROM registry.example.com/docker/node:22\n"),
        ],
        &["2.8.0"],
    );
    let user = "smoke:\n  image: registry.example.com/shop/checkout:2.8.0\n  script: [./smoke]\n";
    repo(&work, "shop/smoke", &[(".gitlab-ci.yml", user)], &[]);
    world.close();
    let private = private_rules(&world.config());
    let snapshot = world.look("shop/checkout");
    let shown = json!(map(
        &world.index,
        &snapshot,
        &private,
        Scope::Repository,
        None
    ));
    let works = &shown["works"];
    let stages: Vec<_> = works["stages"].as_array().unwrap().iter().collect();
    let names: Vec<_> = stages.iter().map(|stage| &stage["name"]).collect();
    assert_eq!(names, ["test", "build", "deploy"]);
    assert_eq!(works["incomplete"], false);

    let node = "image:registry.example.com/docker/node";
    let own = "image:registry.example.com/shop/checkout";
    assert_eq!(
        links(&shown, "unit"),
        [
            format!("image {node} read"),
            "installs package:python:acme-sdk guessed".to_owned()
        ]
    );
    // What a component brings counts like a job written here; whose registry the variable
    // means is concluded from the one who uses the image.
    assert_eq!(
        links(&shown, "build-image"),
        [
            "from component:git.example.com/platform/blocks/build read".to_owned(),
            "image image:registry.example.com/docker/docker read".to_owned(),
            format!("builds {own} guessed"),
            format!("pushes {own} guessed"),
            format!("base {node} guessed"),
        ]
    );
    assert_eq!(
        links(&shown, "contract"),
        ["image image:docker.io/python read"]
    );
    let jobs = stages
        .iter()
        .flat_map(|stage| stage["jobs"].as_array().unwrap());
    let job = |name: &str| jobs.clone().find(|one| one["name"] == name).unwrap();
    assert_eq!(job("contract")["links"][0]["blocked"], true);
    assert_eq!(job("unit")["does"], json!(["runs tests"]));
    assert_eq!(job("unit")["artifacts"], json!(["report/"]));
    let deploy = job("roll-out");
    assert_eq!(deploy["manual"], true);
    assert_eq!(deploy["environment"], "production");

    let nodes = shown["nodes"].as_array().unwrap();
    assert!(nodes.iter().all(|node| node["kind"] != "artifact"));
    let python = nodes
        .iter()
        .find(|node| node["id"] == "image:docker.io/python");
    let finding = &python.unwrap()["findings"][0];
    assert_eq!(finding["id"], "image-not-reachable");
    let edges = shown["edges"].as_array().unwrap();
    let edge = |to: &str, kind: &str| {
        let fits = |edge: &&Value| edge["to"] == to && edge["kind"] == kind;
        edges.iter().find(fits).unwrap().clone()
    };
    assert_eq!(edge(own, "publishes")["certainty"], "guessed");
    let component = edge(
        "component:git.example.com/platform/blocks/build",
        "component",
    );
    assert_eq!(component["state"], "outdated");
    assert_eq!(component["newest"], "1.6.0");

    // Seen from the whole folder, the one who builds an image is where its line starts.
    let folder = json!(world.folder_map());
    assert_eq!(folder.get("works"), None);
    let built = folder["edges"]
        .as_array()
        .unwrap()
        .iter()
        .find(|edge| edge["kind"] == "publishes" && edge["to"] == own);
    assert_eq!(
        built.unwrap()["from"],
        "repository:git.example.com/shop/checkout"
    );
}

#[test]
fn what_changes_on_disk_is_seen_at_once() {
    let world = World::new();
    world.uses("shop/storefront");
    git(&world.at("platform/components"), &["tag", "2.1.0"]);
    let uses = world.uses("shop/storefront");
    assert_eq!(named(&uses, "component", Some("1.0.0"))["newest"], "2.1.0");
    git(&world.at("platform/components"), &["pack-refs", "--all"]);
    git(
        &world.at("platform/components"),
        &["tag", "--delete", "2.1.0"],
    );
    let uses = world.uses("shop/storefront");
    assert_eq!(named(&uses, "component", Some("1.0.0"))["newest"], "2.0.0");
    let more = "FROM registry.example.com/base/node:22\n";
    write(&world.at("shop/storefront"), "web/Dockerfile", more);
    let uses = world.uses("shop/storefront");
    assert!(uses
        .iter()
        .any(|one| one["name"] == "registry.example.com/base/node"));
    repo(&world.work(), "shop/new", &[("README.md", "New\n")], &[]);
    let nodes = json!(world.folder_map())["nodes"].clone();
    assert!(nodes
        .as_array()
        .unwrap()
        .iter()
        .any(|node| node["label"] == "shop/new"));
}

#[test]
fn a_package_published_by_an_included_template_finds_its_users() {
    let world = World::new();
    let manifest = "{ \"name\": \"@acme/ui\", \"version\": \"0.0.0\" }\n";
    repo(
        &world.work(),
        "sdk/ui",
        &[("package.json", manifest)],
        &["v2.0.0", "v2.1.0"],
    );
    let uses = "{\n  \"dependencies\": {\n    \"@acme/ui\": \"^1.4.0\"\n  }\n}\n";
    write(&world.at("shop/storefront"), "package.json", uses);
    let found = world.uses("shop/storefront");
    let package = named(&found, "package", Some("^1.4.0"));
    assert_eq!(
        (&package["pin"], &package["state"]),
        (&json!("range"), &json!("outdated"))
    );
    let taken_by = json!(versions(&world.look("sdk/ui")))["users"].clone();
    assert_eq!(taken_by[0]["project"], "shop/storefront");
    let id = package["id"].as_str().unwrap();
    let to = To::Version("2.1.0".to_owned());
    let plan = world.change("shop/storefront", id, to).unwrap();
    assert!(
        plan.warnings[0].contains("major step"),
        "{:?}",
        plan.warnings
    );
    (plan.run)().unwrap();
    let text = read(world.at("shop/storefront").join("package.json"));
    assert_eq!(text, uses.replace("^1.4.0", "^2.1.0"));
}

#[test]
fn a_folder_without_anything_has_an_answer_too() {
    let dir = tempfile::tempdir().unwrap();
    let index = Index::default();
    let private = private_rules(dir.path());
    let look = Look {
        cwd: dunce::canonicalize(dir.path()).unwrap(),
        folders: vec![dir.path().to_owned()],
    };
    let snapshot = index.look(&look, &private);
    let here = environment(&private, snapshot.own());
    let answer = json!(overview(&index, &snapshot, here));
    assert_eq!(
        (&answer["kind"], &answer["findings"]),
        (&json!("unknown"), &json!([]))
    );
    assert_eq!(json!(versions(&snapshot))["uses"], json!([]));
}

/// Prints how long answers take with 300 repositories. Run it with
/// `cargo test --release -p codevello-repo -- --ignored --nocapture three_hundred`.
#[test]
#[ignore = "a measurement, not a check"]
fn three_hundred_repositories() {
    let world = World::new();
    world.close();
    for number in 0..296 {
        let project = format!("team-{}/service-{number}", number % 12);
        let version = ["1.0.0", "1.2.0", "2.0.0"][number % 3];
        let text = STOREFRONT.replace("lint@1.0.0", &format!("lint@{version}"));
        let mut files = vec![
            (".gitlab-ci.yml".to_owned(), text),
            ("requirements.txt".to_owned(), "acme-sdk>=1.2\n".to_owned()),
            ("Dockerfile".to_owned(), "FROM python:3.12\n".to_owned()),
        ];
        for part in 0..60 {
            files.push((format!("src/part-{part}/code.py"), "pass\n".to_owned()));
            files.push((
                format!("deploy/part-{part}.yaml"),
                "kind: Service\nname: x\n".to_owned(),
            ));
        }
        let files: Vec<_> = files
            .iter()
            .map(|(path, text)| (path.as_str(), text.as_str()))
            .collect();
        repo(&world.work(), &project, &files, &["1.0.0"]);
    }
    for turn in ["cold", "warm", "warm again"] {
        let start = Instant::now();
        let shown = world.folder_map();
        println!(
            "{turn}: map of {} nodes, {} edges: {:?}",
            shown.nodes.len(),
            shown.edges.len(),
            start.elapsed()
        );
        let start = Instant::now();
        let snapshot = world.look("shop/storefront");
        let here = environment(&private_rules(&world.config()), snapshot.own());
        println!("{turn}: look {:?}", start.elapsed());
        overview(&world.index, &snapshot, here);
        println!("{turn}: overview {:?}", start.elapsed());
        let start = Instant::now();
        world.uses("shop/storefront");
        println!("{turn}: versions {:?}", start.elapsed());
    }
}
