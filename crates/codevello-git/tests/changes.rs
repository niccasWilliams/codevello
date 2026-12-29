//! Changes, and above all: that nobody's commits or uncommitted work are ever lost.

mod support;

use codevello_git::{Care, GitError};
use serde_json::json;
use support::World;

fn is_changed<T: std::fmt::Debug>(result: Result<T, GitError>) {
    match result {
        Err(GitError::Changed(_)) => {}
        other => panic!("not refused as changed: {other:?}"),
    }
}

/// The name a text gives in back quotes that starts with `start`.
fn named(text: &str, start: &str) -> String {
    let found = text.split('`').find(|part| part.starts_with(start));
    found
        .unwrap_or_else(|| panic!("no {start} in {text}"))
        .to_owned()
}

#[tokio::test]
async fn a_new_branch_starts_from_what_the_server_has_now() {
    let world = World::new();
    let me = &world.me;
    let old = me.head();
    let plan = world
        .look(
            "newBranch",
            json!({ "template": "feature/{user}/{text}", "text": "Fix ABC-1 now" }),
        )
        .await;
    let newest = world.colleague_pushes("main", "a.txt", "a\n");
    me.write("base.txt", "one\ntwo\nthree\nfour\nmine\n");
    me.write("notes.txt", "mine\n");
    plan.run().await.unwrap();
    assert_eq!(me.branch(), "feature/jo.doe/fix-ABC-1-now");
    assert_eq!(me.head(), newest);
    assert_eq!(me.at("main"), old, "the own main is not touched");
    assert_eq!(me.read("base.txt"), "one\ntwo\nthree\nfour\nmine\n");
    assert_eq!(me.read("notes.txt"), "mine\n");
    // It must not follow main, or a push would go there.
    assert!(me.try_git(&["rev-parse", "@{upstream}"]).is_err());
}

#[tokio::test]
async fn a_new_branch_never_replaces_uncommitted_work() {
    let world = World::new();
    let me = &world.me;
    me.write("base.txt", "mine\n");
    me.write("later.txt", "mine too\n");
    let request = json!({ "text": "x" });
    let plan = world.look("newBranch", request.clone()).await;
    world.colleague_pushes("main", "base.txt", "theirs\n");
    world.colleague_pushes("main", "later.txt", "theirs\n");
    let state = me.state();
    is_changed(plan.run().await);
    assert_eq!(me.state(), state);
    // Known now, so the preview explains it.
    let why = world.blocked("newBranch", request).await;
    assert!(why.contains("later.txt"), "{why}");

    // Put aside, both come back.
    world
        .run("newBranch", json!({ "text": "x", "takeChanges": false }))
        .await
        .unwrap();
    assert_eq!(me.read("base.txt"), "theirs\n");
    me.git(&["switch", "-q", "main"]);
    me.git(&["stash", "pop", "--index"]);
    assert_eq!(
        (me.read("base.txt"), me.read("later.txt")),
        ("mine\n".into(), "mine too\n".into())
    );
}

#[tokio::test]
async fn an_ignored_file_is_not_replaced_without_a_word() {
    let world = World::new();
    let me = &world.me;
    me.write(".git/info/exclude", "secret.env\n");
    me.write("secret.env", "mine\n");
    world.colleague_pushes("main", "secret.env", "theirs\n");
    me.git(&["fetch", "-q"]);
    for (kind, request) in [
        ("newBranch", json!({ "text": "x" })),
        ("newBranch", json!({ "text": "x", "takeChanges": false })),
        ("updateBranch", json!({})),
        ("takeRemote", json!({})),
    ] {
        let why = world.blocked(kind, request).await;
        assert!(why.contains("secret.env"), "{kind}: {why}");
    }
    me.git(&["branch", "-q", "other", "origin/main"]);
    let why = world
        .blocked("switchBranch", json!({ "name": "other" }))
        .await;
    assert!(why.contains("secret.env"), "{why}");
    assert_eq!(me.read("secret.env"), "mine\n");
}

#[tokio::test]
async fn a_rebase_does_not_delete_a_file_that_is_no_longer_tracked() {
    let world = World::new();
    world.colleague_pushes("main", "local.env", "template\n");
    let me = &world.me;
    me.git(&["pull", "-q"]);
    me.git(&["switch", "-q", "-c", "x"]);
    me.git(&["rm", "-q", "--cached", "local.env"]);
    me.commit(".gitignore", "local.env\n", "Track no settings");
    me.write("local.env", "my key\n");
    world.colleague_pushes("main", "a.txt", "a\n");
    me.git(&["fetch", "-q"]);
    let why = world
        .blocked("updateBranch", json!({ "how": "rebase" }))
        .await;
    assert!(why.contains("local.env"), "{why}");
    let merge = json!({ "how": "merge" });
    world.run("updateBranch", merge).await.unwrap();
    assert_eq!(me.read("local.env"), "my key\n");
}

#[tokio::test]
async fn a_name_somebody_took_meanwhile_is_left_to_them() {
    let world = World::new();
    let plan = world
        .look("newBranch", json!({ "template": "{text}", "text": "x" }))
        .await;
    let theirs = world.colleague_pushes("x", "a.txt", "a\n");
    is_changed(plan.run().await);
    assert_eq!(world.me.branch(), "main");
    assert_eq!(world.server.at("refs/heads/x"), theirs);

    // The same for a branch that is pushed for the first time.
    world.me.git(&["switch", "-q", "-c", "y"]);
    world.me.commit("b.txt", "b\n", "B");
    let plan = world.look("push", json!({})).await;
    // Theirs is behind mine, so a plain push would move it.
    world
        .colleague
        .git(&["push", "-q", "origin", "origin/main:refs/heads/y"]);
    let theirs = world.server.at("refs/heads/y");
    is_changed(plan.run().await);
    assert_eq!(world.server.at("refs/heads/y"), theirs);
}

#[tokio::test]
async fn commits_left_behind_are_mentioned() {
    let world = World::new();
    let mine = world.me.commit("a.txt", "a\n", "Mine");
    let plan = world.look("newBranch", json!({ "text": "x" })).await;
    assert!(plan.preview.warnings[0].contains("1 commit on your `main`"));
    world
        .run("newBranch", json!({ "text": "x", "from": "HEAD" }))
        .await
        .unwrap();
    assert_eq!(world.me.head(), mine);
}

#[tokio::test]
async fn commits_of_no_branch_are_not_left_behind() {
    let world = World::new();
    let me = &world.me;
    me.git(&["switch", "-q", "--detach"]);
    let mine = me.commit("a.txt", "a\n", "Mine");
    let why = world.blocked("newBranch", json!({ "text": "x" })).await;
    assert!(why.contains("1 commit"), "{why}");
    let here = json!({ "text": "x", "from": "HEAD" });
    world.run("newBranch", here).await.unwrap();
    assert_eq!(me.head(), mine);
}

#[tokio::test]
async fn what_was_settled_in_a_commit_is_kept_when_a_rebase_is_given_up() {
    let world = World::new();
    let me = &world.me;
    me.git(&["switch", "-q", "-c", "x"]);
    let before = me.commit("base.txt", "mine\n", "Mine");
    world.colleague_pushes("main", "base.txt", "theirs\n");
    me.git(&["fetch", "-q"]);
    let rebase = json!({ "how": "rebase" });
    world.run("updateBranch", rebase).await.unwrap();
    me.commit("base.txt", "settled with care\n", "Settle");

    let done = world.run("abort", json!({})).await.unwrap();
    assert_eq!(me.head(), before);
    let kept = named(&done.text, "refs/codevello/");
    let settled = me.git(&["show", &format!("{kept}:base.txt")]);
    assert_eq!(settled, "settled with care");
}

#[tokio::test]
async fn a_branch_is_updated_and_can_be_put_back() {
    for how in ["merge", "rebase"] {
        let world = World::new();
        let me = &world.me;
        me.git(&["switch", "-q", "-c", "x"]);
        let before = me.commit("mine.txt", "mine\n", "Mine");
        let theirs = world.colleague_pushes("main", "theirs.txt", "theirs\n");
        me.write("open.txt", "not committed\n");
        let plan = world.look("updateBranch", json!({ "how": how })).await;
        let undo = plan.preview.undo.clone().unwrap();
        assert!(undo.contains(&before), "{undo}");
        plan.run().await.unwrap();
        me.git(&["merge-base", "--is-ancestor", &theirs, "HEAD"]);
        assert!(me.has("mine.txt") && me.has("theirs.txt") && me.has("open.txt"));
        me.git(&["reset", "-q", "--keep", &before]);
        assert!(me.has("mine.txt") && !me.has("theirs.txt") && me.has("open.txt"));
    }
}

#[tokio::test]
async fn conflicts_that_were_not_shown_stop_an_update() {
    let world = World::new();
    let me = &world.me;
    me.git(&["switch", "-q", "-c", "x"]);
    me.commit("base.txt", "mine\n", "Mine");
    let plan = world.look("updateBranch", json!({ "how": "merge" })).await;
    world.colleague_pushes("main", "base.txt", "theirs\n");
    let state = me.state();
    is_changed(plan.run().await);
    assert_eq!(me.state(), state);
}

#[tokio::test]
async fn an_update_with_conflicts_can_be_given_up_without_losing_what_was_settled() {
    for how in ["merge", "rebase"] {
        let world = World::new();
        let me = &world.me;
        me.git(&["switch", "-q", "-c", "x"]);
        let before = me.commit("base.txt", "mine\n", "Mine");
        world.colleague_pushes("main", "base.txt", "theirs\n");
        me.git(&["fetch", "-q"]);
        let plan = world.look("updateBranch", json!({ "how": how })).await;
        let done = plan.run().await.unwrap();
        assert!(done.text.contains("base.txt"), "{}", done.text);
        assert_eq!(done.next.unwrap().action["kind"], "git.abort");
        me.write("base.txt", "settled with care\n");
        me.write("extra.txt", "extra\n");
        me.write(".git/info/exclude", "*.key\n");
        me.write("my.key", "added all the same\n");
        me.git(&["add", "--force", "my.key"]);

        let done = world.run("abort", json!({})).await.unwrap();
        assert_eq!((me.head(), me.branch()), (before, "x".to_owned()));
        assert_eq!(me.read("base.txt"), "mine\n");
        let kept = named(&done.text, "refs/codevello/");
        assert_eq!(
            me.git(&["show", &format!("{kept}:base.txt")]),
            "settled with care"
        );
        let added = me.git(&["show", &format!("{kept}:my.key")]);
        assert_eq!(added, "added all the same");
        assert!(me.has("extra.txt"));
        assert!(world
            .blocked("abort", json!({}))
            .await
            .contains("Nothing is underway"));
    }
}

#[tokio::test]
async fn uncommitted_work_is_not_mixed_into_an_update() {
    let world = World::new();
    let me = &world.me;
    me.git(&["switch", "-q", "-c", "x"]);
    me.commit("mine.txt", "mine\n", "Mine");
    world.colleague_pushes("main", "base.txt", "theirs\n");
    me.git(&["fetch", "-q"]);
    me.write("base.txt", "open\n");
    let why = world
        .blocked("updateBranch", json!({ "how": "merge" }))
        .await;
    assert!(why.contains("base.txt"), "{why}");
    let why = world
        .blocked("updateBranch", json!({ "how": "rebase" }))
        .await;
    assert!(why.contains("rebase"), "{why}");
    assert_eq!(me.read("base.txt"), "open\n");
}

#[tokio::test]
async fn the_version_of_the_server_replaces_nothing_unseen() {
    let world = World::new();
    let me = &world.me;
    let mine = me.commit("mine.txt", "mine\n", "Mine");
    me.write("base.txt", "open\n");
    me.write("new.txt", "untracked\n");
    world.colleague_pushes("main", "new.txt", "theirs\n");
    me.git(&["fetch", "-q"]);

    let plan = world.look("takeRemote", json!({})).await;
    assert_eq!(plan.preview.care, Care::Danger);
    assert_eq!(plan.preview.confirm.as_deref(), Some("main"));
    let warnings = plan.preview.warnings.join("\n");
    assert!(
        ["Mine", "base.txt", "new.txt"]
            .iter()
            .all(|one| warnings.contains(one)),
        "{warnings}"
    );

    // One more commit than was shown.
    let later = me.commit("later.txt", "later\n", "Later");
    is_changed(plan.run().await);
    assert_eq!(me.head(), later);
    // One more changed file than was shown.
    let plan = world.look("takeRemote", json!({})).await;
    me.write("mine.txt", "changed\n");
    is_changed(plan.run().await);
    assert_eq!(me.read("mine.txt"), "changed\n");

    let done = world.run("takeRemote", json!({})).await.unwrap();
    assert_eq!(me.head(), world.server.at("refs/heads/main"));
    assert_eq!(me.read("new.txt"), "theirs\n");
    let kept = named(&done.text, "refs/codevello/");
    assert_eq!(me.at(&kept), later);
    me.git(&["merge-base", "--is-ancestor", &mine, &kept]);
    // The way back that the preview names.
    me.git(&["reset", "-q", "--keep", &later]);
    me.git(&["stash", "pop", "--index"]);
    assert_eq!(me.read("base.txt"), "open\n");
    assert_eq!(me.read("new.txt"), "untracked\n");
    assert_eq!(me.read("mine.txt"), "changed\n");
}

#[tokio::test]
async fn an_untracked_file_out_of_the_way_stays() {
    let world = World::new();
    let me = &world.me;
    world.colleague_pushes("main", "a.txt", "a\n");
    me.write("notes.txt", "mine\n");
    let plan = world.look("takeRemote", json!({})).await;
    assert_eq!(plan.preview.care, Care::Safe, "nothing is lost");
    plan.run().await.unwrap();
    assert!(me.has("a.txt"));
    assert_eq!(me.read("notes.txt"), "mine\n");
}

#[tokio::test]
async fn a_push_sets_the_upstream_and_never_goes_to_main_by_accident() {
    let world = World::new();
    let me = &world.me;
    // As `git switch -c x origin/main` leaves it.
    me.git(&["switch", "-q", "-c", "x", "--track", "origin/main"]);
    let mine = me.commit("a.txt", "a\n", "A");
    let main = world.server.at("refs/heads/main");
    world.run("push", json!({})).await.unwrap();
    assert_eq!(world.server.at("refs/heads/x"), mine);
    assert_eq!(world.server.at("refs/heads/main"), main);
    assert_eq!(
        me.git(&["rev-parse", "--abbrev-ref", "@{upstream}"]),
        "origin/x"
    );
    assert!(world.blocked("push", json!({})).await.contains("already"));
}

#[tokio::test]
async fn a_push_behind_the_server_is_refused() {
    let world = World::new();
    let me = &world.me;
    me.git(&["switch", "-q", "-c", "x"]);
    me.commit("a.txt", "a\n", "A");
    world.run("push", json!({})).await.unwrap();
    me.commit("b.txt", "b\n", "B");
    let plan = world.look("push", json!({})).await;
    let theirs = world.colleague_pushes("x", "c.txt", "c\n");
    is_changed(plan.run().await);
    assert_eq!(world.server.at("refs/heads/x"), theirs);
    world.run("fetch", json!({})).await.unwrap();
    assert!(world
        .blocked("push", json!({}))
        .await
        .contains("Update your branch first"));
}

#[tokio::test]
async fn a_forced_push_replaces_only_what_was_shown() {
    let world = World::new();
    let me = &world.me;
    me.git(&["switch", "-q", "-c", "x"]);
    let old = me.commit("a.txt", "a\n", "A");
    world.run("push", json!({})).await.unwrap();
    me.git(&["commit", "-q", "--amend", "-m", "Better"]);
    let force = json!({ "force": true });
    let plan = world.look("push", force.clone()).await;
    assert_eq!(
        (plan.preview.care, plan.preview.confirm.as_deref()),
        (Care::Danger, Some("x"))
    );

    let theirs = world.colleague_pushes("x", "c.txt", "c\n");
    is_changed(plan.run().await);
    assert_eq!(world.server.at("refs/heads/x"), theirs);

    // A fetch in the background must not turn the lease into a yes.
    let plan = world.look("push", force.clone()).await;
    me.git(&["fetch", "-q"]);
    is_changed(plan.run().await);
    assert_eq!(world.server.at("refs/heads/x"), theirs);

    // Seen and wanted: then it is done, and what was there is kept.
    let plan = world.look("push", force).await;
    assert!(plan.preview.warnings[0].contains("Change c.txt"));
    let done = plan.run().await.unwrap();
    assert_eq!(world.server.at("refs/heads/x"), me.head());
    assert_eq!(me.at(&named(&done.text, "refs/codevello/")), theirs);
    assert_ne!(old, me.head());
}

#[tokio::test]
async fn long_lived_branches_are_never_replaced() {
    let world = World::with_stages(&["dev", "odd"]);
    let me = &world.me;
    world.choose(&["odd", "main"], "main").await;
    for branch in ["odd", "main"] {
        me.git(&["switch", "-q", branch]);
        me.git(&["commit", "-q", "--amend", "-m", "Again"]);
        let why = world.blocked("push", json!({ "force": true })).await;
        assert!(why.contains("never replaced"), "{why}");
        me.git(&["reset", "-q", "--hard", "@{upstream}"]);
    }
    assert!(world
        .blocked("deleteBranch", json!({ "name": "odd" }))
        .await
        .contains("long-lived"));
}

#[tokio::test]
async fn hooks_run_on_a_push_and_are_mentioned() {
    let world = World::new();
    let me = &world.me;
    me.git(&["switch", "-q", "-c", "x"]);
    me.commit("a.txt", "a\n", "A");
    me.hook("pre-push", "echo 'the tests are red' >&2; exit 1");
    let plan = world.look("push", json!({})).await;
    assert!(plan
        .preview
        .warnings
        .iter()
        .any(|one| one.contains("pre-push")));
    let error = plan.run().await.unwrap_err().to_string();
    assert!(
        error.contains("the tests are red") && error.contains("pre-push"),
        "{error}"
    );
    assert!(world
        .server
        .try_git(&["rev-parse", "--verify", "refs/heads/x"])
        .is_err());
}

#[tokio::test]
async fn a_merge_request_is_asked_for_with_the_push() {
    let world = World::with_stages(&["dev", "test"]);
    let me = &world.me;
    // A server that answers as GitLab does and notes what it was asked.
    let hooks = world.server.0.join("hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    let script = "#!/bin/sh\ni=0\nwhile [ $i -lt ${GIT_PUSH_OPTION_COUNT:-0} ]; do\n  eval \"printf '%s\\n' \\\"\\$GIT_PUSH_OPTION_$i\\\"\" >> asked\n  i=$((i+1))\ndone\necho\necho 'View merge request for x:'\necho '  https://git.example.com/a/b/-/merge_requests/7'\n";
    let hook = hooks.join("post-receive");
    std::fs::write(&hook, script).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    me.git(&["switch", "-q", "-c", "x"]);
    me.commit("a.txt", "a\n", "Add a");
    let request = json!({
        "to": "main", "title": "Add a", "description": "One\n\nTwo; $(touch bad)", "draft": true,
        "removeBranch": true, "squash": true,
    });
    let plan = world.look("openMergeRequest", request.clone()).await;
    assert!(
        plan.preview.warnings[0].contains("skips `dev`, `test`"),
        "{:?}",
        plan.preview.warnings
    );
    let done = plan.run().await.unwrap();
    assert_eq!(
        done.url.as_deref(),
        Some("https://git.example.com/a/b/-/merge_requests/7")
    );
    let asked = std::fs::read_to_string(world.server.0.join("asked")).unwrap();
    assert_eq!(
        asked.lines().collect::<Vec<_>>(),
        [
            "merge_request.create",
            "merge_request.target=main",
            "merge_request.title=Add a",
            "merge_request.description=One\\n\\nTwo; $(touch bad)",
            "merge_request.draft",
            "merge_request.remove_source_branch",
            "merge_request.squash",
        ]
    );
    // Pushed already, and a folder has no page.
    assert!(world
        .blocked("openMergeRequest", request.clone())
        .await
        .contains("page"));
    me.git(&["remote", "set-url", "origin", "git@git.example.com:a/b.git"]);
    let done = world.run("openMergeRequest", request).await.unwrap();
    let page = done.url.unwrap();
    assert!(
        page.starts_with("https://git.example.com/a/b/-/merge_requests/new?"),
        "{page}"
    );
}

#[tokio::test]
async fn a_server_without_push_options_still_gets_the_branch() {
    let world = World::new();
    world
        .server
        .git(&["config", "receive.advertisePushOptions", "false"]);
    world.me.git(&["switch", "-q", "-c", "x"]);
    let mine = world.me.commit("a.txt", "a\n", "A");
    let done = world
        .run("openMergeRequest", json!({ "to": "main" }))
        .await
        .unwrap();
    assert!(done.text.contains("Finish"), "{}", done.text);
    assert_eq!(world.server.at("refs/heads/x"), mine);
}

#[tokio::test]
async fn a_stage_is_not_removed_by_its_merge_request() {
    let world = World::with_stages(&["dev"]);
    world.colleague_pushes("dev", "a.txt", "a\n");
    world.me.git(&["fetch", "-q"]);
    world.me.git(&["switch", "-q", "dev"]);
    world.me.commit("b.txt", "b\n", "B");
    let request = json!({ "to": "main", "removeBranch": true });
    assert!(world
        .blocked("openMergeRequest", request)
        .await
        .contains("long-lived"));
}

#[tokio::test]
async fn a_branch_is_deleted_only_with_its_commits_kept() {
    let world = World::new();
    let me = &world.me;
    me.git(&["branch", "done"]);
    me.git(&["switch", "-q", "-c", "open"]);
    let mine = me.commit("a.txt", "a\n", "Only here");
    assert!(world
        .blocked("deleteBranch", json!({ "name": "open" }))
        .await
        .contains("checked out"));
    me.git(&["switch", "-q", "main"]);

    let done = world.look("deleteBranch", json!({ "name": "done" })).await;
    assert_eq!(done.preview.care, Care::Safe);
    done.run().await.unwrap();

    let plan = world.look("deleteBranch", json!({ "name": "open" })).await;
    assert_eq!(plan.preview.confirm.as_deref(), Some("open"));
    assert!(plan.preview.warnings[0].contains("Only here"));
    // Somebody commits to it in another window.
    me.git(&["switch", "-q", "open"]);
    let later = me.commit("b.txt", "b\n", "Later");
    me.git(&["switch", "-q", "main"]);
    is_changed(plan.run().await);
    assert_eq!(me.at("open"), later);

    let done = world
        .run("deleteBranch", json!({ "name": "open" }))
        .await
        .unwrap();
    assert!(me
        .try_git(&["rev-parse", "--verify", "refs/heads/open"])
        .is_err());
    let kept = named(&done.text, "refs/codevello/");
    assert_eq!(me.at(&kept), later);
    me.git(&["merge-base", "--is-ancestor", &mine, &kept]);
}

#[tokio::test]
async fn a_version_is_suggested_and_only_that_tag_is_pushed() {
    let world = World::new();
    let me = &world.me;
    me.git(&["tag", "v1.2.0"]);
    me.git(&["push", "-q", "origin", "v1.2.0"]);
    me.git(&["tag", "private-note"]);
    let newest = world.colleague_pushes("main", "a.txt", "a\n");
    me.git(&["fetch", "-q"]);
    let plan = world
        .look("newTag", json!({ "message": "# First\nSecond" }))
        .await;
    assert_eq!(plan.preview.title, "Publish version `v1.2.1`");
    assert_eq!(plan.preview.care, Care::Shared);
    plan.run().await.unwrap();
    assert_eq!(world.server.at("refs/tags/v1.2.1^{commit}"), newest);
    assert!(world
        .server
        .git(&["cat-file", "-p", "refs/tags/v1.2.1"])
        .contains("# First\nSecond"));
    assert!(world
        .server
        .try_git(&["rev-parse", "--verify", "refs/tags/private-note"])
        .is_err());

    // A commit nobody else has is no version.
    let mine = me.commit("b.txt", "b\n", "Mine");
    let request = json!({ "name": "v1.3.0", "on": mine });
    assert!(world
        .blocked("newTag", request)
        .await
        .contains("not on `main`"));
    assert!(world
        .blocked("newTag", json!({ "name": "V1.2.0" }))
        .await
        .contains("already"));
}

#[tokio::test]
async fn a_part_gets_the_next_version_of_its_own() {
    let world = World::new();
    let me = &world.me;
    for tag in ["1.0.0", "1.1.0", "sdk/v2.0.0", "cli-0.3.0"] {
        me.git(&["tag", tag]);
    }
    world.colleague_pushes("main", "a.txt", "a\n");
    me.git(&["fetch", "-q"]);
    let title = |part: Option<&str>| {
        let request = json!({ "part": part });
        let look = Box::pin(world.look("newTag", request));
        async move { look.await.preview.title }
    };
    assert_eq!(title(None).await, "Publish version `1.1.1`");
    assert_eq!(title(Some("sdk")).await, "Publish version `sdk/v2.0.1`");
    assert_eq!(title(Some("cli")).await, "Publish version `cli-0.3.1`");
    // Neither the plain versions nor those of another part say that this one is odd.
    let plan = world.look("newTag", json!({ "name": "sdk/v2.1.0" })).await;
    assert!(
        plan.preview.warnings.is_empty(),
        "{:?}",
        plan.preview.warnings
    );
    let plan = world.look("newTag", json!({ "name": "sdk/v1.9.0" })).await;
    let warnings = plan.preview.warnings.concat();
    assert!(warnings.contains("`sdk/v2.0.0` is newer"), "{warnings}");
    let why = world.blocked("newTag", json!({ "part": "docs" })).await;
    assert!(why.contains("no version of `docs`"), "{why}");
}

#[tokio::test]
async fn a_version_somebody_published_meanwhile_stays_theirs() {
    let world = World::new();
    let plan = world.look("newTag", json!({ "name": "1.0.0" })).await;
    world.colleague_pushes("main", "a.txt", "a\n");
    world.colleague.git(&["tag", "1.0.0"]);
    world.colleague.git(&["push", "-q", "origin", "1.0.0"]);
    let theirs = world.server.at("refs/tags/1.0.0");
    is_changed(plan.run().await);
    assert_eq!(world.server.at("refs/tags/1.0.0"), theirs);
    assert!(world
        .me
        .try_git(&["rev-parse", "--verify", "refs/tags/1.0.0"])
        .is_err());
}

#[tokio::test]
async fn a_fetch_reports_moved_tags_and_keeps_yours() {
    let world = World::new();
    let me = &world.me;
    me.git(&["tag", "1.0.0"]);
    let mine = me.at("1.0.0");
    me.git(&["config", "remote.origin.tagOpt", "--tags"]);
    me.git(&["config", "fetch.prune", "true"]);
    me.git(&["config", "fetch.pruneTags", "true"]);
    me.git(&["config", "remote.origin.pruneTags", "true"]);
    let tags = "+refs/tags/*:refs/tags/*";
    me.git(&["config", "--add", "remote.origin.fetch", tags]);
    me.git(&["tag", "only-mine"]);
    world.colleague_pushes("gone", "a.txt", "a\n");
    world.colleague.git(&["tag", "1.0.0"]);
    world.colleague.git(&["push", "-q", "origin", "1.0.0"]);
    let done = world.run("fetch", json!({})).await.unwrap();
    assert!(
        done.text.contains("`1.0.0`") && done.text.contains("1 branch new"),
        "{}",
        done.text
    );
    assert_eq!(me.at("1.0.0"), mine);
    me.at("only-mine");

    world.server.git(&["update-ref", "-d", "refs/heads/gone"]);
    world.run("fetch", json!({})).await.unwrap();
    me.at("refs/remotes/origin/gone");
    world.run("fetch", json!({ "prune": true })).await.unwrap();
    assert!(me
        .try_git(&["rev-parse", "--verify", "refs/remotes/origin/gone"])
        .is_err());
    me.at("only-mine");
}

#[tokio::test]
async fn switching_carries_work_along_or_says_why_not() {
    let world = World::new();
    let me = &world.me;
    world.colleague_pushes("there", "base.txt", "theirs\n");
    me.git(&["fetch", "-q"]);
    me.write("notes.txt", "mine\n");
    world
        .run("switchBranch", json!({ "name": "there" }))
        .await
        .unwrap();
    assert_eq!(
        me.git(&["rev-parse", "--abbrev-ref", "@{upstream}"]),
        "origin/there"
    );
    assert!(me.has("notes.txt"));
    me.write("base.txt", "open\n");
    assert!(world
        .blocked("switchBranch", json!({ "name": "main" }))
        .await
        .contains("base.txt"));

    // Commits that belong to no branch would be out of sight.
    me.git(&["checkout", "-q", "--detach"]);
    me.git(&["commit", "-q", "-am", "Loose"]);
    assert!(world
        .blocked("switchBranch", json!({ "name": "main" }))
        .await
        .contains("no branch"));
}

#[tokio::test]
async fn a_server_that_is_away_is_explained_and_nothing_changes() {
    let world = World::new();
    // Port 9 of this machine: nobody listens.
    world
        .me
        .git(&["remote", "set-url", "origin", "http://127.0.0.1:9/a/b.git"]);
    let state = world.me.state();
    let error = world
        .run("newBranch", json!({ "text": "x" }))
        .await
        .unwrap_err();
    assert_eq!(error.reason(), "offline", "{error}");
    assert_eq!(world.me.state(), state);
}

#[tokio::test]
async fn a_sign_in_that_would_ask_fails_at_once() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let world = World::new();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut asked = [0; 4096];
            let _ = stream.read(&mut asked).await;
            let answer = "HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"x\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
            let _ = stream.write_all(answer.as_bytes()).await;
        }
    });
    let address = format!("http://127.0.0.1:{port}/a/b.git");
    world.me.git(&["remote", "set-url", "origin", &address]);
    let error = world.run("fetch", json!({})).await.unwrap_err();
    assert_eq!(error.reason(), "signed_out", "{error}");
}

#[cfg(unix)]
#[tokio::test]
async fn giving_up_ends_git_and_what_it_started() {
    let world = World::new();
    let me = &world.me;
    me.git(&["switch", "-q", "-c", "x"]);
    me.commit("a.txt", "a\n", "A");
    let late = world.dir.path().join("late");
    let begun = world.dir.path().join("begun");
    me.hook(
        "pre-push",
        &format!(
            "touch '{}'; sleep 2; touch '{}'",
            begun.display(),
            late.display()
        ),
    );
    let plan = world.look("push", json!({})).await;
    let running = tokio::spawn(plan.run());
    while !begun.exists() {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    running.abort();
    tokio::time::sleep(std::time::Duration::from_millis(2_500)).await;
    assert!(!late.exists(), "the hook went on");
    assert!(world
        .server
        .try_git(&["rev-parse", "--verify", "refs/heads/x"])
        .is_err());
}
