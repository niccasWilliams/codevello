//! The servers the user is signed in to, and which of them a remote means.

use crate::rpc::RpcError;
use crate::server::{locked, Server};
use codevello_core::fsutil;
use codevello_forge::{Address, Client};
use codevello_gitlab::git::Git;
use codevello_gitlab::repos::{Project, Repo};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex};

/// In the user's configuration directory. Holds addresses, never a token.
const FILE: &str = "gitlab.json";
const MAX_FILE_BYTES: u64 = 256 * 1024;

/// Clients by address, so that what they fetched is kept between two looks.
#[derive(Default)]
pub(crate) struct Gitlab {
    clients: Mutex<HashMap<String, Arc<Client>>>,
    /// Held while the file is read and written again.
    file: Mutex<()>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Record {
    #[serde(default)]
    servers: Vec<Known>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Known {
    url: String,
    /// Other names of this server in remotes for SSH.
    #[serde(default)]
    remotes: Vec<String>,
}

/// Where a remote leads. What may be secret in its address is gone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Remote {
    pub host: String,
    pub path: String,
    pub is_ssh: bool,
}

/// The remotes of the repository at or around `root`, `origin` first.
pub(super) fn remotes(root: &Path) -> Vec<Remote> {
    let git = Git::open(root).or_else(|| Repo::around(root).map(|repo| repo.git));
    let remotes = git.map(|git| git.remotes()).unwrap_or_default();
    remotes
        .iter()
        .filter_map(|one| remote_at(&one.url))
        .collect()
}

/// Where the address of a remote leads, if it names a project on a server.
pub(super) fn remote_at(url: &str) -> Option<Remote> {
    let Project { host, path } = Project::from_address(url)?;
    let is_ssh = !url.trim_start().to_ascii_lowercase().starts_with("http");
    Some(Remote { host, path, is_ssh })
}

fn read(dir: &Path) -> Record {
    let path = dir.join(FILE);
    let small = fs::metadata(&path).is_ok_and(|file| file.len() <= MAX_FILE_BYTES);
    let text = small.then(|| fs::read(&path).ok()).flatten();
    text.and_then(|text| serde_json::from_slice(&text).ok())
        .unwrap_or_default()
}

/// The path of the project a remote names, if it is on this server.
fn path_on(address: &Address, known: &Known, remote: &Remote) -> Option<String> {
    if remote.is_ssh {
        let named = remote.host == address.bare_host() || known.remotes.contains(&remote.host);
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

/// The name of the server the first fitting remote means, without a look at the token.
pub(super) fn known(server: &Server, remotes: &[Remote]) -> Option<String> {
    let record = read(&server.host.paths.user_dir);
    let mut pairs = remotes
        .iter()
        .flat_map(|remote| record.servers.iter().map(move |known| (remote, known)));
    pairs.find_map(|(remote, known)| {
        let address = Address::parse(&known.url).ok()?;
        path_on(&address, known, remote).map(|_| address.name())
    })
}

/// The server and project the first fitting remote means, of those the user is signed in to.
pub(super) async fn matching(
    server: &Arc<Server>,
    remotes: &[Remote],
) -> Result<Option<(Arc<Client>, String)>, RpcError> {
    let record = read(&server.host.paths.user_dir);
    for remote in remotes {
        for known in &record.servers {
            let Ok(address) = Address::parse(&known.url) else {
                continue;
            };
            let Some(path) = path_on(&address, known, remote) else {
                continue;
            };
            if let Some(client) = client(server, address).await? {
                return Ok(Some((client, path)));
            }
        }
    }
    Ok(None)
}

fn store_failed(error: &dyn std::fmt::Display) -> RpcError {
    RpcError::failed(format!(
        "The credential store of the system failed: {error}"
    ))
}

/// The client with the token that is stored now: another window may have changed it.
async fn client(server: &Arc<Server>, address: Address) -> Result<Option<Arc<Client>>, RpcError> {
    let (store, account) = (server.host.secrets.clone(), address.account());
    let token = tokio::task::spawn_blocking(move || store.get_secret(&account)).await;
    let token = token.map_err(|error| store_failed(&error))?;
    let Some(token) = token.map_err(|error| store_failed(&error))? else {
        return Ok(None);
    };
    let url = address.url().to_owned();
    let kept = locked(&server.gitlab.clients).get(&url).cloned();
    if let Some(client) = kept.filter(|client| client.uses(&token)) {
        return Ok(Some(client));
    }
    let client = Client::new(address, &token, server.host.redactor.clone());
    let client = Arc::new(client.map_err(|error| super::refused(&error))?);
    locked(&server.gitlab.clients).insert(url, client.clone());
    Ok(Some(client))
}

fn change(server: &Server, change: impl FnOnce(&mut Record)) -> io::Result<()> {
    let _alone = locked(&server.gitlab.file);
    let dir = &server.host.paths.user_dir;
    let mut record = read(dir);
    change(&mut record);
    fsutil::private_dir(dir)?;
    fsutil::write_private(&dir.join(FILE), &serde_json::to_vec_pretty(&record)?)
}

/// Remembers a server the user signed in to by name.
pub(super) async fn keep(
    server: &Arc<Server>,
    client: Arc<Client>,
    token: String,
    aliases: Vec<String>,
) -> Result<(), RpcError> {
    let (store, account) = (server.host.secrets.clone(), client.address().account());
    let stored = tokio::task::spawn_blocking(move || store.set_secret(&account, &token)).await;
    let stored = stored.map_err(|error| store_failed(&error))?;
    stored.map_err(|error| store_failed(&error))?;
    let url = client.address().url().to_owned();
    let written = change(server, |record| {
        let known = record.servers.iter().find(|known| known.url == url);
        let mut remotes = known.map(|known| known.remotes.clone()).unwrap_or_default();
        remotes.extend(aliases);
        remotes.sort();
        remotes.dedup();
        let known = Known {
            url: url.clone(),
            remotes,
        };
        record.servers.retain(|known| known.url != url);
        // The one signed in to last wins where two fit.
        record.servers.insert(0, known);
    });
    written.map_err(|error| {
        RpcError::failed(format!("The server could not be remembered: {error}"))
    })?;
    locked(&server.gitlab.clients).insert(url, client);
    Ok(())
}

/// Removes the token first: that is what signing out is about.
pub(super) async fn forget(server: &Arc<Server>, address: &Address) -> Result<(), RpcError> {
    let (store, account) = (server.host.secrets.clone(), address.account());
    let gone = tokio::task::spawn_blocking(move || store.delete_secret(&account)).await;
    let gone = gone.map_err(|error| store_failed(&error))?;
    gone.map_err(|error| store_failed(&error))?;
    locked(&server.gitlab.clients).remove(address.url());
    let written = change(server, |record| {
        record.servers.retain(|known| known.url != address.url());
    });
    written.map_err(|error| {
        RpcError::failed(format!(
            "The token is removed, but the list of servers could not be written: {error}"
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on(server: &str, aliases: &[&str], remote: &str) -> Option<String> {
        let address = Address::parse(server).unwrap();
        let known = Known {
            url: address.url().to_owned(),
            remotes: aliases.iter().map(|&alias| alias.to_owned()).collect(),
        };
        let Project { host, path } = Project::from_address(remote).unwrap();
        let is_ssh = !remote.starts_with("http");
        path_on(&address, &known, &Remote { host, path, is_ssh })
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
