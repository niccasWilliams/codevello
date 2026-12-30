//! The servers the user is signed in to, and which of them a remote means.

use crate::rpc::RpcError;
use crate::server::{locked, Server};
use codevello_core::fsutil;
pub(super) use codevello_forge::{remotes_at, remotes_of as remotes, Remote};
use codevello_forge::{Address, Client, KnownServer, Servers, SERVERS_FILE};
use std::collections::HashMap;
use std::io;
use std::sync::{Arc, Mutex};

/// Clients by address, so that what they fetched is kept between two looks.
#[derive(Default)]
pub(crate) struct Gitlab {
    clients: Mutex<HashMap<String, Arc<Client>>>,
    /// Held while the file is read and written again.
    file: Mutex<()>,
}

/// The name of the server the first fitting remote means, without a look at the token.
pub(super) fn known(server: &Server, remotes: &[Remote]) -> Option<String> {
    let meant = Servers::read(&server.host.paths.user_dir).meant_by(remotes);
    meant.first().map(|(address, _)| address.name())
}

/// The server and project the first fitting remote means, of those the user is signed in to.
pub(super) async fn matching(
    server: &Arc<Server>,
    remotes: &[Remote],
) -> Result<Option<(Arc<Client>, String)>, RpcError> {
    for (address, path) in Servers::read(&server.host.paths.user_dir).meant_by(remotes) {
        if let Some(client) = client(server, address).await? {
            return Ok(Some((client, path)));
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

fn change(server: &Server, change: impl FnOnce(&mut Servers)) -> io::Result<()> {
    let _alone = locked(&server.gitlab.file);
    let dir = &server.host.paths.user_dir;
    let mut record = Servers::read(dir);
    change(&mut record);
    fsutil::private_dir(dir)?;
    fsutil::write_private(
        &dir.join(SERVERS_FILE),
        &serde_json::to_vec_pretty(&record)?,
    )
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
        let known = KnownServer {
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
