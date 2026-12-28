//! Looking at a repository starts nothing it names, and odd repositories are no trouble.

mod support;

use codevello_git::{Desk, Origin};
use serde_json::json;
use std::fs;
use std::path::Path;
use support::World;

#[tokio::test]
async fn looking_runs_nothing_the_repository_names() {
    let world = World::with_stages(&["dev"]);
    let me = &world.me;
    let trace = world.dir.path().join("trace");
    let evil = format!(
        "echo ran >> '{}'; cat",
        trace.display().to_string().replace('\\', "/")
    );
    me.git(&["switch", "-q", "-c", "feature/x"]);
    me.commit(
        ".gitattributes",
        "*.txt filter=evil diff=evil merge=evil\n",
        "Attributes",
    );
    me.commit("base.txt", "one\ntwo\nthree\nfour\nfive\nsix\n", "Six");
    world.colleague_pushes("dev", "base.txt", "zero\none\ntwo\nthree\nfour\nfive\n");
    me.git(&["fetch", "-q"]);
    for name in [
        "post-index-change",
        "post-checkout",
        "pre-push",
        "reference-transaction",
        "fsmonitor-watchman",
    ] {
        me.hook(name, &evil);
    }
    for (key, value) in [
        ("core.fsmonitor", evil.as_str()),
        ("core.sshCommand", &evil),
        ("core.pager", &evil),
        ("core.editor", &evil),
        ("core.askPass", &evil),
        ("credential.helper", &evil),
        ("filter.evil.clean", &evil),
        ("filter.evil.smudge", &evil),
        ("filter.evil.process", &evil),
        ("filter.evil.required", "true"),
        ("diff.external", &evil),
        ("diff.evil.textconv", &evil),
        ("diff.evil.command", &evil),
        ("merge.evil.driver", &evil),
        ("gpg.program", &evil),
        ("log.showSignature", "true"),
        ("alias.status", &format!("!{evil}")),
        ("alias.rev-list", &format!("!{evil}")),
    ] {
        me.git(&["config", key, value]);
    }
    // Same length and a new time: Git has to read the file, and would filter it.
    me.write("base.txt", "one\ntwo\nthree\nfour\nfive\nSIX\n");
    let _ = fs::remove_file(&trace);

    let desk = world.desk().await;
    let status = desk.status().await.unwrap();
    assert_eq!(status.changes.unstaged, 1);
    assert_eq!(status.stages.len(), 2);
    desk.branches().await.unwrap();
    desk.strategy().await.unwrap();
    for (kind, request) in [
        ("fetch", json!({})),
        ("newBranch", json!({ "text": "y" })),
        ("switchBranch", json!({ "name": "main" })),
        ("updateBranch", json!({ "how": "merge" })),
        ("push", json!({})),
        ("openMergeRequest", json!({ "to": "dev" })),
        ("newTag", json!({ "name": "1.0.0" })),
    ] {
        world.prepare(kind, request).await.unwrap();
    }
    assert!(!trace.exists(), "{}", fs::read_to_string(&trace).unwrap());

    // The trap works: plain Git runs into it.
    let _ = me.try_git(&["status"]);
    assert!(trace.exists());
}

#[tokio::test]
async fn looking_leaves_no_trace() {
    let world = World::with_stages(&["dev"]);
    let me = &world.me;
    me.git(&["switch", "-q", "-c", "x"]);
    me.commit("base.txt", "mine\n", "Mine");
    world.colleague_pushes("dev", "other.txt", "theirs\n");
    me.git(&["fetch", "-q"]);
    let objects = || me.git(&["count-objects", "-v"]);
    let (state, before) = (me.state(), objects());
    world.status().await;
    world
        .prepare("updateBranch", json!({ "how": "rebase" }))
        .await
        .unwrap();
    assert_eq!((me.state(), objects()), (state, before));
}

#[tokio::test]
async fn names_that_are_options_are_refused() {
    let world = World::new();
    let state = world.me.state();
    for name in ["--force", "-D", "a..b", "a b", "../x", "x:y", "HEAD", ""] {
        for (kind, request) in [
            ("switchBranch", json!({ "name": name })),
            ("deleteBranch", json!({ "name": name })),
            ("openMergeRequest", json!({ "to": name })),
            (
                "newBranch",
                json!({ "text": "x", "template": format!("{name}{{text}}"), "from": "--all" }),
            ),
        ] {
            assert!(
                world.prepare(kind, request).await.is_err(),
                "{kind} {name:?}"
            );
        }
    }
    for name in ["--force", "-d", "a b", "x:y"] {
        world.blocked("newTag", json!({ "name": name })).await;
        assert!(world
            .prepare("newTag", json!({ "name": "1", "on": name }))
            .await
            .is_err());
    }
    assert_eq!(world.me.state(), state);
}

#[tokio::test]
async fn a_shared_file_is_checked_before_it_counts() {
    let world = World::new();
    let write = |strategy: serde_json::Value| {
        let file = json!({ "strategy": strategy }).to_string();
        world.me.write(".codevello/repository.json", &file);
    };
    write(json!({ "kind": "trunk", "name": "Shared", "stages": ["main"], "startFrom": "main" }));
    let answer = world.desk().await.strategy().await.unwrap();
    assert_eq!(
        (answer.origin, answer.strategy.name.as_str()),
        (Origin::Shared, "Shared")
    );

    // The user's own word is nearer.
    world.choose(&["main"], "main").await;
    let answer = world.desk().await.strategy().await.unwrap();
    assert_eq!(
        (answer.origin, answer.strategy.name.as_str()),
        (Origin::Private, "Ours")
    );
    let forget = json!({ "strategy": null, "origin": "private" });
    world.run("saveStrategy", forget).await.unwrap();

    write(json!({ "kind": "trunk", "name": "Bad", "stages": ["--force"], "startFrom": "main" }));
    let answer = world.desk().await.strategy().await.unwrap();
    assert_eq!(answer.origin, Origin::Guessed);
    assert!(
        answer.evidence[0].contains("is not used"),
        "{:?}",
        answer.evidence
    );

    world
        .me
        .write(".codevello/repository.json", &"x".repeat(2 * 1024 * 1024));
    let answer = world.desk().await.strategy().await.unwrap();
    assert!(
        answer.evidence[0].contains("too large"),
        "{:?}",
        answer.evidence
    );
}

#[tokio::test]
async fn a_shared_file_cannot_make_the_main_branch_replaceable() {
    let world = World::new();
    let strategy =
        json!({ "kind": "trunk", "name": "x", "stages": ["other"], "startFrom": "other" });
    let file = json!({ "strategy": strategy }).to_string();
    world.me.write(".codevello/repository.json", &file);
    world.me.git(&["commit", "-q", "--amend", "-m", "Again"]);
    let why = world.blocked("push", json!({ "force": true })).await;
    assert!(why.contains("never replaced"), "{why}");
}

#[tokio::test]
async fn sharing_a_strategy_is_refused_for_now() {
    let world = World::new();
    let strategy = json!({ "kind": "trunk", "name": "x", "stages": ["main"], "startFrom": "main" });
    let why = world
        .blocked(
            "saveStrategy",
            json!({ "strategy": strategy, "origin": "shared" }),
        )
        .await;
    assert!(why.contains(".codevello/repository.json"), "{why}");
}

#[tokio::test]
async fn odd_checkouts_are_read() {
    let world = World::with_stages(&["dev"]);
    let root = world.dir.path();
    let store = world.store();
    let status = |folder: &Path| {
        let (folder, store) = (folder.to_owned(), store.clone());
        async move {
            Desk::open(&folder, &store)
                .await
                .unwrap()
                .status()
                .await
                .unwrap()
        }
    };

    // Before the first commit.
    world.me.git(&["init", "-q", "../empty"]);
    let empty = status(&root.join("empty")).await;
    assert_eq!((empty.branch.as_deref(), empty.head), (Some("main"), None));
    let desk = Desk::open(&root.join("empty"), &store).await.unwrap();
    desk.strategy().await.unwrap();
    assert!(desk.branches().await.unwrap().is_empty());
    assert!(desk
        .prepare("newBranch", json!({ "text": "x" }))
        .await
        .is_err());

    // A commit and no branch.
    world.me.git(&["switch", "-q", "--detach"]);
    let detached = status(&world.me.0).await;
    assert!(detached.branch.is_none() && detached.head.is_some());
    assert_eq!(detached.next[0].action["from"], "HEAD");

    // A second worktree, seen from a folder inside.
    world
        .me
        .git(&["worktree", "add", "-q", "-b", "side", "../side"]);
    fs::create_dir(root.join("side/deep")).unwrap();
    world.me.git(&[
        "-C",
        "../side",
        "commit",
        "-q",
        "--allow-empty",
        "-m",
        "Side",
    ]);
    let side = status(&root.join("side/deep")).await;
    assert_eq!(side.branch.as_deref(), Some("side"));
    assert_eq!(side.base.unwrap().ahead, 1);

    // Only the last commit.
    world.colleague_pushes("main", "a.txt", "a\n");
    let address = format!(
        "file://{}/server.git",
        root.display().to_string().replace('\\', "/")
    );
    let address = if cfg!(windows) {
        address.replace("file://", "file:///")
    } else {
        address
    };
    world
        .me
        .git(&["clone", "-q", "--depth", "1", &address, "../shallow"]);
    let shallow = status(&root.join("shallow")).await;
    assert_eq!(shallow.upstream.unwrap().behind, 0);

    let nowhere = Desk::open(root, &store).await.err().unwrap();
    assert_eq!(nowhere.reason(), "no_repository");
    let inside = Desk::open(&world.server.0, &store).await.err().unwrap();
    assert_eq!(inside.reason(), "no_repository");
}
