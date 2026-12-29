//! Made-up repositories on disk.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub fn git(folder: &Path, arguments: &[&str]) {
    let nothing = folder.join("no-such-configuration");
    let run = Command::new("git")
        .arg("-C")
        .arg(folder)
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
        .args(["-c", "core.autocrlf=false", "-c", "init.templateDir="])
        .args(arguments)
        .env("GIT_CONFIG_GLOBAL", &nothing)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    let error = String::from_utf8_lossy(&run.stderr);
    assert!(run.status.success(), "{arguments:?}: {error}");
}

pub fn write(folder: &Path, path: &str, text: &str) {
    let path = folder.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

pub fn repo(work: &Path, project: &str, files: &[(&str, &str)], tags: &[&str]) -> PathBuf {
    let folder = project
        .split('/')
        .fold(work.to_owned(), |to, part| to.join(part));
    fs::create_dir_all(&folder).unwrap();
    git(&folder, &["init", "--quiet", "--initial-branch=main"]);
    let address = format!("git@git.example.com:{project}.git");
    git(&folder, &["remote", "add", "origin", &address]);
    for (path, text) in files {
        write(&folder, path, text);
    }
    git(&folder, &["add", "."]);
    git(&folder, &["commit", "--quiet", "-m", "First"]);
    for tag in tags {
        git(&folder, &["tag", tag]);
    }
    folder
}
