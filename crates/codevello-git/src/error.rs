//! What can go wrong, in words that name the next step.

use thiserror::Error;

/// What Git said is kept to this many characters.
const MAX_SAID: usize = 1_500;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum GitError {
    #[error("Git is not installed or not on the PATH. Install it and start the editor again.")]
    NotInstalled,
    #[error("Git 2.26 or newer is needed for this.")]
    TooOld,
    #[error("This folder is not in a Git repository.")]
    NotARepository,
    #[error("Git does not trust this repository, because its folder belongs to another user. If you do: git config --global --add safe.directory \"{0}\"")]
    Untrusted(String),
    #[error("Git took longer than {0} seconds and was stopped.")]
    TooSlow(u64),
    /// The server asked who this is and got no answer it accepts.
    #[error("{0}")]
    SignedOut(String),
    #[error("{0}")]
    Offline(String),
    #[error("{0}")]
    Forbidden(String),
    /// Something is no longer as it was shown.
    #[error("{0}")]
    Changed(String),
    #[error("{0}")]
    Blocked(String),
    /// A request that makes no sense, such as a name no branch can have.
    #[error("{0}")]
    Invalid(String),
    #[error("{0}")]
    Failed(String),
}

impl GitError {
    /// Tells an editor the cases apart.
    pub fn reason(&self) -> &'static str {
        match self {
            Self::NotInstalled | Self::TooOld => "no_git",
            Self::NotARepository => "no_repository",
            Self::Untrusted(_) => "untrusted",
            Self::TooSlow(_) => "too_slow",
            Self::SignedOut(_) => "signed_out",
            Self::Offline(_) => "offline",
            Self::Forbidden(_) => "forbidden",
            Self::Changed(_) => "changed",
            Self::Blocked(_) => "blocked",
            Self::Invalid(_) => "invalid",
            Self::Failed(_) => "failed",
        }
    }
}

/// What Git printed, fit to be shown: without progress, hints and the credentials an address
/// may carry.
pub(crate) fn said(text: &str) -> String {
    let lines = text
        .lines()
        .map(|line| line.rsplit('\r').next().unwrap_or(line).trim_end())
        .filter(|line| !line.is_empty() && !line.starts_with("hint:"));
    let text = lines.collect::<Vec<_>>().join("\n");
    let text = without_credentials(&text);
    let skip = text.chars().count().saturating_sub(MAX_SAID);
    text.chars().skip(skip).collect()
}

/// `https://user:token@host` becomes `https://host`.
pub(crate) fn without_credentials(text: &str) -> String {
    let mut clean = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("://") {
        let (before, after) = rest.split_at(at + 3);
        clean.push_str(before);
        let end = after
            .find(|c: char| c == '/' || c.is_whitespace() || c == '\'' || c == '"')
            .unwrap_or(after.len());
        rest = after[..end].rfind('@').map_or(after, |at| &after[at + 1..]);
    }
    clean + rest
}

/// Why a command that talks to a server failed.
pub(crate) fn from_server(complaint: &str) -> GitError {
    let low = complaint.to_lowercase();
    let any = |words: &[&str]| words.iter().any(|word| low.contains(word));
    let said = said(complaint);
    if any(&["host key verification failed"]) {
        return GitError::SignedOut(format!(
            "The key of the server is not known on this machine, or it changed. Connect once \
             with `ssh` in a terminal and compare the key.\n{said}"
        ));
    }
    if any(&[
        "could not resolve host",
        "connection refused",
        "connection timed out",
        "operation timed out",
        "network is unreachable",
        "no route to host",
        "failed to connect",
        "couldn't connect",
        "connection closed by",
        "does not appear to be a git repository",
    ]) {
        return GitError::Offline(format!(
            "The server could not be reached. Is the network or the VPN on?\n{said}"
        ));
    }
    if any(&[
        "ssl certificate problem",
        "certificate verification failed",
        "schannel",
    ]) {
        return GitError::Failed(format!(
            "Git does not trust the certificate of the server. If your organisation has its own \
             authority, tell Git where its certificate is with `http.sslCAInfo`.\n{said}"
        ));
    }
    if any(&[
        "authentication failed",
        "could not read username",
        "could not read password",
        "terminal prompts disabled",
        "access denied",
        "permission denied (",
        "invalid credentials",
        "returned error: 401",
    ]) {
        return GitError::SignedOut(format!(
            "The server did not accept your sign-in. With ssh, check that your key is loaded \
             (`ssh-add -l`). With https, run `git fetch` once in a terminal, so that Git can ask \
             and remember.\n{said}"
        ));
    }
    if any(&[
        "not allowed to",
        "protected branch",
        "hook declined",
        "returned error: 403",
        "permission to",
        "you don't have permission",
        "could not be found or you don't have",
    ]) {
        return GitError::Forbidden(format!("The server refused it.\n{said}"));
    }
    GitError::Failed(format!("Git could not do it.\n{said}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credentials_in_an_address_are_never_shown() {
        let text = "fatal: 'https://me:s3cret@git.example.com/a/b.git' and https://t@h/x, mail a@b";
        let clean = without_credentials(text);
        assert_eq!(
            clean,
            "fatal: 'https://git.example.com/a/b.git' and https://h/x, mail a@b"
        );
    }

    #[test]
    fn failures_of_a_server_are_told_apart() {
        let reason = |text| from_server(text).reason();
        assert_eq!(
            reason("git@git.example.com: Permission denied (publickey).\nfatal: Could not read from remote repository."),
            "signed_out"
        );
        assert_eq!(
            reason("fatal: could not read Username for 'https://git.example.com': terminal prompts disabled"),
            "signed_out"
        );
        assert_eq!(
            reason("ssh: Could not resolve hostname git.example.com"),
            "offline"
        );
        assert_eq!(
            reason("remote: GitLab: You are not allowed to push code to protected branches on this project."),
            "forbidden"
        );
    }
}
