//! A server, a user and a colleague, each with a repository in a temporary folder.
#![allow(dead_code, reason = "every test file uses a part of it")]
#![allow(
    clippy::unwrap_used,
    reason = "a failed setup step should fail the test"
)]

use codevello_git::{Desk, Done, GitError, Plan, Status, Store};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use tempfile::TempDir;

/// Settings of nobody: what is set on the machine must not decide how a test ends.
fn isolate() {
    static HOME: OnceLock<TempDir> = OnceLock::new();
    HOME.get_or_init(|| {
        let home = tempfile::tempdir().unwrap();
        let global = home.path().join("gitconfig");
        let settings = "[user]\n\tname = Jo Doe\n\temail = jo.doe@example.com\n\
                        [init]\n\tdefaultBranch = main\n[core]\n\tautocrlf = false\n\
                        [commit]\n\tgpgSign = false\n[tag]\n\tgpgSign = false\n\
                        [advice]\n\tdetachedHead = false\n";
        fs::write(&global, settings).unwrap();
        fs::write(home.path().join("nothing"), "").unwrap();
        std::env::set_var("GIT_CONFIG_GLOBAL", &global);
        std::env::set_var("GIT_CONFIG_SYSTEM", home.path().join("nothing"));
        for name in ["GIT_SSH_COMMAND", "GIT_SSH", "GIT_ASKPASS", "GIT_DIR"] {
            std::env::remove_var(name);
        }
        home
    });
}

/// A checkout, driven by plain Git.
pub struct Checkout(pub PathBuf);

impl Checkout {
    pub fn try_git(&self, arguments: &[&str]) -> Result<String, String> {
        let run = Command::new("git")
            .arg("-C")
            .arg(&self.0)
            .args(arguments)
            .env("GIT_EDITOR", ":")
            .output()
            .unwrap();
        if run.status.success() {
            Ok(String::from_utf8(run.stdout).unwrap().trim_end().to_owned())
        } else {
            Err(String::from_utf8_lossy(&run.stderr).into_owned())
        }
    }

    pub fn git(&self, arguments: &[&str]) -> String {
        self.try_git(arguments)
            .unwrap_or_else(|why| panic!("git {arguments:?}: {why}"))
    }

    pub fn write(&self, file: &str, text: &str) {
        let path = self.0.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    pub fn read(&self, file: &str) -> String {
        fs::read_to_string(self.0.join(file)).unwrap()
    }

    pub fn has(&self, file: &str) -> bool {
        self.0.join(file).exists()
    }

    pub fn commit(&self, file: &str, text: &str, message: &str) -> String {
        self.write(file, text);
        self.git(&["add", "--", file]);
        self.git(&["commit", "-q", "-m", message]);
        self.head()
    }

    pub fn head(&self) -> String {
        self.git(&["rev-parse", "HEAD"])
    }

    pub fn at(&self, name: &str) -> String {
        self.git(&["rev-parse", "--verify", name])
    }

    pub fn branch(&self) -> String {
        self.git(&["branch", "--show-current"])
    }

    /// Everything a user could lose: branches, tags, the stash and uncommitted files.
    pub fn state(&self) -> String {
        [
            self.git(&["for-each-ref", "refs/heads", "refs/tags", "refs/stash"]),
            self.git(&["status", "--porcelain=v2", "--ignored"]),
            self.branch(),
            self.git(&["diff", "HEAD"]),
        ]
        .join("\n")
    }

    pub fn hook(&self, name: &str, script: &str) {
        let path = self.0.join(".git/hooks").join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
}

pub struct World {
    pub dir: TempDir,
    pub me: Checkout,
    pub colleague: Checkout,
    pub server: Checkout,
}

impl World {
    /// `main` with one commit, on the server and in both checkouts.
    pub fn new() -> Self {
        Self::with_stages(&[])
    }

    /// The same with more long-lived branches on the server.
    pub fn with_stages(stages: &[&str]) -> Self {
        isolate();
        let dir = tempfile::tempdir().unwrap();
        // The real path: on macOS the temporary folder is a link, on Windows a short name.
        let root = dunce(dir.path());
        let root = Checkout(root);
        root.git(&["init", "-q", "--bare", "server.git"]);
        let server = Checkout(root.0.join("server.git"));
        server.git(&["config", "receive.advertisePushOptions", "true"]);
        root.git(&["clone", "-q", "server.git", "colleague"]);
        let colleague = Checkout(root.0.join("colleague"));
        colleague.commit("base.txt", "one\ntwo\nthree\nfour\nfive\n", "Start");
        colleague.git(&["push", "-q", "origin", "main"]);
        for stage in stages {
            let to = format!("main:refs/heads/{stage}");
            colleague.git(&["push", "-q", "origin", &to]);
        }
        colleague.git(&["fetch", "-q"]);
        root.git(&["clone", "-q", "server.git", "me"]);
        let me = Checkout(root.0.join("me"));
        Self {
            dir,
            me,
            colleague,
            server,
        }
    }

    /// The colleague commits to a branch of the server.
    pub fn colleague_pushes(&self, branch: &str, file: &str, text: &str) -> String {
        let remote = format!("origin/{branch}");
        self.colleague.git(&["fetch", "-q"]);
        let start = if self
            .colleague
            .try_git(&["rev-parse", "--verify", &remote])
            .is_ok()
        {
            remote
        } else {
            "origin/main".to_owned()
        };
        self.colleague.git(&["switch", "-q", "--detach", &start]);
        let commit = self.colleague.commit(file, text, &format!("Change {file}"));
        let to = format!("HEAD:refs/heads/{branch}");
        self.colleague.git(&["push", "-q", "origin", &to]);
        commit
    }

    pub fn store(&self) -> Store {
        Store::new(&self.dir.path().join("config"))
    }

    pub async fn desk(&self) -> Desk {
        Desk::open(&self.me.0, &self.store()).await.unwrap()
    }

    pub async fn status(&self) -> Status {
        self.desk().await.status().await.unwrap()
    }

    pub async fn prepare(&self, kind: &str, request: Value) -> Result<Plan, GitError> {
        let plan = self.desk().await.prepare(kind, request).await?;
        Ok(plan.expect("a known kind"))
    }

    /// Looks at a change that can be done.
    pub async fn look(&self, kind: &str, request: Value) -> Plan {
        let plan = self.prepare(kind, request).await.unwrap();
        assert_eq!(plan.preview.blocked, None);
        plan
    }

    pub async fn run(&self, kind: &str, request: Value) -> Result<Done, GitError> {
        self.look(kind, request).await.run().await
    }

    /// Why a change cannot be done, said in the preview or instead of it.
    pub async fn blocked(&self, kind: &str, request: Value) -> String {
        match self.prepare(kind, request).await {
            Ok(plan) => plan.preview.blocked.expect("blocked"),
            Err(error) => error.to_string(),
        }
    }

    pub async fn choose(&self, stages: &[&str], start: &str) {
        let strategy = json!({
            "kind": "stages", "name": "Ours", "stages": stages, "startFrom": start,
        });
        let request = json!({ "strategy": strategy, "origin": "private" });
        self.run("saveStrategy", request).await.unwrap();
    }
}

fn dunce(path: &Path) -> PathBuf {
    let real = fs::canonicalize(path).unwrap();
    match real.to_str().and_then(|text| text.strip_prefix(r"\\?\")) {
        Some(short) => PathBuf::from(short),
        None => real,
    }
}
