//! A checkout against its server: what is told apart, and that putting it right never replaces
//! anything without a word. The server is a bare repository in a temporary folder, read the way
//! somebody who asked it would have been told.

#![allow(
    clippy::unwrap_used,
    reason = "a failed setup step should fail the test"
)]

mod support;

use codevello_git::sync::{Basis, Entry, Group, Guard, Seen, Server, State, SyncAnswer, There};
use codevello_git::{Care, GitError};
use serde_json::{json, Value};
use support::{Checkout, World};

/// What the server has right now: every branch and tag with its commit.
fn listed(server: &Checkout, below: &str) -> Vec<There> {
    let format = "--format=%(refname:strip=2)%00%(objectname)%00%(*objectname)";
    let text = server.git(&["for-each-ref", format, below]);
    let one = |line: &str| {
        let mut fields = line.split('\0');
        let (name, object) = (fields.next()?, fields.next()?);
        let commit = fields.next().filter(|commit| !commit.is_empty());
        Some(There {
            name: name.to_owned(),
            commit: commit.unwrap_or(object).to_owned(),
            subject: None,
            date: None,
            guard: None,
        })
    };
    text.lines().filter_map(one).collect()
}

fn asked(world: &World) -> Server {
    Server {
        branches: listed(&world.server, "refs/heads"),
        tags: listed(&world.server, "refs/tags"),
        more_branches: false,
        more_tags: false,
        guards: Box::new(|_, _| None),
        replaces_tags: true,
    }
}

async fn compared(world: &World) -> SyncAnswer {
    let seen = Seen::Now(asked(world));
    world.desk().await.sync(seen).await.unwrap()
}

fn names(groups: &[Group], state: State) -> Vec<String> {
    let found = groups.iter().find(|group| group.state == state);
    let rows = found.map(|group| group.entries.iter());
    rows.map(|rows| rows.map(|row| row.name.clone()).collect())
        .unwrap_or_default()
}

fn row<'a>(groups: &'a [Group], name: &str) -> &'a Entry {
    let mut rows = groups.iter().flat_map(|group| group.entries.iter());
    rows.find(|row| row.name == name)
        .unwrap_or_else(|| panic!("no row for {name}"))
}

fn text(groups: &[Group], state: State) -> String {
    let found = groups.iter().find(|group| group.state == state);
    found.map(|group| group.text.clone()).unwrap_or_default()
}

/// The way of a row with this label, as the request it stands for.
fn way(row: &Entry, label: &str) -> (String, Value) {
    let found = row.ways.iter().find(|way| way.label == label);
    let action = &found
        .unwrap_or_else(|| panic!("{} has no way {label}: {:?}", row.name, row.ways))
        .action;
    let kind = action["kind"].as_str().unwrap();
    (kind.trim_start_matches("git.").to_owned(), action.clone())
}

fn is_changed<T: std::fmt::Debug>(result: Result<T, GitError>) {
    match result {
        Err(GitError::Changed(_)) => {}
        other => panic!("not refused as changed: {other:?}"),
    }
}

/// Types the way back exactly as the preview shows it. A sentence may follow the command.
fn take_back(checkout: &Checkout, undo: Option<&String>) {
    let undo = undo.expect("a way back");
    let from = undo
        .find("git ")
        .unwrap_or_else(|| panic!("no command: {undo}"));
    let typed = undo[from + 4..].split(". ").next().unwrap();
    let arguments: Vec<&str> = typed.split(' ').collect();
    checkout.git(&arguments);
}

/// Everything the repository knows, the copies of the server's branches included.
fn all_refs(checkout: &Checkout) -> String {
    checkout.git(&["for-each-ref"])
}

/// The server has 0.1.0 and 0.2.0, as has the user, who also has 1.0.0. `moved` is on both
/// sides and names another commit there. 0.3.0 is on the server only.
fn with_tags() -> World {
    let world = World::new();
    let (me, colleague) = (&world.me, &world.colleague);
    colleague.git(&["tag", "0.1.0"]);
    colleague.git(&["tag", "--annotate", "--message", "Second", "0.2.0"]);
    colleague.git(&["tag", "moved"]);
    colleague.git(&["push", "-q", "origin", "0.1.0", "0.2.0", "moved"]);
    me.git(&["fetch", "-q", "--tags"]);
    world.colleague_pushes("main", "a.txt", "a\n");
    colleague.git(&["tag", "--force", "moved"]);
    colleague.git(&["tag", "--annotate", "--message", "Third", "0.3.0"]);
    colleague.git(&["push", "-q", "--force", "origin", "moved", "0.3.0"]);
    me.commit("mine.txt", "mine\n", "Mine");
    me.git(&["tag", "--annotate", "--message", "First of all", "1.0.0"]);
    world
}

#[tokio::test]
async fn tags_are_told_apart_by_where_they_are() {
    let world = with_tags();
    let me = &world.me;
    // A plain tag here and one with a message there name the same commit: that is the same.
    me.git(&["tag", "--force", "0.2.0", "0.2.0^{commit}"]);
    let (refs, state) = (all_refs(me), me.state());
    let sync = compared(&world).await;
    assert_eq!(sync.basis, Basis::Server);
    assert_eq!(names(&sync.tags, State::OnlyHere), ["1.0.0"]);
    assert_eq!(names(&sync.tags, State::OnlyThere), ["0.3.0"]);
    assert_eq!(names(&sync.tags, State::Differs), ["moved"]);
    assert_eq!(names(&sync.tags, State::Same), ["0.2.0", "0.1.0"]);
    assert_eq!(text(&sync.tags, State::OnlyHere), "1 tag is only here");
    assert_eq!(
        text(&sync.tags, State::Same),
        "2 tags are the same here and on the server"
    );
    // Each state has a word for a row, in plain words.
    let labels: Vec<&str> = sync.tags.iter().map(|group| group.label.as_str()).collect();
    assert_eq!(
        labels,
        [
            "Another commit",
            "Only here",
            "Only on the server",
            "The same"
        ]
    );
    // What differs comes first, what is the same last.
    let order: Vec<State> = sync.tags.iter().map(|group| group.state).collect();
    assert_eq!(
        order,
        [
            State::Differs,
            State::OnlyHere,
            State::OnlyThere,
            State::Same
        ]
    );
    let moved = row(&sync.tags, "moved");
    let (here, there) = (moved.here.as_ref().unwrap(), moved.there.as_ref().unwrap());
    assert_eq!(here.commit, me.at("moved^{commit}"));
    assert_eq!(there.commit, world.server.at("moved^{commit}"));
    assert_eq!(here.subject.as_deref(), Some("Start"));
    // The three tags, and `main`, which went on on both sides.
    assert_eq!(names(&sync.branches, State::Unfetched), ["main"]);
    assert_eq!(sync.differences, 4);
    // Looking changed nothing, not even what is remembered of the server.
    assert_eq!((all_refs(me), me.state()), (refs, state));
}

#[tokio::test]
async fn branches_are_compared_with_the_server_and_not_with_its_copies() {
    let world = World::new();
    let (me, colleague) = (&world.me, &world.colleague);
    for name in ["same", "ahead", "behind", "apart", "gone", "stale", "news"] {
        colleague.git(&["push", "-q", "origin", &format!("main:refs/heads/{name}")]);
    }
    me.git(&["fetch", "-q"]);
    for name in ["same", "ahead", "behind", "apart", "gone", "stale", "news"] {
        me.git(&["branch", "-q", "--track", name, &format!("origin/{name}")]);
    }
    me.git(&["branch", "-q", "--no-track", "mine", "main"]);
    for name in ["ahead", "apart"] {
        me.git(&["switch", "-q", name]);
        me.commit(&format!("{name}.txt"), "mine\n", "Mine");
    }
    me.git(&["switch", "-q", "main"]);
    world.colleague_pushes("behind", "b.txt", "b\n");
    world.colleague_pushes("apart", "c.txt", "c\n");
    let newest = world.colleague_pushes("stale", "d.txt", "d\n");
    colleague.git(&["push", "-q", "origin", "--delete", "gone"]);
    colleague.git(&["push", "-q", "origin", "main:refs/heads/theirs"]);
    let before = me.at("refs/remotes/origin/stale");
    me.git(&["fetch", "-q"]);
    // The commit is here, but what is remembered of the server is old: the server counts.
    me.git(&["update-ref", "refs/remotes/origin/stale", &before]);
    world.colleague_pushes("news", "e.txt", "e\n");

    let refs = all_refs(me);
    let sync = compared(&world).await;
    let of = |state| names(&sync.branches, state);
    assert_eq!(of(State::Same), ["main", "same"]);
    assert_eq!(of(State::Ahead), ["ahead"]);
    assert_eq!(of(State::Behind), ["behind", "stale"]);
    assert_eq!(of(State::Diverged), ["apart"]);
    assert_eq!(of(State::Gone), ["gone"]);
    assert_eq!(of(State::OnlyHere), ["mine"]);
    assert_eq!(of(State::OnlyThere), ["theirs"]);
    assert_eq!(of(State::Unfetched), ["news"]);
    let stale = row(&sync.branches, "stale");
    assert_eq!((stale.ahead, stale.behind), (0, 1));
    assert_eq!(stale.there.as_ref().unwrap().commit, newest);
    let apart = row(&sync.branches, "apart");
    assert_eq!((apart.ahead, apart.behind), (1, 1));
    // A branch of somebody else is no difference to settle.
    assert_eq!(sync.differences, 7);
    assert_eq!(all_refs(me), refs);

    // Every way that is offered is one the program knows, and can be looked at.
    for group in sync.branches.iter().chain(&sync.tags) {
        let ways = group.entries.iter().flat_map(|row| &row.ways);
        for way in ways.chain(&group.way) {
            let kind = way.action["kind"].as_str().unwrap();
            let Some(kind) = kind.strip_prefix("git.") else {
                continue;
            };
            let plan = world.prepare(kind, way.action.clone()).await;
            assert!(plan.is_ok(), "{kind} {}: {:?}", way.about, plan.err());
        }
    }
    assert_eq!(all_refs(me), refs);
}

#[tokio::test]
async fn without_asking_nothing_is_called_the_same_and_nothing_is_offered() {
    let world = with_tags();
    let me = &world.me;
    me.git(&["branch", "-q", "--no-track", "mine", "main"]);
    let seen = Seen::Not {
        reason: "signed_out".into(),
        message: "You are not signed in to git.example.com.".into(),
    };
    let sync = world.desk().await.sync(seen).await.unwrap();
    assert_eq!(sync.basis, Basis::LastFetch);
    assert_eq!(sync.unseen.as_ref().unwrap().reason, "signed_out");
    assert!(sync.last_fetch.is_some(), "how old the knowledge is");
    assert!(sync.tags.is_empty(), "tags have no copy to compare with");
    assert_eq!(sync.differences, 0);
    assert_eq!(names(&sync.branches, State::Ahead), ["main"]);
    for group in &sync.branches {
        assert!(!group.text.contains("the same here"), "{}", group.text);
        assert!(group.way.is_none());
        assert!(group.entries.iter().all(|row| row.ways.is_empty()));
    }
    me.git(&["switch", "-q", "--detach"]);
    me.git(&["branch", "-q", "-f", "main", "origin/main"]);
    let seen = Seen::Not {
        reason: "offline".into(),
        message: "The server could not be reached.".into(),
    };
    let sync = world.desk().await.sync(seen).await.unwrap();
    assert_eq!(
        text(&sync.branches, State::Same),
        "1 branch was the same when last fetched"
    );
}

#[tokio::test]
async fn without_a_server_there_is_nothing_to_compare_with() {
    let world = World::new();
    world.me.git(&["remote", "remove", "origin"]);
    let seen = Seen::Not {
        reason: "no_remote".into(),
        message: String::new(),
    };
    let sync = world.desk().await.sync(seen).await.unwrap();
    assert_eq!(sync.basis, Basis::None);
    assert_eq!(sync.unseen.unwrap().reason, "no_remote");
    assert!(sync.branches.is_empty() && sync.tags.is_empty());
}

#[tokio::test]
async fn a_list_that_was_cut_makes_no_name_absent() {
    let world = with_tags();
    let mut server = asked(&world);
    server.tags.retain(|tag| tag.name != "0.1.0");
    server.branches.clear();
    (server.more_tags, server.more_branches) = (true, true);
    let sync = world.desk().await.sync(Seen::Now(server)).await.unwrap();
    assert_eq!(names(&sync.tags, State::Unknown), ["1.0.0", "0.1.0"]);
    assert_eq!(names(&sync.tags, State::OnlyHere), [""; 0]);
    assert_eq!(names(&sync.branches, State::Unknown), ["main"]);
    assert_eq!(sync.notes.len(), 1);
}

#[tokio::test]
async fn what_the_server_protects_is_said_and_a_push_it_would_refuse_is_not_offered() {
    let world = with_tags();
    let me = &world.me;
    me.git(&["branch", "-q", "--no-track", "release/2", "main"]);
    let mut server = asked(&world);
    server.guards = Box::new(|tag, name| {
        let who = Some("Maintainers".to_owned());
        match (tag, name) {
            (true, _) => Some(Guard {
                who,
                allowed: Some(false),
            }),
            (false, "release/2") => Some(Guard { who, allowed: None }),
            _ => None,
        }
    });
    let sync = world.desk().await.sync(Seen::Now(server)).await.unwrap();
    let tag = row(&sync.tags, "1.0.0");
    assert_eq!(
        tag.protected.as_deref(),
        Some("Protected on the server. Who may create it: Maintainers.")
    );
    let labels: Vec<&str> = tag.ways.iter().map(|way| way.label.as_str()).collect();
    assert_eq!(labels, ["Delete Here"]);
    assert!(tag.note.as_deref().unwrap().contains("refuse"));
    // Who may is not known for a branch that is not there yet: it is offered, and said.
    let branch = row(&sync.branches, "release/2");
    let (kind, action) = way(branch, "Push");
    let plan = world.look(&kind, action).await;
    let warned = plan.preview.warnings.join("\n");
    assert!(warned.contains("Who may push: Maintainers"), "{warned}");
}

#[tokio::test]
async fn a_tag_is_pushed_only_where_the_server_has_none_of_that_name() {
    let world = with_tags();
    let (me, server) = (&world.me, &world.server);
    let sync = compared(&world).await;
    let (kind, action) = way(row(&sync.tags, "1.0.0"), "Push");
    let plan = world.look(&kind, action.clone()).await;
    assert_eq!(plan.preview.care, Care::Shared);
    let said = &plan.preview.steps[0].text;
    assert!(
        said.contains("`1.0.0`") && said.contains("`origin`"),
        "{said}"
    );
    assert!(said.contains("Mine"), "{said}");
    plan.run().await.unwrap();
    // The tag with its message, not only the commit.
    assert_eq!(server.at("refs/tags/1.0.0"), me.at("refs/tags/1.0.0"));
    assert_eq!(
        names(&compared(&world).await.tags, State::OnlyHere),
        [""; 0]
    );

    // Somebody was faster with another commit: nothing is replaced.
    me.git(&["tag", "2.0.0"]);
    let plan = world.look("pushTag", json!({ "name": "2.0.0" })).await;
    world.colleague.git(&["tag", "2.0.0"]);
    world.colleague.git(&["push", "-q", "origin", "2.0.0"]);
    let theirs = server.at("refs/tags/2.0.0");
    is_changed(plan.run().await);
    assert_eq!(server.at("refs/tags/2.0.0"), theirs);
    assert_ne!(me.at("refs/tags/2.0.0"), theirs);
}

#[tokio::test]
async fn a_pushed_tag_says_that_a_pipeline_may_start() {
    let world = World::new();
    let me = &world.me;
    me.commit(".gitlab-ci.yml", "build:\n  script: [make]\n", "Pipeline");
    me.git(&["tag", "1.0.0"]);
    let plan = world.look("pushTag", json!({ "name": "1.0.0" })).await;
    let warned = plan.preview.warnings.join("\n");
    assert!(warned.contains("pipeline for tags starts"), "{warned}");
}

#[tokio::test]
async fn a_tag_of_the_server_is_fetched_and_nothing_else_moves() {
    let world = with_tags();
    let (me, server) = (&world.me, &world.server);
    me.write("base.txt", "uncommitted\n");
    let sync = compared(&world).await;
    let (kind, action) = way(row(&sync.tags, "0.3.0"), "Fetch");
    let (heads, changes) = (me.git(&["for-each-ref", "refs/heads"]), me.git(&["diff"]));
    let plan = world.look(&kind, action).await;
    assert_eq!(plan.preview.care, Care::Safe);
    plan.run().await.unwrap();
    assert_eq!(me.at("refs/tags/0.3.0"), server.at("refs/tags/0.3.0"));
    assert_eq!(me.git(&["for-each-ref", "refs/heads"]), heads);
    assert_eq!(me.git(&["diff"]), changes);
    assert_eq!(
        me.at("moved"),
        me.at("0.1.0"),
        "another tag is not taken along"
    );
}

#[tokio::test]
async fn a_tag_that_differs_is_replaced_only_by_choice_and_kept() {
    let world = with_tags();
    let (me, server) = (&world.me, &world.server);
    let mine = me.at("refs/tags/moved");
    let sync = compared(&world).await;
    let moved = row(&sync.tags, "moved");
    let labels: Vec<&str> = moved.ways.iter().map(|way| way.label.as_str()).collect();
    assert_eq!(
        labels,
        ["Use the Server's", "Replace on the Server\u{2026}"]
    );
    // The way that changes the server is the guarded one for published versions.
    assert_eq!(moved.ways[1].action["kind"], "gitlab.replaceVersion");
    assert_eq!(moved.ways[1].action["commit"], json!(mine));

    // Without the word to replace, the tag here stays.
    let why = world.blocked("fetchTag", json!({ "name": "moved" })).await;
    assert!(why.contains("already"), "{why}");

    let (kind, action) = way(moved, "Use the Server's");
    let plan = world.look(&kind, action.clone()).await;
    let warned = plan.preview.warnings.join("\n");
    assert!(warned.contains("Here `moved` names"), "{warned}");
    assert!(warned.contains("On the server it names"), "{warned}");
    // The server moves it once more before the click: that is not what was shown.
    world.colleague_pushes("main", "z.txt", "z\n");
    world.colleague.git(&["tag", "--force", "moved"]);
    world
        .colleague
        .git(&["push", "-q", "--force", "origin", "moved"]);
    is_changed(plan.run().await);
    assert_eq!(me.at("refs/tags/moved"), mine);

    let sync = compared(&world).await;
    let (kind, action) = way(row(&sync.tags, "moved"), "Use the Server's");
    let done = world.run(&kind, action).await.unwrap();
    assert_eq!(me.at("refs/tags/moved"), server.at("refs/tags/moved"));
    let kept = done.text.split('`').find(|part| part.starts_with("refs/"));
    assert_eq!(me.at(kept.unwrap()), mine, "{}", done.text);
}

#[tokio::test]
async fn a_tag_is_deleted_here_alone_and_what_it_named_is_kept() {
    let world = with_tags();
    let (me, server) = (&world.me, &world.server);
    let (object, tags) = (
        me.at("refs/tags/1.0.0"),
        server.git(&["for-each-ref", "refs/tags"]),
    );
    let sync = compared(&world).await;
    let (kind, action) = way(row(&sync.tags, "1.0.0"), "Delete Here");
    let plan = world.look(&kind, action).await;
    assert_eq!(plan.preview.care, Care::Safe);
    assert!(plan.preview.undo.is_some());
    let done = plan.run().await.unwrap();
    assert!(me
        .try_git(&["rev-parse", "--verify", "refs/tags/1.0.0"])
        .is_err());
    assert_eq!(server.git(&["for-each-ref", "refs/tags"]), tags);
    // The tag itself with its message, so that it can be made again as it was.
    let kept = done.text.split('`').find(|part| part.starts_with("refs/"));
    assert_eq!(me.at(kept.unwrap()), object);
}

#[tokio::test]
async fn a_branch_of_the_server_is_fetched_without_leaving_where_one_is() {
    let world = World::new();
    let me = &world.me;
    let theirs = world.colleague_pushes("theirs", "t.txt", "t\n");
    me.write("base.txt", "uncommitted\n");
    me.write("new.txt", "untracked\n");
    let (head, changes) = (me.head(), me.git(&["status", "--porcelain"]));
    // Not fetched, and still known: the server was asked.
    let sync = compared(&world).await;
    assert_eq!(names(&sync.branches, State::OnlyThere), ["theirs"]);
    let (kind, action) = way(row(&sync.branches, "theirs"), "Fetch");
    let plan = world.look(&kind, action).await;
    assert_eq!(plan.preview.care, Care::Safe);
    let done = plan.run().await.unwrap();
    assert_eq!(me.at("refs/heads/theirs"), theirs);
    assert_eq!(
        me.git(&["rev-parse", "--abbrev-ref", "theirs@{upstream}"]),
        "origin/theirs"
    );
    assert_eq!((me.branch(), me.head()), ("main".to_owned(), head));
    assert_eq!(me.git(&["status", "--porcelain"]), changes);
    assert_eq!(done.next.unwrap().action["kind"], "git.switchBranch");
    let sync = compared(&world).await;
    assert_eq!(names(&sync.branches, State::Same), ["main", "theirs"]);
}

#[tokio::test]
async fn a_branch_is_pushed_from_anywhere_and_never_over_what_the_server_has() {
    let world = World::new();
    let (me, server) = (&world.me, &world.server);
    me.git(&["switch", "-q", "-c", "mine"]);
    let mine = me.commit("m.txt", "m\n", "Mine");
    me.git(&["switch", "-q", "main"]);
    let sync = compared(&world).await;
    let (kind, action) = way(row(&sync.branches, "mine"), "Push");
    assert_eq!(kind, "pushBranch");
    let plan = world.look(&kind, action.clone()).await;
    assert_eq!(plan.preview.care, Care::Shared);
    plan.run().await.unwrap();
    assert_eq!(server.at("refs/heads/mine"), mine);
    assert_eq!(me.branch(), "main");

    // Both sides go on. There is no forced push, so the server keeps what it has.
    me.git(&["switch", "-q", "mine"]);
    me.commit("m.txt", "more\n", "More");
    me.git(&["switch", "-q", "main"]);
    let theirs = world.colleague_pushes("mine", "t.txt", "t\n");
    let sync = compared(&world).await;
    assert_eq!(names(&sync.branches, State::Unfetched), ["mine"]);
    is_changed(world.run("pushBranch", action.clone()).await);
    assert_eq!(server.at("refs/heads/mine"), theirs);
    me.git(&["fetch", "-q"]);
    let sync = compared(&world).await;
    let apart = row(&sync.branches, "mine");
    assert_eq!(names(&sync.branches, State::Diverged), ["mine"]);
    assert!(apart.ways.iter().all(|way| way.label != "Push"));
    let why = world.blocked("pushBranch", action).await;
    assert!(why.contains("does not have"), "{why}");
    assert_eq!(server.at("refs/heads/mine"), theirs);
}

#[tokio::test]
async fn a_branch_behind_moves_forward_and_uncommitted_work_stays() {
    let world = World::new();
    let me = &world.me;
    world
        .colleague
        .git(&["push", "-q", "origin", "main:refs/heads/other"]);
    me.git(&["fetch", "-q"]);
    me.git(&["branch", "-q", "--track", "other", "origin/other"]);
    let newest = world.colleague_pushes("main", "a.txt", "a\n");
    world
        .colleague
        .git(&["push", "-q", "origin", "HEAD:refs/heads/other"]);
    me.git(&["fetch", "-q"]);
    me.write("base.txt", "one\ntwo\nthree\nfour\nmine\n");
    me.write("notes.txt", "untracked\n");
    let sync = compared(&world).await;
    assert_eq!(names(&sync.branches, State::Behind), ["main", "other"]);

    // The one that is not checked out: nothing in the folder moves.
    let (kind, action) = way(row(&sync.branches, "other"), "Catch Up");
    let files = me.git(&["status", "--porcelain"]);
    let plan = world.look(&kind, action).await;
    assert_eq!(plan.preview.care, Care::Safe);
    plan.run().await.unwrap();
    assert_eq!(me.at("refs/heads/other"), newest);
    assert_eq!(me.git(&["status", "--porcelain"]), files);

    // The one that is checked out: its files move, the changes stay.
    let (kind, action) = way(row(&sync.branches, "main"), "Catch Up");
    world.run(&kind, action).await.unwrap();
    assert_eq!(me.head(), newest);
    assert_eq!(me.read("base.txt"), "one\ntwo\nthree\nfour\nmine\n");
    assert_eq!(me.read("notes.txt"), "untracked\n");
    assert_eq!(me.read("a.txt"), "a\n");
}

#[tokio::test]
async fn catching_up_stops_where_it_would_touch_uncommitted_or_own_work() {
    let world = World::new();
    let me = &world.me;
    world.colleague_pushes("main", "base.txt", "theirs\n");
    me.git(&["fetch", "-q"]);
    me.write("base.txt", "mine\n");
    me.write(".git/info/exclude", "secret.env\n");
    let state = me.state();
    let request = json!({ "name": "main" });
    let why = world.blocked("forwardBranch", request.clone()).await;
    assert!(why.contains("base.txt"), "{why}");
    assert_eq!(me.state(), state);

    // An ignored file Git would replace without a word.
    me.git(&["checkout", "-q", "--", "base.txt"]);
    me.write("secret.env", "mine\n");
    world.colleague_pushes("main", "secret.env", "theirs\n");
    me.git(&["fetch", "-q"]);
    let why = world.blocked("forwardBranch", request.clone()).await;
    assert!(why.contains("secret.env"), "{why}");
    assert_eq!(me.read("secret.env"), "mine\n");

    // Commits of one's own are never skipped.
    std::fs::remove_file(me.0.join("secret.env")).unwrap();
    let mine = me.commit("mine.txt", "mine\n", "Mine");
    let why = world.blocked("forwardBranch", request).await;
    assert!(why.contains("cannot simply move forward"), "{why}");
    assert_eq!(me.head(), mine);
}

#[tokio::test]
async fn catching_up_is_off_if_the_server_moved_on_since_it_was_shown() {
    let world = World::new();
    let me = &world.me;
    world
        .colleague
        .git(&["push", "-q", "origin", "main:refs/heads/other"]);
    me.git(&["fetch", "-q"]);
    me.git(&["branch", "-q", "--track", "other", "origin/other"]);
    world.colleague_pushes("other", "a.txt", "a\n");
    me.git(&["fetch", "-q"]);
    let old = me.at("refs/heads/other");
    let sync = compared(&world).await;
    let (kind, action) = way(row(&sync.branches, "other"), "Catch Up");
    let plan = world.look(&kind, action).await;
    world.colleague_pushes("other", "b.txt", "b\n");
    is_changed(plan.run().await);
    assert_eq!(me.at("refs/heads/other"), old);
}

#[tokio::test]
async fn a_branch_deleted_on_the_server_can_be_deleted_here_and_is_kept() {
    let world = World::new();
    let (me, colleague) = (&world.me, &world.colleague);
    colleague.git(&["push", "-q", "origin", "main:refs/heads/done"]);
    me.git(&["fetch", "-q"]);
    me.git(&["switch", "-q", "--track", "origin/done"]);
    let work = me.commit("d.txt", "d\n", "Work");
    me.git(&["push", "-q"]);
    me.git(&["switch", "-q", "main"]);
    colleague.git(&["push", "-q", "origin", "--delete", "done"]);
    // Nothing was fetched since: here the copy of the server's branch is still there.
    assert_eq!(me.at("refs/remotes/origin/done"), work);
    let sync = compared(&world).await;
    assert_eq!(
        text(&sync.branches, State::Gone),
        "1 branch was deleted on the server"
    );
    let (kind, action) = way(row(&sync.branches, "done"), "Delete Here");
    assert_eq!(kind, "deleteBranch");
    let plan = world.look(&kind, action).await;
    // Its commits are in no stage, so the name is typed, and the last commit is kept.
    assert_eq!(plan.preview.care, Care::Danger);
    let done = plan.run().await.unwrap();
    assert!(me
        .try_git(&["rev-parse", "--verify", "refs/heads/done"])
        .is_err());
    let kept = done.text.split('`').find(|part| part.starts_with("refs/"));
    assert_eq!(me.at(kept.unwrap()), work);

    // The branch one is on is not deleted from under one.
    colleague.git(&["push", "-q", "origin", "main:refs/heads/here"]);
    me.git(&["fetch", "-q"]);
    me.git(&["switch", "-q", "--track", "origin/here"]);
    colleague.git(&["push", "-q", "origin", "--delete", "here"]);
    let sync = compared(&world).await;
    let here = row(&sync.branches, "here");
    assert_eq!(here.ways, []);
    assert!(here.note.as_deref().unwrap().contains("Switch"));
}

#[tokio::test]
async fn the_way_back_a_tag_step_shows_works_as_typed() {
    let world = with_tags();
    let me = &world.me;
    let missing = |name: &str| me.try_git(&["rev-parse", "--verify", name]).is_err();

    // A tag taken from the server is deleted again.
    let sync = compared(&world).await;
    let (kind, action) = way(row(&sync.tags, "0.3.0"), "Fetch");
    let plan = world.look(&kind, action).await;
    let undo = plan.preview.undo.clone();
    plan.run().await.unwrap();
    take_back(me, undo.as_ref());
    assert!(missing("refs/tags/0.3.0"));

    // A plain tag that was replaced by the one of the server: the name is taken by then.
    let mine = me.at("refs/tags/moved");
    let (kind, action) = way(row(&sync.tags, "moved"), "Use the Server's");
    let plan = world.look(&kind, action.clone()).await;
    let undo = plan.preview.undo.clone();
    plan.run().await.unwrap();
    assert_ne!(me.at("refs/tags/moved"), mine);
    take_back(me, undo.as_ref());
    assert_eq!(me.at("refs/tags/moved"), mine);

    // One with a message of its own comes back as that tag, not as a plain one on its commit.
    me.git(&["tag", "--force", "--annotate", "--message", "Mine", "moved"]);
    let (mine, commit) = (me.at("refs/tags/moved"), me.at("moved^{commit}"));
    assert_ne!(mine, commit);
    let plan = world.look(&kind, action).await;
    let undo = plan.preview.undo.clone();
    plan.run().await.unwrap();
    take_back(me, undo.as_ref());
    assert_eq!(me.at("refs/tags/moved"), mine);
    assert_eq!(
        me.git(&["tag", "--list", "--format=%(contents:subject)", "moved"]),
        "Mine"
    );

    // A deleted tag is made again as it was, with or without a message.
    me.git(&["tag", "plain"]);
    for name in ["plain", "1.0.0"] {
        let before = me.at(&format!("refs/tags/{name}"));
        let plan = world.look("deleteTag", json!({ "name": name })).await;
        let undo = plan.preview.undo.clone();
        plan.run().await.unwrap();
        assert!(missing(&format!("refs/tags/{name}")));
        take_back(me, undo.as_ref());
        assert_eq!(me.at(&format!("refs/tags/{name}")), before, "{name}");
    }
    let said = me.git(&["tag", "--list", "--format=%(contents:subject)", "1.0.0"]);
    assert_eq!(said, "First of all");

    // What went to the server is out in the world: no way back is promised.
    let plan = world.look("pushTag", json!({ "name": "1.0.0" })).await;
    assert_eq!(plan.preview.undo, None);
}

#[tokio::test]
async fn the_way_back_a_branch_step_shows_works_as_typed() {
    let world = World::new();
    let me = &world.me;
    world
        .colleague
        .git(&["push", "-q", "origin", "main:refs/heads/other"]);
    me.git(&["fetch", "-q"]);
    me.git(&["branch", "-q", "--track", "other", "origin/other"]);
    let old = me.head();
    world.colleague_pushes("main", "a.txt", "a\n");
    world
        .colleague
        .git(&["push", "-q", "origin", "HEAD:refs/heads/other"]);
    world.colleague_pushes("theirs", "t.txt", "t\n");
    me.write("base.txt", "one\ntwo\nthree\nfour\nmine\n");
    let sync = compared(&world).await;

    // A branch taken from the server is deleted again, and nothing else with it.
    let (kind, action) = way(row(&sync.branches, "theirs"), "Fetch");
    let plan = world.look(&kind, action).await;
    let undo = plan.preview.undo.clone();
    plan.run().await.unwrap();
    take_back(me, undo.as_ref());
    assert!(me
        .try_git(&["rev-parse", "--verify", "refs/heads/theirs"])
        .is_err());

    // Caught up and back, for a branch that is not checked out and for the one that is.
    me.git(&["fetch", "-q"]);
    let sync = compared(&world).await;
    for name in ["other", "main"] {
        let (kind, action) = way(row(&sync.branches, name), "Catch Up");
        let plan = world.look(&kind, action).await;
        let undo = plan.preview.undo.clone();
        plan.run().await.unwrap();
        assert_ne!(me.at(&format!("refs/heads/{name}")), old);
        take_back(me, undo.as_ref());
        assert_eq!(me.at(&format!("refs/heads/{name}")), old, "{name}");
    }
    assert_eq!(me.branch(), "main");
    assert_eq!(me.read("base.txt"), "one\ntwo\nthree\nfour\nmine\n");
    assert!(!me.has("a.txt"));

    // What went to the server is out in the world: no way back is promised.
    me.git(&["branch", "-q", "mine"]);
    let plan = world.look("pushBranch", json!({ "name": "mine" })).await;
    assert_eq!(plan.preview.undo, None);
}
