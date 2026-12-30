//! The servers a user is signed in to, and which of them a remote means.

use crate::address::Address;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

/// In the user's configuration directory. Holds addresses, never a token.
pub const SERVERS_FILE: &str = "gitlab.json";
const MAX_FILE_BYTES: u64 = 256 * 1024;

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Servers {
    /// The one signed in to last comes first.
    #[serde(default)]
    pub servers: Vec<KnownServer>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KnownServer {
    pub url: String,
    /// Other names of this server in remotes for SSH.
    #[serde(default)]
    pub remotes: Vec<String>,
}

/// Where a remote leads. What may be secret in its address is gone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Remote {
    pub host: String,
    pub path: String,
    pub is_ssh: bool,
}

impl Servers {
    /// Reads the list in the user's configuration directory; empty if there is none.
    pub fn read(dir: &Path) -> Self {
        let path = dir.join(SERVERS_FILE);
        let small = fs::metadata(&path).is_ok_and(|file| file.len() <= MAX_FILE_BYTES);
        let text = small.then(|| fs::read(&path).ok()).flatten();
        text.and_then(|text| serde_json::from_slice(&text).ok())
            .unwrap_or_default()
    }

    /// The servers these remotes mean, each with the path of the project there.
    pub fn meant_by(&self, remotes: &[Remote]) -> Vec<(Address, String)> {
        let pairs = (remotes.iter())
            .flat_map(|remote| self.servers.iter().map(move |known| (remote, known)));
        let found = pairs.filter_map(|(remote, known)| {
            let address = Address::parse(&known.url).ok()?;
            let path = known.path_of(&address, remote)?;
            Some((address, path))
        });
        found.collect()
    }
}

impl KnownServer {
    /// The path of the project a remote names, if it is on this server.
    fn path_of(&self, address: &Address, remote: &Remote) -> Option<String> {
        if remote.is_ssh {
            let named = remote.host == address.bare_host() || self.remotes.contains(&remote.host);
            return named.then(|| remote.path.clone());
        }
        if remote.host != address.host() {
            return None;
        }
        let below = address.path();
        if below.is_empty() {
            return Some(remote.path.clone());
        }
        let path = remote.path.strip_prefix(below)?.strip_prefix('/')?;
        Some(path.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use codevello_gitlab::repos::Project;

    fn on(server: &str, aliases: &[&str], remote: &str) -> Option<String> {
        let address = Address::parse(server).unwrap();
        let known = KnownServer {
            url: address.url().to_owned(),
            remotes: aliases.iter().map(|&alias| alias.to_owned()).collect(),
        };
        let servers = Servers {
            servers: vec![known],
        };
        let Project { host, path } = Project::from_address(remote).unwrap();
        let is_ssh = !remote.starts_with("http");
        let mut meant = servers.meant_by(&[Remote { host, path, is_ssh }]);
        meant.pop().map(|(_, path)| path)
    }

    #[test]
    fn a_remote_is_matched_with_the_server_it_means() {
        let app = Some("platform/app".to_owned());
        let plain = "https://git.example.com";
        assert_eq!(
            on(plain, &[], "https://git.example.com/platform/app.git"),
            app
        );
        assert_eq!(on(plain, &[], "git@git.example.com:platform/app.git"), app);
        let port = "ssh://git@git.example.com:2222/platform/app.git";
        assert_eq!(on(plain, &[], port), app);
        assert_eq!(on("https://git.example.com:8443", &[], port), app);
        let other = "git@ssh.example.com:platform/app.git";
        assert_eq!(on(plain, &[], other), None);
        assert_eq!(on(plain, &["ssh.example.com"], other), app);
    }

    #[test]
    fn below_a_path_only_web_addresses_carry_it() {
        let app = Some("platform/app".to_owned());
        let below = "https://example.com/gitlab";
        assert_eq!(
            on(below, &[], "https://example.com/gitlab/platform/app.git"),
            app
        );
        assert_eq!(on(below, &[], "git@example.com:platform/app.git"), app);
        assert_eq!(on(below, &[], "https://example.com/platform/app.git"), None);
        assert_eq!(
            on(below, &[], "https://example.com/gitlab2/platform/app.git"),
            None
        );
    }

    #[test]
    fn another_host_or_port_is_another_server() {
        let plain = "https://git.example.com";
        for remote in [
            "https://git.example.com.evil.example/platform/app.git",
            "https://git.example.com:8443/platform/app.git",
        ] {
            assert_eq!(on(plain, &["evil.example"], remote), None, "{remote}");
        }
    }
}
