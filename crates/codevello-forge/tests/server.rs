//! The client against a small GitLab on this machine.

#![allow(
    clippy::unwrap_used,
    reason = "a failed setup step should fail the test"
)]

mod support;

use codevello_core::SecretRedactor;
use codevello_forge::replace::{Plan, Record, Replaced, Wanted};
use codevello_forge::{Address, Client, ForgeError, Project, RunState};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use support::{not_found, ok, token, Answer, Fake, Request};

const PROJECT: u64 = 7;
const OLD: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const NEW: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn client_at(url: &str) -> Client {
    let address = Address::parse(url).unwrap();
    Client::new(address, &token(), SecretRedactor::new()).unwrap()
}

fn client(fake: &Fake) -> Client {
    client_at(&fake.url())
}

fn job(state: &str) -> Value {
    json!({ "id": 5, "name": "unit", "stage": "test", "status": state,
            "failure_reason": "script_failure", "tag_list": [] })
}

#[tokio::test]
async fn a_token_goes_in_a_header_to_a_server_below_a_path() {
    let fake = Fake::start(|request| match request.what().as_str() {
        "GET /personal_access_tokens/self" => {
            ok(json!({ "scopes": ["read_api"], "user_id": 3, "expires_at": "2999-01-01" }))
        }
        "GET /user" => ok(json!({ "id": 3, "username": "sam" })),
        _ => not_found(),
    });
    let client = client_at(&format!("{}/gitlab", fake.url()));
    let who = client.sign_in().await.unwrap();
    assert_eq!(who.user.as_deref(), Some("sam"));
    assert!(!who.is_complete());
    for request in fake.requests() {
        assert!(request.target.starts_with("/gitlab/api/v4/"), "{request:?}");
        assert_eq!(request.headers["private-token"], token());
        assert!(!request.target.contains("glpat"));
    }
}

#[tokio::test]
async fn a_token_never_follows_a_redirect_to_another_server() {
    let other = Fake::start(|_| ok(json!({})));
    let target = format!("{}/api/v4/projects/7", other.url());
    // Another name for the same machine is another server all the same.
    let elsewhere = target.replace("127.0.0.1", "localhost");
    let fake =
        Fake::start(move |_| Answer::Raw(302, vec![("location", elsewhere.clone())], Vec::new()));
    let error = client(&fake).project("platform/app").await.unwrap_err();
    assert!(
        error.to_string().contains("The token was not sent there"),
        "{error}"
    );
    assert!(other.requests().is_empty());
}

#[tokio::test]
async fn a_moved_project_is_followed_on_the_same_server() {
    let fake = Fake::start(|request| match request.what().as_str() {
        "GET /projects/platform%2Fold" => {
            let to = "http://127.0.0.1/api/v4/projects/7".to_owned();
            Answer::Raw(301, vec![("location", to)], Vec::new())
        }
        "GET /projects/7" => ok(json!({ "id": 7, "path_with_namespace": "platform/app" })),
        _ => not_found(),
    });
    let project = client(&fake).project("platform/old").await.unwrap();
    assert_eq!((project.id, project.path.as_str()), (7, "platform/app"));
}

#[tokio::test]
async fn a_refusal_names_its_reason_and_never_the_token() {
    let answers = [
        (401, json!({ "message": "401 Unauthorized" }), "signed_out"),
        (
            403,
            json!({ "error": "insufficient_scope", "scope": "api" }),
            "forbidden",
        ),
        (
            404,
            json!({ "message": "404 Project Not Found" }),
            "not_found",
        ),
        (
            502,
            json!({ "message": format!("bad {}", token()) }),
            "server",
        ),
        (
            400,
            json!({ "message": format!("bad {}", token()) }),
            "refused",
        ),
    ];
    for (status, body, reason) in answers {
        let fake = Fake::start(move |_| Answer::Json(status, body.clone()));
        let error = client(&fake).project("platform/app").await.unwrap_err();
        assert_eq!(error.reason(), reason, "{error}");
        assert!(
            !format!("{error} {error:?}").contains(&token()),
            "{error:?}"
        );
    }
    let closed = client_at("http://127.0.0.1:1");
    let error = closed.project("platform/app").await.unwrap_err();
    assert_eq!(error.reason(), "offline", "{error}");
}

#[tokio::test]
async fn a_server_that_asks_for_a_pause_gets_it() {
    let fake = Fake::start(|_| {
        let headers = vec![("retry-after", "60".to_owned())];
        Answer::Raw(429, headers, Vec::new())
    });
    let client = client(&fake);
    for _ in 0..3 {
        let error = client.job(PROJECT, 5).await.unwrap_err();
        assert!(
            matches!(error, ForgeError::RateLimited(Some(_))),
            "{error:?}"
        );
    }
    assert_eq!(fake.requests().len(), 1);
}

#[tokio::test]
async fn what_did_not_change_is_not_sent_again() {
    let fake = Fake::start(|request| {
        if request
            .headers
            .get("if-none-match")
            .is_some_and(|tag| tag == "\"one\"")
        {
            return Answer::Raw(304, Vec::new(), Vec::new());
        }
        let headers = vec![("etag", "\"one\"".to_owned())];
        Answer::Raw(200, headers, job("running").to_string().into_bytes())
    });
    let client = client(&fake);
    client.job(PROJECT, 5).await.unwrap();
    // Within a moment it is not even asked.
    client.job(PROJECT, 5).await.unwrap();
    assert_eq!(fake.requests().len(), 1);
    let job = client.job_now(PROJECT, 5).await.unwrap();
    assert_eq!(job.state, RunState::Running);
    assert_eq!(fake.requests().len(), 2);
    assert_eq!(fake.requests()[1].headers["if-none-match"], "\"one\"");
}

#[tokio::test]
async fn pages_are_read_to_the_end_and_missing_rules_are_said() {
    let fake = Fake::start(|request| match request.what().as_str() {
        "GET /projects/7/repository/branches" => {
            let last = request.asks("page_token=b");
            let name = if last { "work" } else { "main" };
            let branch = json!([{ "name": name, "default": !last, "protected": !last,
                                  "can_push": last }]);
            let next = "<http://127.0.0.1/api/v4/projects/7/repository/branches?per_page=100&page_token=b>; rel=\"next\"";
            let headers = if last {
                vec![]
            } else {
                vec![("link", next.to_owned())]
            };
            Answer::Raw(200, headers, branch.to_string().into_bytes())
        }
        "GET /projects/7/repository/tags" => ok(json!([
            { "name": "v1", "commit": { "id": OLD }, "protected": true, "release": null }
        ])),
        _ => Answer::Json(403, json!({ "message": "403 Forbidden" })),
    });
    let refs = client(&fake).refs(PROJECT).await.unwrap();
    let names: Vec<&str> = refs.branches.iter().map(|one| one.name.as_str()).collect();
    assert_eq!(names, ["main", "work"]);
    assert_eq!(refs.branches[0].push.as_deref(), Some("Not you"));
    assert!(refs.tags[0].protected && !refs.tags[0].release);
    assert!(refs.unknown.unwrap().contains("does not show you"));
}

#[tokio::test]
async fn an_older_server_lists_downstream_pipelines_under_the_old_name() {
    let fake = Fake::start(|request| match request.what().as_str() {
        "GET /projects/7/pipelines/9" => {
            ok(json!({ "id": 9, "status": "running", "ref": "main", "sha": NEW }))
        }
        "GET /projects/7/pipelines/9/jobs" => ok(json!([job("failed")])),
        "GET /projects/7/pipelines/9/bridges" => ok(json!([{
            "id": 6, "name": "start", "stage": "after", "status": "success",
            "downstream_pipeline": { "id": 10, "status": "failed", "ref": "main", "sha": OLD,
                "web_url": "https://git.example.com/platform/other/-/pipelines/10" },
        }])),
        _ => not_found(),
    });
    let client = client(&fake);
    for _ in 0..2 {
        let pipeline = client.pipeline(PROJECT, 9).await.unwrap();
        assert_eq!(pipeline.downstream[0].project, "platform/other");
        let stages: Vec<&str> = pipeline
            .stages
            .iter()
            .map(|one| one.name.as_str())
            .collect();
        assert_eq!(stages, ["test", "after"]);
        tokio::time::sleep(Duration::from_millis(2_100)).await;
    }
    assert_eq!(fake.count("GET /projects/7/pipelines/9/trigger_jobs"), 1);
}

#[tokio::test]
async fn a_growing_log_is_continued_and_not_fetched_again() {
    let log = Arc::new(Mutex::new(String::from("$ make\nfirst\n")));
    let (served, over) = (log.clone(), Arc::new(AtomicBool::new(false)));
    let ended = over.clone();
    let fake = Fake::start(move |request| {
        if request.what() == "GET /projects/7/jobs/5" {
            return ok(job(if ended.load(Ordering::SeqCst) {
                "failed"
            } else {
                "running"
            }));
        }
        let log = served.lock().unwrap().clone().into_bytes();
        let Some(range) = request.headers.get("range") else {
            return Answer::Raw(200, Vec::new(), log);
        };
        let from = range.trim_start_matches("bytes=").trim_end_matches('-');
        let from: usize = from.parse().unwrap();
        if from >= log.len() {
            return Answer::Raw(416, Vec::new(), Vec::new());
        }
        let place = format!("bytes {from}-{}/{}", log.len() - 1, log.len());
        Answer::Raw(206, vec![("content-range", place)], log[from..].to_vec())
    });
    let client = client(&fake);
    let first = client.log(PROJECT, 5, None, None).await.unwrap();
    assert_eq!((first.total_lines, first.complete), (2, false));
    // Nothing new is no error.
    client.log(PROJECT, 5, None, None).await.unwrap();
    log.lock()
        .unwrap()
        .push_str("fatal: broken\nERROR: Job failed: exit code 2\n");
    over.store(true, Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(2_100)).await;
    let last = client.log(PROJECT, 5, None, None).await.unwrap();
    assert_eq!((last.total_lines, last.complete), (4, true));
    assert_eq!(
        last.diagnosis.unwrap().text,
        "The command `make` ended with exit code 2."
    );
    let asked = client.log(PROJECT, 5, Some(3), Some(1)).await.unwrap();
    assert_eq!(asked.sections[0].lines, ["fatal: broken"]);
    let traces = fake.requests().into_iter();
    let traces: Vec<Request> = traces
        .filter(|one| one.target.ends_with("/trace"))
        .collect();
    assert_eq!(traces.len(), 3);
    assert_eq!(traces[2].headers["range"], "bytes=13-");
}

#[tokio::test]
async fn a_log_kept_elsewhere_is_fetched_without_the_token() {
    let bucket = Fake::start(|_| Answer::Raw(200, Vec::new(), b"$ make\nfatal: x\n".to_vec()));
    let target = format!("{}/logs/5?signature=invented", bucket.url());
    let fake = Fake::start(move |request| match request.what().as_str() {
        "GET /projects/7/jobs/5" => ok(job("failed")),
        _ => Answer::Raw(302, vec![("location", target.clone())], Vec::new()),
    });
    let log = client(&fake).log(PROJECT, 5, None, None).await.unwrap();
    assert_eq!(log.total_lines, 2);
    let requests = bucket.requests();
    assert_eq!(requests.len(), 1);
    assert!(!format!("{requests:?}").contains(&token()));
}

/// A project with one published version, which remembers what is done to it.
struct Registry {
    tag: Option<&'static str>,
    packages: Vec<u64>,
    fails: Option<(&'static str, Failure)>,
}

#[derive(Clone, Copy, PartialEq)]
enum Failure {
    Refuses,
    /// Does it, and the answer is lost.
    DoneInSilence,
    /// Does nothing, and the answer is lost.
    Lost,
    /// Does it, and a proxy in between answers that it took too long.
    DoneTooLate,
}

impl Registry {
    fn new(fails: Option<(&'static str, Failure)>) -> Arc<Mutex<Self>> {
        Arc::new(Mutex::new(Self {
            tag: Some(OLD),
            packages: vec![21, 22],
            fails,
        }))
    }

    fn answer(&mut self, request: &Request) -> Answer {
        let what = request.what();
        let failure = self.fails.filter(|(at, _)| *at == what).map(|(_, how)| how);
        match failure {
            Some(Failure::Refuses) => {
                return Answer::Json(403, json!({ "message": "403 Forbidden" }));
            }
            Some(Failure::Lost) => return Answer::Silence,
            Some(Failure::DoneInSilence | Failure::DoneTooLate) | None => {}
        }
        let answer = self.act(&what, request);
        match failure {
            Some(Failure::DoneTooLate) => Answer::Raw(504, Vec::new(), Vec::new()),
            Some(_) => Answer::Silence,
            None => answer,
        }
    }

    fn act(&mut self, what: &str, request: &Request) -> Answer {
        let package = |id: &u64| {
            json!({ "id": id, "name": format!("sdk-{id}"), "version": "1.4.0",
                    "package_type": "pypi", "pipeline": { "ref": "v1.4.0", "sha": OLD } })
        };
        match what {
            "GET /projects/7/repository/tags/v1.4.0" => match self.tag {
                Some(commit) => ok(json!({ "name": "v1.4.0", "message": "Notes",
                    "commit": { "id": commit }, "protected": false,
                    "release": { "tag_name": "v1.4.0", "description": "What is new" } })),
                None => not_found(),
            },
            "GET /projects/7/repository/tags" => ok(json!([{ "name": "v1.4.0" }])),
            "GET /projects/7/protected_tags" => ok(json!([])),
            "GET /projects/7/pipelines" if request.asks(&format!("sha={NEW}")) => ok(json!([
                { "id": 90, "status": "running", "ref": "v1.4.0", "sha": NEW }
            ])),
            "GET /projects/7/pipelines" => ok(json!([
                { "id": 80, "status": "success", "ref": "v1.4.0", "sha": OLD }
            ])),
            "GET /projects/7/packages" => {
                let packages: Vec<Value> = self.packages.iter().map(package).collect();
                ok(json!(packages))
            }
            "DELETE /projects/7/repository/tags/v1.4.0" => {
                self.tag = None;
                Answer::Raw(204, Vec::new(), Vec::new())
            }
            "POST /projects/7/repository/tags" => {
                assert_eq!(request.body["ref"], NEW);
                assert_eq!(request.body["message"], "Notes");
                self.tag = Some(NEW);
                Answer::Json(201, json!({ "name": "v1.4.0" }))
            }
            _ if what.starts_with("GET /projects/7/repository/commits/") => {
                ok(json!({ "id": NEW, "title": "Fix the client" }))
            }
            _ => {
                let id = self.packages.iter().copied();
                let id = id
                    .into_iter()
                    .find(|id| what.contains(&format!("/packages/{id}")));
                match id {
                    None => not_found(),
                    Some(_) if what.ends_with("/package_files") => {
                        ok(json!([{ "file_name": "sdk-1.4.0.whl", "size": 9 }]))
                    }
                    Some(id) if what.starts_with("DELETE") => {
                        self.packages.retain(|one| *one != id);
                        Answer::Raw(204, Vec::new(), Vec::new())
                    }
                    Some(id) => ok(package(&id)),
                }
            }
        }
    }
}

fn project() -> Project {
    Project {
        id: PROJECT,
        path: "platform/sdk".into(),
        default_branch: Some("main".into()),
        url: String::new(),
        level: Some(40),
        archived: false,
    }
}

fn wanted() -> Wanted {
    Wanted {
        tag: "v1.4.0".into(),
        commit: NEW.into(),
        packages: None,
    }
}

fn serve(registry: &Arc<Mutex<Registry>>) -> Fake {
    let registry = registry.clone();
    Fake::start(move |request| registry.lock().unwrap().answer(request))
}

async fn replace(client: &Client, begun: Option<Record>) -> (Plan, Replaced, Record) {
    let (project, wanted) = (project(), wanted());
    let plan = client.plan_replacement(&project, Some(3), &wanted, begun);
    let plan = plan.await.unwrap();
    assert_eq!(plan.blocked, None);
    let mut record = plan.record("https://git.example.com", "platform/sdk");
    let saved = Arc::new(Mutex::new(record.clone()));
    let kept = saved.clone();
    let mut save = move |record: &Record| {
        *kept.lock().unwrap() = record.clone();
        Ok(())
    };
    let pause = Duration::from_millis(1);
    let done = client.replace(&project, &plan, &mut record, &mut save, pause);
    let done = done.await;
    let saved = saved.lock().unwrap().clone();
    (plan, done, saved)
}

const PACKAGE: &str = "DELETE /projects/7/packages/22";
const DELETE_TAG: &str = "DELETE /projects/7/repository/tags/v1.4.0";
const CREATE_TAG: &str = "POST /projects/7/repository/tags";

#[tokio::test]
async fn a_version_is_replaced_in_the_safest_order() {
    let registry = Registry::new(None);
    let fake = serve(&registry);
    let (plan, done, record) = replace(&client(&fake), None).await;
    assert_eq!(plan.next_version.as_deref(), Some("v1.4.1"));
    assert_eq!(plan.packages[0].files, ["sdk-1.4.0.whl"]);
    assert_eq!(done.failure, None);
    assert_eq!(done.pipeline.unwrap().id, 90);
    let first = "DELETE /projects/7/packages/21";
    assert_eq!(fake.changes(), [first, PACKAGE, DELETE_TAG, CREATE_TAG]);
    assert!(record.finished);
    assert_eq!(record.release.as_deref(), Some("What is new"));
}

#[tokio::test]
async fn a_refusal_stops_everything_after_it() {
    for (at, done_before, left) in [(PACKAGE, 1, 3), (DELETE_TAG, 2, 2), (CREATE_TAG, 3, 1)] {
        let registry = Registry::new(Some((at, Failure::Refuses)));
        let fake = serve(&registry);
        let (_, done, record) = replace(&client(&fake), None).await;
        assert!(done.failure.is_some(), "{at}");
        assert_eq!(
            (done.done.len(), done.left.len()),
            (done_before, left),
            "{at}"
        );
        assert_eq!(fake.changes().last().map(String::as_str), Some(at));
        assert!(!record.finished);

        // The rest, and nothing twice.
        registry.lock().unwrap().fails = None;
        let before = fake.changes().len();
        let (_, done, record) = replace(&client(&fake), Some(record)).await;
        assert_eq!(done.failure, None, "{at}");
        assert_eq!(fake.changes().len() - before, left, "{at}");
        assert!(record.finished);
        assert_eq!(registry.lock().unwrap().tag, Some(NEW));
    }
}

#[tokio::test]
async fn a_lost_answer_is_looked_up_and_never_sent_again() {
    for at in [PACKAGE, DELETE_TAG, CREATE_TAG] {
        for done_all_the_same in [Failure::DoneInSilence, Failure::DoneTooLate] {
            let fake = serve(&Registry::new(Some((at, done_all_the_same))));
            let (_, done, _) = replace(&client(&fake), None).await;
            assert_eq!(done.failure, None, "{at}");
            assert_eq!(fake.changes().len(), 4, "{at}");
        }

        let fake = serve(&Registry::new(Some((at, Failure::Lost))));
        let (_, done, _) = replace(&client(&fake), None).await;
        assert!(done.failure.is_some(), "{at}");
        assert_eq!(fake.count(at), 1, "{at}");
    }
}

#[tokio::test]
async fn nothing_begins_if_it_cannot_be_written_down() {
    let fake = serve(&Registry::new(None));
    let client = client(&fake);
    let (project, wanted) = (project(), wanted());
    let plan = client.plan_replacement(&project, None, &wanted, None);
    let plan = plan.await.unwrap();
    let mut record = plan.record("", "");
    let mut save = |_: &Record| Err(std::io::Error::other("the disk is full"));
    let done = client.replace(&project, &plan, &mut record, &mut save, Duration::ZERO);
    assert!(done.await.failure.unwrap().contains("nothing was begun"));
    assert_eq!(fake.changes(), [""; 0]);
}

#[tokio::test]
async fn who_may_not_replace_a_version_is_told_before() {
    let blocked = async |mut project: Project, protected: bool, running: bool| {
        let registry = Registry::new(None);
        let fake = Fake::start(move |request| match request.what().as_str() {
            "GET /projects/7/protected_tags" => ok(json!([{ "name": "v*",
                "create_access_levels": [{ "access_level": 60,
                                           "access_level_description": "Release team" }] }])),
            "GET /projects/7/pipelines" if running => ok(json!([
                { "id": 81, "status": "running", "ref": "v1.4.0", "sha": OLD }
            ])),
            "GET /projects/7/repository/tags/v1.4.0" => ok(json!({ "name": "v1.4.0",
                "commit": { "id": OLD }, "protected": protected })),
            _ => registry.lock().unwrap().answer(request),
        });
        project.path = "platform/sdk".into();
        let client = client(&fake);
        let wanted = wanted();
        let plan = client.plan_replacement(&project, Some(3), &wanted, None);
        plan.await.unwrap().blocked.unwrap()
    };
    assert!(blocked(project(), true, false)
        .await
        .contains("Release team"));
    assert!(blocked(project(), false, true)
        .await
        .contains("Pipeline 81"));
    let developer = Project {
        level: Some(30),
        ..project()
    };
    assert!(blocked(developer, false, false)
        .await
        .contains("Maintainer"));
}

#[tokio::test]
async fn a_change_is_sent_once_even_if_the_server_asks_to_wait() {
    let count = Arc::new(AtomicUsize::new(0));
    let counted = count.clone();
    let fake = Fake::start(move |_| {
        counted.fetch_add(1, Ordering::SeqCst);
        Answer::Raw(429, vec![("retry-after", "0".into())], Vec::new())
    });
    let error = client(&fake).retry_job(PROJECT, 5).await.unwrap_err();
    assert_eq!(error.reason(), "rate_limited");
    assert_eq!(count.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn branches_and_tags_are_listed_with_their_commits_and_asked_anew_every_time() {
    let tagged = Arc::new(AtomicBool::new(false));
    let now = tagged.clone();
    let fake = Fake::start(move |request| match request.what().as_str() {
        "GET /projects/7/repository/branches" => ok(json!([
            { "name": "main", "protected": true, "can_push": false,
              "commit": { "id": OLD, "title": "Start", "committed_date": "2031-03-01T08:00:00Z" } },
            { "name": "feature/a", "protected": false, "can_push": true, "commit": { "id": NEW } },
            { "name": "broken" },
        ])),
        "GET /projects/7/repository/tags" if now.load(Ordering::SeqCst) => ok(json!([
            { "name": "v1.5.0", "target": NEW, "commit": { "id": NEW } },
            // A tag with a message of its own: `target` is the tag, `commit` what it names.
            { "name": "v1.4.0", "target": "cccccccccccccccccccccccccccccccccccccccc",
              "commit": { "id": OLD, "title": "Start" }, "protected": true },
        ])),
        "GET /projects/7/repository/tags" => ok(json!([
            { "name": "v1.4.0", "target": "cccccccccccccccccccccccccccccccccccccccc",
              "commit": { "id": OLD, "title": "Start" }, "protected": true },
        ])),
        "GET /projects/7/protected_branches" => ok(json!([
            { "name": "main", "push_access_levels": [{ "access_level": 0,
                                                       "access_level_description": "No one" }] },
            { "name": "release/*", "push_access_levels": [{ "access_level": 40,
                                                            "access_level_description": "Maintainers" }] },
        ])),
        "GET /projects/7/protected_tags" => ok(json!([{ "name": "v*",
            "create_access_levels": [{ "access_level": 40,
                                       "access_level_description": "Maintainers" }] }])),
        _ => not_found(),
    });
    let client = client(&fake);
    let developer = Project {
        level: Some(30),
        ..project()
    };
    let listing = client.listing(&developer, Some(3)).await.unwrap();
    let names: Vec<&str> = (listing.branches.iter())
        .map(|one| one.name.as_str())
        .collect();
    assert_eq!(
        names,
        ["main", "feature/a"],
        "a branch without a commit is no branch"
    );
    let main = &listing.branches[0];
    assert_eq!(
        (main.commit.as_str(), main.title.as_deref()),
        (OLD, Some("Start"))
    );
    let guard = main.protection.as_ref().unwrap();
    assert_eq!(
        (guard.who.as_deref(), guard.allowed),
        (Some("No one"), Some(false))
    );
    assert_eq!(listing.branches[1].protection, None);
    // The commit a tag names, not the tag itself.
    assert_eq!(listing.tags[0].commit, OLD);
    let guard = listing.tags[0].protection.as_ref().unwrap();
    assert_eq!(
        (guard.who.as_deref(), guard.allowed),
        (Some("Maintainers"), Some(false))
    );
    // A rule with a wildcard holds for a name that is not on the server yet.
    let new_tag = listing.tag_protection("v2.0.0").unwrap();
    assert_eq!(new_tag.allowed, Some(false));
    assert_eq!(listing.tag_protection("nightly"), None);
    let new_branch = listing.branch_protection("release/2").unwrap();
    assert_eq!(
        (new_branch.who.as_deref(), new_branch.allowed),
        (Some("Maintainers"), None)
    );
    assert_eq!(listing.branch_protection("feature/b"), None);
    assert!(!listing.more_branches && !listing.more_tags);

    // A tag pushed a moment ago shows at once: no answer from before is taken for it.
    tagged.store(true, Ordering::SeqCst);
    let listing = client.listing(&developer, Some(3)).await.unwrap();
    let names: Vec<&str> = listing.tags.iter().map(|one| one.name.as_str()).collect();
    assert_eq!(names, ["v1.5.0", "v1.4.0"]);
    assert_eq!(fake.count("GET /projects/7/repository/tags"), 2);
    assert_eq!(fake.changes(), [""; 0]);
}

#[tokio::test]
async fn rules_nobody_shows_do_not_hide_the_list_and_refuse_nothing() {
    let fake = Fake::start(|request| match request.what().as_str() {
        "GET /projects/7/repository/branches" => ok(json!([
            { "name": "main", "protected": true, "commit": { "id": OLD } },
        ])),
        "GET /projects/7/repository/tags" => ok(json!([
            { "name": "v1.4.0", "target": OLD, "protected": true },
        ])),
        "GET /projects/7/protected_branches" | "GET /projects/7/protected_tags" => {
            Answer::Json(403, json!({ "message": "403 Forbidden" }))
        }
        _ => not_found(),
    });
    let listing = client(&fake).listing(&project(), None).await.unwrap();
    let main = listing.branches[0].protection.as_ref().unwrap();
    assert_eq!((main.who.as_deref(), main.allowed), (None, None));
    let tag = &listing.tags[0];
    assert_eq!(
        tag.commit, OLD,
        "without the commit, what the tag points at"
    );
    let guard = tag.protection.as_ref().unwrap();
    assert_eq!((guard.who.as_deref(), guard.allowed), (None, None));
    assert_eq!(listing.tag_protection("v2.0.0"), None);

    // A server that cannot list the branches is an error, never an empty list.
    let fake = Fake::start(|_| Answer::Json(500, json!({ "message": "500" })));
    let error = client(&fake).listing(&project(), None).await.unwrap_err();
    assert_ne!(error.reason(), "");
}
