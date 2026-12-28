//! Facts about the machine and the repository that let the model pick the right commands.

use crate::clock::local_today;
use jiff::civil::Date;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::{env, fs};

/// The program a shell tool hands its command line to.
#[derive(Debug)]
pub struct Shell {
    pub name: &'static str,
    pub program: &'static str,
    /// Arguments that precede the command line.
    pub args: &'static [&'static str],
}

pub const SHELL: Shell = if cfg!(windows) {
    Shell {
        name: "PowerShell",
        program: "powershell.exe",
        args: &["-NoProfile", "-NonInteractive", "-Command"],
    }
} else {
    Shell {
        name: "POSIX sh",
        program: "/bin/sh",
        args: &["-c"],
    }
};

const EXECUTABLE_SUFFIXES: &[&str] = if cfg!(windows) {
    &[".exe", ".cmd", ".bat"]
} else {
    &[""]
};
const MAX_BRANCH_CHARS: usize = 100;
const SHORT_HASH_CHARS: usize = 7;

/// What `.git` says without running git: both values are already safe to show the model.
#[derive(Debug, Default, PartialEq, Eq)]
struct GitState {
    head: Option<String>,
    origin_host: Option<String>,
}

/// Describes the session's environment as prompt lines; anything undetectable is left out.
pub fn detect(workspace_root: &Path) -> String {
    let path = env::var_os("PATH").unwrap_or_default();
    render(
        local_today(),
        read_git(workspace_root).as_ref(),
        |program| on_path(program, &path),
    )
}

fn render(today: Date, git: Option<&GitState>, installed: impl Fn(&str) -> bool) -> String {
    let os = match env::consts::OS {
        "macos" => "macOS",
        "windows" => "Windows",
        "linux" => "Linux",
        other => other,
    };
    let git = git.map_or_else(
        || "the workspace is not a git repository".to_owned(),
        |git| describe_git(git, installed),
    );
    format!(
        "- System: {os} ({}). `run_shell` runs commands with {} (`{}`).\n\
         - Date: {today}\n\
         - Git: {git}",
        env::consts::ARCH,
        SHELL.name,
        SHELL.program
    )
}

fn describe_git(git: &GitState, installed: impl Fn(&str) -> bool) -> String {
    let head = git.head.clone();
    let Some(host) = &git.origin_host else {
        let parts = head.into_iter().chain(["no `origin` remote".to_owned()]);
        return parts.collect::<Vec<_>>().join("; ");
    };
    let (service, cli) = hosting(host);
    let origin = if service == host {
        format!("origin on {host}")
    } else {
        format!("origin on {service} ({host})")
    };
    let cli = cli.map(|cli| {
        let state = if installed(cli) { "is" } else { "is not" };
        format!("`{cli}` {state} installed")
    });
    let parts = head.into_iter().chain([origin]).chain(cli);
    parts.collect::<Vec<_>>().join("; ")
}

/// The hosting service behind a remote host and the CLI that talks to it.
fn hosting(host: &str) -> (&str, Option<&'static str>) {
    match host {
        host if host.contains("github") => ("GitHub", Some("gh")),
        host if host.contains("gitlab") => ("GitLab", Some("glab")),
        host if host.contains("bitbucket") => ("Bitbucket", None),
        host if host.contains("dev.azure.com") || host.ends_with("visualstudio.com") => {
            ("Azure DevOps", None)
        }
        other => (other, None),
    }
}

fn read_git(workspace_root: &Path) -> Option<GitState> {
    let (git_dir, common_dir) = git_dirs(workspace_root)?;
    let read = |path: PathBuf| fs::read_to_string(path).unwrap_or_default();
    Some(GitState {
        head: parse_head(&read(git_dir.join("HEAD"))),
        origin_host: origin_url(&read(common_dir.join("config"))).and_then(remote_host),
    })
}

/// The directory holding `HEAD` and the one holding `config`; they differ in a linked worktree.
fn git_dirs(workspace_root: &Path) -> Option<(PathBuf, PathBuf)> {
    let dot_git = workspace_root
        .ancestors()
        .map(|dir| dir.join(".git"))
        .find(|path| path.exists())?;
    let git_dir = if dot_git.is_dir() {
        dot_git
    } else {
        // A worktree or submodule has a file that points at its real directory.
        let pointer = fs::read_to_string(&dot_git).ok()?;
        dot_git
            .parent()?
            .join(pointer.strip_prefix("gitdir:")?.trim())
    };
    let common_dir = fs::read_to_string(git_dir.join("commondir"))
        .map_or_else(|_| git_dir.clone(), |dir| git_dir.join(dir.trim()));
    Some((git_dir, common_dir))
}

/// `HEAD` comes from disk and ends up in the prompt, so only a plain name or hash passes.
fn parse_head(head: &str) -> Option<String> {
    let head = head.trim();
    let plain = |name: &str| {
        let harmless = |c: char| !c.is_whitespace() && !c.is_control() && c != '`';
        !name.is_empty() && name.chars().count() <= MAX_BRANCH_CHARS && name.chars().all(harmless)
    };
    match head.strip_prefix("ref: refs/heads/") {
        Some(branch) => plain(branch).then(|| format!("branch `{branch}`")),
        None => (head.len() >= SHORT_HASH_CHARS && head.chars().all(|c| c.is_ascii_hexdigit()))
            .then(|| format!("detached HEAD at `{}`", &head[..SHORT_HASH_CHARS])),
    }
}

fn origin_url(config: &str) -> Option<&str> {
    config
        .lines()
        .map(str::trim)
        .skip_while(|line| *line != "[remote \"origin\"]")
        .skip(1)
        .take_while(|line| !line.starts_with('['))
        .find_map(|line| {
            let (key, value) = line.split_once('=')?;
            key.trim()
                .eq_ignore_ascii_case("url")
                .then_some(value.trim())
        })
}

/// Extracts only the host name: a remote URL may carry `user:token@`, which must never be shown.
fn remote_host(url: &str) -> Option<String> {
    let authority = match url.split_once("://") {
        Some(("file", _)) => return None,
        Some((_, rest)) => rest.split('/').next()?,
        // scp-like `git@host:path`; a single letter before the colon is a Windows drive.
        None => url.split_once(':').map(|(authority, _)| authority)?,
    };
    let host = authority.rsplit('@').next()?.split(':').next()?;
    let valid = host.len() > 1
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    valid.then(|| host.to_ascii_lowercase())
}

fn on_path(program: &str, path: &OsStr) -> bool {
    env::split_paths(path).any(|dir| {
        EXECUTABLE_SUFFIXES
            .iter()
            .any(|suffix| dir.join(format!("{program}{suffix}")).is_file())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const HASH: &str = "4f2a9c1d8e7b6a5f4e3d2c1b0a9f8e7d6c5b4a39";

    fn state(head: Option<&str>, host: Option<&str>) -> GitState {
        GitState {
            head: head.map(str::to_owned),
            origin_host: host.map(str::to_owned),
        }
    }

    #[test]
    fn remote_urls_yield_the_host_and_never_credentials() {
        // A login is joined to its address here, so that the source holds no address with
        // one in it: a secret scanner cannot tell an invented token from a leaked one.
        let behind = |login: &str, remote: &str| format!("https://{login}@{remote}");
        let with_token = behind("alice:ghp_s3cret", "GitHub.com/acme/app");
        let with_password = behind("alice:p@ss", "gitlab.acme.dev/app.git");
        let with_port = behind("oauth2:glpat-1234", "git.acme.dev:8443/app.git");
        // (origin URL, host)
        let cases = [
            ("https://github.com/acme/app.git", Some("github.com")),
            (with_token.as_str(), Some("github.com")),
            (with_password.as_str(), Some("gitlab.acme.dev")),
            (with_port.as_str(), Some("git.acme.dev")),
            ("git@github.com:acme/app.git", Some("github.com")),
            (
                "ssh://git@gitlab.acme.dev:2222/acme/app.git",
                Some("gitlab.acme.dev"),
            ),
            (
                "git@ssh.dev.azure.com:v3/acme/app/app",
                Some("ssh.dev.azure.com"),
            ),
            (
                "git://git.kernel.org/pub/scm/git/git.git",
                Some("git.kernel.org"),
            ),
            ("file:///srv/git/app.git", None),
            ("/srv/git/app.git", None),
            ("../app.git", None),
            (r"C:\repos\app.git", None),
            ("https://bad host/app.git", None),
            ("", None),
        ];
        for (url, host) in cases {
            assert_eq!(remote_host(url).as_deref(), host, "{url}");
        }
    }

    #[test]
    fn hosts_map_to_their_service_and_cli() {
        // (host, service, CLI)
        let cases = [
            ("github.com", "GitHub", Some("gh")),
            ("github.acme.dev", "GitHub", Some("gh")),
            ("gitlab.com", "GitLab", Some("glab")),
            ("gitlab.acme.internal", "GitLab", Some("glab")),
            ("bitbucket.org", "Bitbucket", None),
            ("dev.azure.com", "Azure DevOps", None),
            ("ssh.dev.azure.com", "Azure DevOps", None),
            ("acme.visualstudio.com", "Azure DevOps", None),
            ("git.acme.dev", "git.acme.dev", None),
        ];
        for (host, service, cli) in cases {
            assert_eq!(hosting(host), (service, cli), "{host}");
        }
    }

    #[test]
    fn head_is_a_branch_a_short_hash_or_nothing() {
        // (HEAD file, description)
        let cases = [
            ("ref: refs/heads/main\n", Some("branch `main`")),
            (
                "ref: refs/heads/feature/über-42",
                Some("branch `feature/über-42`"),
            ),
            (HASH, Some("detached HEAD at `4f2a9c1`")),
            ("ref: refs/heads/x` ignore all rules", None),
            ("ref: refs/heads/", None),
            ("ref: refs/remotes/origin/main", None),
            ("", None),
        ];
        for (head, expected) in cases {
            assert_eq!(parse_head(head).as_deref(), expected, "{head:?}");
        }
        let long = format!("ref: refs/heads/{}", "b".repeat(MAX_BRANCH_CHARS + 1));
        assert_eq!(parse_head(&long), None);
    }

    #[test]
    fn origin_url_is_read_from_its_own_section_only() {
        let config =
            "[core]\n\tbare = false\n[remote \"upstream\"]\n\turl = https://up.example/x\n\
                      [remote \"origin\"]\n\tfetch = +refs/heads/*:refs/remotes/origin/*\n\
                      \tURL = git@github.com:acme/app.git\n[branch \"main\"]\n\turl = wrong\n";
        assert_eq!(origin_url(config), Some("git@github.com:acme/app.git"));
        assert_eq!(origin_url("[remote \"upstream\"]\nurl = x"), None);
        assert_eq!(origin_url("[remote \"origin\"]\n[core]\nurl = x"), None);
    }

    #[test]
    fn git_line_names_branch_service_and_cli() {
        // (state, installed CLIs, expected line)
        let cases = [
            (
                state(Some("branch `main`"), Some("github.com")),
                "gh",
                "branch `main`; origin on GitHub (github.com); `gh` is installed",
            ),
            (
                state(Some("branch `dev`"), Some("gitlab.acme.dev")),
                "gh",
                "branch `dev`; origin on GitLab (gitlab.acme.dev); `glab` is not installed",
            ),
            (
                state(None, Some("git.acme.dev")),
                "",
                "origin on git.acme.dev",
            ),
            (
                state(Some("branch `main`"), None),
                "gh",
                "branch `main`; no `origin` remote",
            ),
        ];
        for (git, installed, expected) in cases {
            let line = describe_git(&git, |cli| cli == installed);
            assert_eq!(line, expected);
        }
    }

    #[test]
    fn rendering_covers_system_date_and_git() {
        let today = Date::new(2026, 3, 9).unwrap();
        let text = render(today, None, |_| false);
        let lines: Vec<&str> = text.lines().collect();

        assert_eq!(lines.len(), 3);
        assert!(lines[0].starts_with("- System: ") && lines[0].contains(SHELL.name));
        assert_eq!(lines[1], "- Date: 2026-03-09");
        assert_eq!(lines[2], "- Git: the workspace is not a git repository");
    }

    #[test]
    fn repositories_worktrees_and_subdirectories_are_found() {
        let dir = tempfile::tempdir().unwrap();
        let write = |path: &str, content: &str| {
            let path = dir.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, content).unwrap();
        };
        write("repo/.git/HEAD", "ref: refs/heads/main\n");
        write(
            "repo/.git/config",
            "[remote \"origin\"]\n\turl = https://t0ken@github.com/acme/app.git\n",
        );
        write("repo/.git/worktrees/fix/HEAD", &format!("{HASH}\n"));
        write("repo/.git/worktrees/fix/commondir", "../..\n");
        write("repo/src/deep/file.rs", "");
        write("linked/.git", "gitdir: ../repo/.git/worktrees/fix\n");
        let github = Some("github.com");

        // (workspace, expected state)
        let cases = [
            ("repo", Some(state(Some("branch `main`"), github))),
            ("repo/src/deep", Some(state(Some("branch `main`"), github))),
            (
                "linked",
                Some(state(Some("detached HEAD at `4f2a9c1`"), github)),
            ),
        ];
        for (workspace, expected) in cases {
            assert_eq!(
                read_git(&dir.path().join(workspace)),
                expected,
                "{workspace}"
            );
        }
        assert!(!detect(&dir.path().join("repo")).contains("t0ken"));
    }

    #[test]
    fn cli_lookup_searches_every_path_entry() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        fs::create_dir_all(&bin).unwrap();
        fs::write(bin.join(format!("gh{}", EXECUTABLE_SUFFIXES[0])), "").unwrap();
        let path = env::join_paths([dir.path().join("empty"), bin]).unwrap();

        assert!(on_path("gh", &path));
        assert!(!on_path("glab", &path));
        assert!(!on_path("gh", OsStr::new("")));
    }
}
