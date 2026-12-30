//! Where one stands, and how a repository works.

#![allow(
    clippy::unwrap_used,
    reason = "a failed setup step should fail the test"
)]

mod support;

use codevello_git::{Conflicts, Desk, Kind, State, Status, Underway, VersionSource};
use serde_json::json;
use support::World;

fn stages(status: &Status) -> Vec<(&str, State, usize)> {
    let stages = status.stages.iter();
    stages
        .map(|stage| (stage.branch.as_str(), stage.state, stage.missing))
        .collect()
}

fn hints(status: &Status) -> Vec<&str> {
    let next = status.next.iter();
    next.map(|step| step.action["kind"].as_str().unwrap_or_default())
        .collect()
}

#[tokio::test]
async fn the_position_is_told() {
    let world = World::new();
    let me = &world.me;
    me.git(&["switch", "-q", "-c", "feature/a"]);
    me.commit("base.txt", "ONE\ntwo\nthree\nfour\nfive\n", "Mine");
    world.colleague_pushes("main", "base.txt", "1\ntwo\nthree\nfour\nfive\n");
    me.git(&["fetch", "-q"]);
    me.write("new.txt", "");
    me.write("staged.txt", "");
    me.git(&["add", "staged.txt"]);

    let status = world.status().await;
    assert_eq!(status.branch.as_deref(), Some("feature/a"));
    assert_eq!(status.default_branch.as_deref(), Some("main"));
    let base = status.base.as_ref().unwrap();
    assert_eq!(
        (base.name.as_str(), base.ahead, base.behind),
        ("main", 1, 1)
    );
    // Older versions of Git cannot tell.
    assert_ne!(base.conflicts, Conflicts::None);
    assert_eq!((status.changes.staged, status.changes.untracked), (1, 1));
    assert!(status.last_fetch.is_some());
    assert_eq!(hints(&status), ["git.updateBranch", "git.push"]);
    assert_eq!(status.next[0].action["how"], "rebase");

    let json = serde_json::to_value(&status).unwrap();
    assert_eq!(json["stages"][0]["state"], "missing");
    assert!(json.get("upstream").is_none() && json.get("underway").is_none());
}

#[tokio::test]
async fn a_branch_is_found_in_its_stages_however_it_got_there() {
    let world = World::with_stages(&["dev", "test"]);
    let me = &world.me;
    me.git(&["switch", "-q", "-c", "feature/a"]);
    me.commit("a.txt", "a\n", "A");
    me.commit("b.txt", "b\n", "B");
    me.git(&["push", "-q", "-u", "origin", "feature/a"]);
    assert_eq!(
        stages(&world.status().await),
        [
            ("dev", State::Missing, 2),
            ("test", State::Missing, 2),
            ("main", State::Missing, 2)
        ]
    );

    // Merged as it is into dev, squashed into test, where the same files then changed.
    let colleague = &world.colleague;
    colleague.git(&["fetch", "-q"]);
    colleague.git(&["switch", "-q", "dev"]);
    colleague.git(&["merge", "-q", "--no-ff", "origin/feature/a"]);
    colleague.git(&["switch", "-q", "test"]);
    colleague.git(&["merge", "-q", "--squash", "origin/feature/a"]);
    colleague.git(&["commit", "-q", "-m", "Squashed"]);
    colleague.commit("a.txt", "changed\n", "Later");
    colleague.git(&["push", "-q", "origin", "dev", "test"]);
    me.git(&["fetch", "-q"]);
    let status = world.status().await;
    assert_eq!(
        stages(&status),
        [
            ("dev", State::Arrived, 0),
            ("test", State::Arrived, 0),
            ("main", State::Missing, 2)
        ]
    );
    let request = status
        .next
        .iter()
        .find(|one| one.action["kind"] == "git.openMergeRequest");
    assert_eq!(request.unwrap().action["to"], "main");

    // One of the two commits was picked.
    colleague.git(&["switch", "-q", "main"]);
    colleague.git(&["cherry-pick", "origin/feature/a"]);
    colleague.git(&["push", "-q", "origin", "main"]);
    me.git(&["fetch", "-q"]);
    assert_eq!(stages(&world.status().await)[2], ("main", State::Partly, 1));
}

#[tokio::test]
async fn work_on_the_main_branch_is_led_to_a_branch() {
    let world = World::new();
    world.me.write("base.txt", "changed\n");
    let status = world.status().await;
    assert_eq!(status.next[0].action["kind"], "git.newBranch");
    assert!(status.base.is_none(), "main is the last stage");
    world.me.git(&["commit", "-q", "-am", "Oops"]);
    let status = world.status().await;
    assert_eq!(status.next[0].action["from"], "HEAD");
}

#[tokio::test]
async fn an_unfinished_merge_comes_first() {
    let world = World::new();
    let me = &world.me;
    me.git(&["switch", "-q", "-c", "x"]);
    me.commit("base.txt", "mine\n", "Mine");
    me.git(&["switch", "-q", "main"]);
    me.commit("base.txt", "theirs\n", "Theirs");
    assert!(me.try_git(&["merge", "x"]).is_err());
    let status = world.status().await;
    assert_eq!(status.underway, Some(Underway::Merge));
    assert_eq!(status.changes.conflicted, 1);
    assert_eq!(hints(&status), ["git.abort"]);
}

#[tokio::test]
async fn branches_are_listed_once() {
    let world = World::new();
    let me = &world.me;
    me.git(&["switch", "-q", "-c", "here"]);
    me.commit("a.txt", "a\n", "A");
    world.colleague_pushes("there", "b.txt", "b\n");
    me.git(&["fetch", "-q"]);
    let branches = world.desk().await.branches().await.unwrap();
    let find = |name: &str| branches.iter().find(|one| one.name == name).unwrap();
    assert_eq!(branches.len(), 3);
    let (here, there, main) = (find("here"), find("there"), find("main"));
    assert!(here.current && here.local && !here.remote && !here.merged);
    assert!(!there.local && there.remote && there.ahead == 1);
    assert!(main.local && main.remote && main.merged);
    assert_eq!(here.author.as_deref(), Some("Jo Doe"));
    // What "1 ahead" is counted against is said with it.
    assert_eq!(there.against.as_deref(), Some("main"));
    assert_eq!((here.ahead, here.against.as_deref()), (1, Some("main")));
}

#[tokio::test]
async fn stages_are_concluded_from_merges() {
    let world = World::with_stages(&["dev", "test"]);
    let colleague = &world.colleague;
    for round in 0..3 {
        colleague.git(&["switch", "-q", "dev"]);
        colleague.commit("a.txt", &format!("{round}\n"), "Work");
        colleague.git(&["switch", "-q", "test"]);
        colleague.git(&["merge", "-q", "--no-ff", "dev"]);
        colleague.git(&["switch", "-q", "main"]);
        colleague.git(&[
            "merge",
            "-q",
            "--no-ff",
            "-m",
            "Merge branch 'test' into 'main'",
            "test",
        ]);
        colleague.git(&["tag", &format!("v1.{round}.0")]);
    }
    colleague.git(&["push", "-q", "--tags", "origin", "dev", "test", "main"]);
    world.me.git(&["fetch", "-q"]);
    let answer = world.desk().await.strategy().await.unwrap();
    let found = &answer.detected;
    assert_eq!(
        (found.kind, found.stages.join(" ")),
        (Kind::Stages, "dev test main".into())
    );
    assert_eq!(found.start_from, "dev");
    assert_eq!(found.versions.from, VersionSource::Tags);
    assert_eq!(found.versions.branch.as_deref(), Some("main"));
    assert_eq!(found.versions.pattern.as_deref(), Some("v{version}"));
    let evidence = answer.evidence.join("\n");
    assert!(
        evidence.contains("3 of the last 3 merges into main came from test."),
        "{evidence}"
    );
    assert!(answer.presets.iter().all(|preset| preset.check().is_ok()));
}

#[tokio::test]
async fn no_strategy_is_invented() {
    let world = World::new();
    world.colleague_pushes("main", "a.txt", "a\n");
    world.me.git(&["fetch", "-q"]);
    let answer = world.desk().await.strategy().await.unwrap();
    assert_eq!(answer.detected.kind, Kind::Custom);
    assert_eq!(answer.detected.stages, ["main"]);
    assert!(answer.evidence.join(" ").contains("No fixed way shows"));

    world.me.git(&["init", "-q", "../new"]);
    let new = world.dir.path().join("new");
    let answer = Desk::open(&new, &world.store())
        .await
        .unwrap()
        .strategy()
        .await
        .unwrap();
    assert_eq!(answer.detected.kind, Kind::Custom);
}

#[tokio::test]
async fn a_choice_holds_for_all_worktrees_and_leaves_others_alone() {
    let world = World::new();
    let file = world.dir.path().join("config/strategies.json");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(
        &file,
        r#"{"repositories":{"/other":{"name":"x"}},"later":1}"#,
    )
    .unwrap();
    world.choose(&["dev", "main"], "main").await;
    world
        .me
        .git(&["worktree", "add", "-q", "-b", "side", "../side"]);
    let side = Desk::open(&world.dir.path().join("side"), &world.store())
        .await
        .unwrap();
    assert_eq!(side.strategy().await.unwrap().strategy.name, "Ours");
    let saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(
        (&saved["later"], &saved["repositories"]["/other"]["name"]),
        (&json!(1), &json!("x"))
    );

    // A file with a mistake in it is still the user's.
    std::fs::write(&file, "{ not yet").unwrap();
    let strategy = json!({ "kind": "trunk", "name": "x", "stages": ["main"], "startFrom": "main" });
    let request = json!({ "strategy": strategy, "origin": "private" });
    assert!(world.run("saveStrategy", request).await.is_err());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "{ not yet");
}
