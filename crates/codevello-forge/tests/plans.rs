//! Plans of Terraform on a small GitLab on this machine.
#![allow(
    clippy::unwrap_used,
    reason = "a failed setup step should fail the test"
)]

#[expect(dead_code, reason = "the other tests need more of it")]
mod support;

use codevello_core::SecretRedactor;
use codevello_forge::{Address, Client, ForgeError, PlanAnswer, PlansOf};
use serde_json::{json, Value};
use support::{not_found, ok, token, Answer, Fake, Request};

const SECRET: &str = "invented-secret-0123";
const LOG: &str = "Terraform will perform the following actions:\n\n  # azurerm_subnet.a will be updated in-place\n  ~ resource \"azurerm_subnet\" \"a\" {\n      ~ name = \"invented-secret-0123\" -> \"b\"\n    }\n\nPlan: 0 to add, 1 to change, 0 to destroy.\n";

fn plan() -> Value {
    json!({ "format_version": "1.2", "variables": { "password": { "value": SECRET } }, "resource_changes": [{
        "address": "azurerm_mssql_database.orders", "mode": "managed", "type": "azurerm_mssql_database",
        "change": { "actions": ["delete"], "before": { "admin": SECRET }, "after": null }
    }] })
}

fn job(id: u64, name: &str, files: &[&str]) -> Value {
    let files: Vec<Value> = files
        .iter()
        .map(|kind| json!({ "file_type": kind }))
        .collect();
    json!({ "id": id, "name": name, "stage": "test", "status": "success", "artifacts": files,
            "web_url": format!("https://git.example.com/shop/infra/-/jobs/{id}") })
}

fn text(body: &str) -> Answer {
    Answer::Raw(200, vec![], body.as_bytes().to_vec())
}

/// A pipeline with one job of every kind.
fn answer(request: &Request) -> Answer {
    let below = "https://git.example.com/shop/child/-/pipelines/2";
    match request.what().trim_start_matches("GET /projects/") {
        "7/merge_requests/3" => ok(json!({ "head_pipeline": { "id": 1, "project_id": 7 } })),
        "7/merge_requests/4" => ok(json!({ "head_pipeline": null })),
        "7/pipelines/1/jobs" => ok(json!([
            job(10, "plan:prod", &["archive", "trace"]),
            job(11, "plan:dev", &["trace"]),
            job(12, "tofu", &["archive", "terraform"]),
            job(13, "plan:qa", &["terraform"]),
            job(14, "unit", &["archive"]),
        ])),
        "7/pipelines/1/trigger_jobs" => ok(
            json!([{ "id": 20, "name": "child", "downstream_pipeline": { "id": 2, "web_url": below } }]),
        ),
        "shop%2Fchild" => ok(json!({ "id": 8, "path_with_namespace": "shop/child" })),
        "8/pipelines/2/jobs" => ok(json!([job(30, "plan", &[])])),
        "8/pipelines/2/trigger_jobs" => ok(json!([])),
        "7/jobs/10/artifacts/tree" => ok(json!([
            { "type": "file", "path": "infra/plan.json", "size": 100 },
            { "type": "file", "path": "infra/package.json", "size": 100 },
        ])),
        "7/jobs/10/artifacts/infra/plan.json" => ok(plan()),
        "7/jobs/12/artifacts/plan.json" => ok(json!({ "create": 2, "update": 0, "delete": 1 })),
        "7/jobs/11/trace" | "8/jobs/30/trace" => text(LOG),
        "7/jobs/12/trace" | "7/jobs/13/trace" => text("$ make\nok\n"),
        _ => not_found(),
    }
}

async fn plans(fake: &Fake, of: PlansOf) -> Result<PlanAnswer, ForgeError> {
    let address = Address::parse(&fake.url()).unwrap();
    let client = Client::new(address, &token(), SecretRedactor::new()).unwrap();
    client.plans(7, of).await
}

#[tokio::test]
async fn the_plans_of_a_pipeline_come_from_the_best_source_there_is() {
    let fake = Fake::start(answer);
    for of in [PlansOf::Pipeline(1), PlansOf::MergeRequest(3)] {
        let answer = plans(&fake, of).await.unwrap();
        let shown = json!(answer);
        assert!(!shown.to_string().contains(SECRET));
        let plans = shown["plans"].as_array().unwrap();
        let seen: Vec<_> = plans
            .iter()
            .map(|one| {
                (
                    one["job"]["id"].as_u64().unwrap(),
                    one["source"].as_str().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            seen,
            [(10, "json"), (12, "counts"), (11, "log"), (30, "log")]
        );
        assert_eq!(
            plans[0]["environment"],
            json!({ "name": "prod", "production": true })
        );
        assert_eq!(plans[0]["dangers"], 1);
        assert_eq!(plans[0]["changes"][0]["type"], "azurerm_mssql_database");
        assert_eq!(plans[0]["id"], "10:1");
        assert_eq!(
            (&plans[1]["counts"]["create"], &plans[1]["complete"]),
            (&json!(2), &json!(false))
        );
        assert_eq!(plans[2]["changes"][0]["attributes"][0]["name"], "name");
        assert_eq!(plans[2]["complete"], true);
        assert_eq!(plans[3]["project"], "shop/child");
        assert!(
            answer.notes.iter().any(|note| note.contains("plan:qa")),
            "{:?}",
            answer.notes
        );
        assert_eq!(answer.pipeline, Some(1));
    }
    let asked = |path: &str| fake.requests().iter().any(|one| one.target.contains(path));
    assert!(!asked("package.json") && !asked("jobs/14"));
    let missing = plans(&fake, PlansOf::MergeRequest(4)).await.unwrap_err();
    assert_eq!(missing.reason(), "not_found");
}

#[tokio::test]
async fn one_job_can_be_asked_for_whatever_it_is_called() {
    let fake = Fake::start(|request| match request.what().as_str() {
        "GET /projects/7/jobs/14" => {
            let mut one = job(14, "unit", &[]);
            one["pipeline"] = json!({ "id": 1 });
            ok(one)
        }
        "GET /projects/7/jobs/14/trace" => text(LOG),
        _ => not_found(),
    });
    let answer = plans(&fake, PlansOf::Job(14)).await.unwrap();
    assert_eq!((answer.pipeline, answer.plans.len()), (Some(1), 1));
}

#[tokio::test]
async fn a_token_does_not_go_where_the_files_are() {
    let bucket = Fake::start(|_| ok(plan()));
    let elsewhere = format!(
        "{}/plan.json",
        bucket.url().replace("127.0.0.1", "localhost")
    );
    let fake = Fake::start(move |request| match request.what().as_str() {
        "GET /projects/7/jobs/10" => ok(job(10, "plan", &["archive"])),
        "GET /projects/7/jobs/10/artifacts/plan.json" => {
            Answer::Raw(302, vec![("location", elsewhere.clone())], Vec::new())
        }
        _ => not_found(),
    });
    let answer = plans(&fake, PlansOf::Job(10)).await.unwrap();
    assert_eq!(answer.plans.len(), 1);
    assert!(!bucket.requests()[0].headers.contains_key("private-token"));
}

#[tokio::test]
async fn a_token_that_is_not_accepted_is_an_error_and_no_empty_answer() {
    let fake = Fake::start(|request| match request.what().as_str() {
        "GET /projects/7/jobs/10" => ok(job(10, "plan", &["archive"])),
        _ => Answer::Json(401, json!({})),
    });
    let error = plans(&fake, PlansOf::Job(10)).await.unwrap_err();
    assert_eq!(error.reason(), "signed_out");
}
