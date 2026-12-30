//! What the help with pipeline files asks a GitLab server, against a small one on this machine.

#![allow(
    clippy::unwrap_used,
    reason = "a failed setup step should fail the test"
)]

#[expect(dead_code, reason = "the other tests need more of it")]
mod support;

use codevello_auth::{MemorySecretStore, SecretStore};
use codevello_core::SecretRedactor;
use codevello_forge::Lookup;
use codevello_gitlab::origin::{Answer, Origin, Question, Refusal, Target, What};
use serde_json::json;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use support::{not_found, ok, token, Answer as Reply, Fake, Request};
use tempfile::TempDir;
use tokio::runtime::Runtime;

const OLD: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const NEW: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const LINT: &str = "spec:\n  inputs:\n    stage:\n---\nlint:\n  script: [x]\n";

fn gitlab(request: &Request) -> Reply {
    match request.what().as_str() {
        "GET /projects/platform%2Fcomponents" => ok(
            json!({ "id": 7, "path_with_namespace": "platform/components",
                       "default_branch": "main" }),
        ),
        "GET /projects/7/repository/tags/0.2.0" => ok(json!({ "commit": { "id": OLD } })),
        "GET /projects/7/repository/tags/1.4.2" | "GET /projects/7/repository/branches/main" => {
            ok(json!({ "commit": { "id": NEW } }))
        }
        "GET /projects/7/repository/commits/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa" => {
            ok(json!({ "id": OLD }))
        }
        "GET /projects/7/releases" => ok(json!([
            { "tag_name": "2.0.0", "upcoming_release": true },
            { "tag_name": "1.4.2" }, { "tag_name": "1.4.1" }, { "tag_name": "0.2.0" }
        ])),
        "GET /projects/7/repository/tags" => ok(json!([{ "name": "1.5.0" }])),
        "GET /projects/7/repository/files/templates%2Flint.yml/raw"
            if request.asks(&format!("ref={OLD}")) =>
        {
            Reply::Raw(200, Vec::new(), LINT.as_bytes().to_vec())
        }
        "GET /projects/7/repository/tree" => ok(json!([
            { "path": "templates", "type": "tree" }, { "path": "templates/lint.yml", "type": "blob" }
        ])),
        "GET /projects/7/environments" => ok(json!([{ "name": "staging" }])),
        "GET /projects" => ok(json!([{ "path_with_namespace": "platform/components" }])),
        "POST /api/graphql" => {
            let query = request.body["query"].as_str().unwrap();
            assert!(
                !query.contains("value"),
                "a value is never asked for: {query}"
            );
            // A server from before variables had a description.
            if query.contains("description") {
                return ok(json!({ "errors": [{ "message": "no such field" }] }));
            }
            let own = json!([{ "key": "HOST", "protected": true, "environmentScope": "prod" }]);
            let group = json!([{ "key": "TOKEN", "groupName": "shop", "environmentScope": "*" }]);
            ok(json!({ "data": { "project": {
                "ciVariables": { "nodes": own }, "inheritedCiVariables": { "nodes": group }
            } } }))
        }
        _ => not_found(),
    }
}

struct World {
    dir: TempDir,
    runtime: Runtime,
    lookup: Lookup,
}

impl World {
    /// A repository on `remote`, and a user signed in to `servers`.
    fn new(remote: &str, servers: &[String]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("app/.git")).unwrap();
        let config = format!("[remote \"origin\"]\n\turl = {remote}\n");
        fs::write(dir.path().join("app/.git/config"), config).unwrap();
        let list: Vec<_> = servers.iter().map(|url| json!({ "url": url })).collect();
        let list = json!({ "servers": list }).to_string();
        fs::write(dir.path().join("gitlab.json"), list).unwrap();
        let secrets = MemorySecretStore::default();
        for url in servers {
            secrets
                .set_secret(&format!("gitlab:{url}"), &token())
                .unwrap();
        }
        let runtime = Runtime::new().unwrap();
        let lookup = Lookup::new(
            dir.path().to_owned(),
            Arc::new(secrets),
            SecretRedactor::new(),
            runtime.handle().clone(),
        );
        Self {
            dir,
            runtime,
            lookup,
        }
    }

    fn ask(&self, host: Option<&str>, project: &str, what: What) -> Result<Answer, Refusal> {
        let root: &Path = &self.dir.path().join("app");
        self.lookup.look_up(&Question {
            from: Target {
                root: root.to_owned(),
                host: host.map(str::to_owned),
                project: project.to_owned(),
            },
            what,
        })
    }

    fn version(&self, name: &str) -> Option<(String, String)> {
        let what = What::Version(Some(name.to_owned()));
        match self.ask(None, "platform/components", what).unwrap() {
            Answer::Version { commit, name } => Some((commit, name)),
            Answer::Nothing => None,
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn every_way_to_name_a_version_leads_to_its_commit() {
    let fake = Fake::start(gitlab);
    let world = World::new(&format!("{}/shop/app.git", fake.url()), &[fake.url()]);
    let is = |commit: &str, name: &str| Some((commit.to_owned(), name.to_owned()));
    assert_eq!(world.version("0.2.0"), is(OLD, "0.2.0"));
    assert_eq!(world.version("refs/tags/0.2.0"), is(OLD, "0.2.0"));
    assert_eq!(world.version("main"), is(NEW, "main"));
    assert_eq!(world.version(OLD), is(OLD, OLD));
    // Releases count before mere tags, and one that is only planned does not.
    for partial in ["1", "1.4", "~latest"] {
        assert_eq!(world.version(partial), is(NEW, "1.4.2"), "{partial}");
    }
    assert_eq!(world.version("9.9.9"), None);
    let default = world.ask(None, "platform/components", What::Version(None));
    assert!(matches!(default, Ok(Answer::Version { name, .. }) if name == "main"));
}

#[test]
fn files_come_from_the_commit_and_every_request_only_reads() {
    let fake = Fake::start(gitlab);
    let world = World::new(&format!("{}/shop/app.git", fake.url()), &[fake.url()]);
    let file = |path: &str| {
        let what = What::File {
            commit: OLD.to_owned(),
            path: path.to_owned(),
        };
        world.ask(None, "platform/components", what)
    };
    assert_eq!(
        file("templates/lint.yml"),
        Ok(Answer::File(LINT.to_owned()))
    );
    assert_eq!(file("templates/none.yml"), Ok(Answer::Nothing));
    let what = What::Files {
        commit: OLD.to_owned(),
    };
    let files = world.ask(None, "platform/components", what);
    assert_eq!(
        files,
        Ok(Answer::Files(vec!["templates/lint.yml".to_owned()]))
    );
    let hidden = world.ask(None, "platform/secret", What::Version(None));
    assert!(hidden.unwrap_err().why.contains("platform/secret"));
    assert_eq!(fake.changes(), [""; 0]);
    for request in fake.requests() {
        assert_eq!(request.headers["private-token"], token());
    }
}

#[test]
fn nobody_is_asked_but_the_server_of_the_repository() {
    let (own, other) = (Fake::start(gitlab), Fake::start(gitlab));
    // Signed in elsewhere only: neither server hears of it.
    let world = World::new("https://git.example.com/shop/app.git", &[other.url()]);
    let version = || What::Version(Some("0.2.0".to_owned()));
    let refused = world
        .ask(None, "platform/components", version())
        .unwrap_err();
    assert!(refused.everything);
    assert!(refused.why.contains("not signed in to git.example.com"));
    assert!(other.requests().is_empty());
    // A component that names another server, even one the user is signed in to.
    let servers = [own.url(), other.url()];
    let world = World::new(&format!("{}/shop/app.git", own.url()), &servers);
    let refused = world.ask(Some(&other.host()), "platform/components", version());
    assert!(!refused.unwrap_err().everything);
    assert!(own.requests().is_empty() && other.requests().is_empty());
    let own_name = own.host();
    let answer = world.ask(Some(&own_name), "platform/components", version());
    assert!(answer.is_ok());
    drop(world.runtime);
}

#[test]
fn a_token_that_has_expired_stops_all_questions_with_a_way_out() {
    let fake = Fake::start(|_| Reply::Json(401, json!({ "message": "401 Unauthorized" })));
    let world = World::new(&format!("{}/shop/app.git", fake.url()), &[fake.url()]);
    let refused = world.ask(None, "a/b", What::Version(None)).unwrap_err();
    assert!(
        refused.everything && refused.why.contains("sign in"),
        "{refused:?}"
    );
}

#[test]
fn names_are_listed_and_the_value_of_a_variable_is_never_asked_for() {
    let fake = Fake::start(gitlab);
    let world = World::new(&format!("{}/shop/app.git", fake.url()), &[fake.url()]);
    let ask = |what| world.ask(None, "platform/components", what).unwrap();
    let names = |names: &[&str]| Answer::Names(names.iter().map(|&name| name.into()).collect());
    assert_eq!(ask(What::Versions), names(&["1.5.0"]));
    assert_eq!(ask(What::Environments), names(&["staging"]));
    assert_eq!(ask(What::Projects), names(&["platform/components"]));
    let Answer::Variables(found) = ask(What::Variables) else {
        panic!("variables are expected");
    };
    let found: Vec<_> = (found.iter())
        .map(|one| {
            (
                one.name.as_str(),
                one.group.as_deref(),
                one.protected,
                one.scope.as_str(),
            )
        })
        .collect();
    assert_eq!(
        found,
        [
            ("HOST", None, true, "prod"),
            ("TOKEN", Some("shop"), false, "*")
        ]
    );
}

#[test]
fn a_server_below_a_path_is_named_from_the_list_of_servers() {
    let below = "https://git.example.com/gitlab".to_owned();
    let world = World::new("x", &["https://git.example.org".to_owned(), below]);
    let found = world.lookup.below_a_path();
    let found: Vec<_> = found.iter().map(|one| (&*one.host, &*one.path)).collect();
    assert_eq!(found, [("git.example.com", "gitlab")]);
}
