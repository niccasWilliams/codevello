//! Finding out where to sign in to an MCP server.
//!
//! Follows "Authorization Server Discovery" of the MCP specification 2026-07-28: the server's
//! own metadata (RFC 9728) names the authorization server, whose metadata (RFC 8414 or
//! `OpenID` Connect Discovery) names the endpoints.

use crate::oauth::{secure_endpoint, OAuthError, Result};
use crate::Challenge;
use codevello_core::is_loopback;
use serde::de::DeserializeOwned;
use serde::Deserialize;
use url::Url;

/// What the metadata of a server and of its authorization server said.
pub(crate) struct Discovered {
    pub server: AuthorizationServer,
    /// The server's name for itself, exactly as written.
    pub resource: Option<String>,
    pub scopes: Vec<String>,
}

#[derive(Deserialize)]
pub(crate) struct AuthorizationServer {
    pub issuer: String,
    pub authorization_endpoint: String,
    pub token_endpoint: String,
    #[serde(default)]
    pub authorization_response_iss_parameter_supported: bool,
    #[serde(default)]
    pub scopes_supported: Vec<String>,
}

#[derive(Default, Deserialize)]
struct ProtectedResource {
    resource: Option<String>,
    #[serde(default)]
    authorization_servers: Vec<String>,
    #[serde(default)]
    scopes_supported: Vec<String>,
}

/// `trusted_resource` says that the configuration names the resource, so that the server's own
/// claim does not matter.
pub(crate) async fn discover(
    http: &reqwest::Client,
    mcp_url: &Url,
    challenge: Option<&Challenge>,
    trusted_resource: bool,
) -> Result<Discovered> {
    let resource = protected_resource(http, mcp_url, challenge).await?;
    if let Some(name) = resource.resource.as_deref().filter(|_| !trusted_resource) {
        // Otherwise a server could have a token issued for another one and collect it.
        if !covers(name, mcp_url) {
            return Err(OAuthError::DiscoveryFailed(format!(
                "the server describes itself as {name}, which is not its address; set `resource` \
                 in its oauth section if that is the right name"
            )));
        }
    }

    let mut issuers = resource.authorization_servers;
    if issuers.is_empty() {
        // Servers from before RFC 9728 was adopted are their own authorization server.
        issuers.push(mcp_url.origin().ascii_serialization());
    }
    for issuer in &issuers {
        if let Some(server) = authorization_server(http, mcp_url, issuer).await {
            return Ok(Discovered {
                server,
                resource: resource.resource,
                scopes: resource.scopes_supported,
            });
        }
    }
    Err(OAuthError::DiscoveryFailed(format!(
        "no OAuth or OpenID Connect metadata that names its issuer correctly found for {}; \
         `authorization_url` and `token_url` in the oauth section make it unnecessary",
        issuers.join(", ")
    )))
}

async fn protected_resource(
    http: &reqwest::Client,
    mcp_url: &Url,
    challenge: Option<&Challenge>,
) -> Result<ProtectedResource> {
    if let Some(announced) = challenge.and_then(|c| c.resource_metadata.as_deref()) {
        let document = fetch(http, mcp_url, announced).await;
        return document.ok_or_else(|| {
            let problem = "the server's metadata cannot be read from the address it gave";
            OAuthError::DiscoveryFailed(problem.into())
        });
    }
    for url in well_known(mcp_url, "oauth-protected-resource") {
        if let Some(document) = fetch(http, mcp_url, &url).await {
            return Ok(document);
        }
    }
    Ok(ProtectedResource::default())
}

/// The metadata of `issuer`, unless it speaks for another one.
async fn authorization_server(
    http: &reqwest::Client,
    mcp_url: &Url,
    issuer: &str,
) -> Option<AuthorizationServer> {
    let url = Url::parse(issuer).ok()?;
    let oauth = well_known(&url, "oauth-authorization-server");
    let openid = well_known(&url, "openid-configuration");
    let mut candidates = vec![oauth[0].clone(), openid[0].clone()];
    if oauth.len() > 1 {
        let issuer = issuer.trim_end_matches('/');
        candidates.push(format!("{issuer}/.well-known/openid-configuration"));
    }
    for candidate in candidates {
        let found: Option<AuthorizationServer> = fetch(http, mcp_url, &candidate).await;
        // Compared without the final slash: URL libraries add one to a bare host.
        let same = |found: &AuthorizationServer| {
            found.issuer.trim_end_matches('/') == issuer.trim_end_matches('/')
        };
        if let Some(server) = found.filter(same) {
            return Some(server);
        }
    }
    None
}

/// The addresses of `document` for `url`, the one for its path before the one for its host.
fn well_known(url: &Url, document: &str) -> Vec<String> {
    let root = format!(
        "{}/.well-known/{document}",
        url.origin().ascii_serialization()
    );
    let path = url.path().trim_end_matches('/');
    let mut addresses = vec![root.clone()];
    if !path.is_empty() {
        addresses.insert(0, format!("{root}{path}"));
    }
    addresses
}

/// Whether the resource called `name` includes `mcp_url`: the same origin, and the same path or
/// one above it.
fn covers(name: &str, mcp_url: &Url) -> bool {
    let Ok(resource) = Url::parse(name) else {
        return false;
    };
    let path = resource.path().trim_end_matches('/');
    let below = mcp_url.path().strip_prefix(path);
    resource.origin() == mcp_url.origin()
        && below.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// `None` for anything but a readable document. A server elsewhere cannot make this client
/// call services on the user's own machine.
async fn fetch<T: DeserializeOwned>(
    http: &reqwest::Client,
    mcp_url: &Url,
    address: &str,
) -> Option<T> {
    let url = secure_endpoint(address).ok()?;
    if is_loopback(&url) && !is_loopback(mcp_url) {
        return None;
    }
    let response = http.get(url).send().await.ok()?;
    response.error_for_status().ok()?.json().await.ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_is_looked_up_for_the_path_before_the_host() {
        // (address, documents)
        let cases = [
            (
                "https://gw.example/teams/docs/mcp",
                vec![
                    "https://gw.example/.well-known/x/teams/docs/mcp",
                    "https://gw.example/.well-known/x",
                ],
            ),
            (
                "https://gw.example:8443/",
                vec!["https://gw.example:8443/.well-known/x"],
            ),
        ];
        for (address, expected) in cases {
            assert_eq!(well_known(&Url::parse(address).unwrap(), "x"), expected);
        }
    }

    #[test]
    fn a_server_can_only_describe_itself() {
        let mcp_url = Url::parse("https://gw.example/docs/mcp").unwrap();
        // (resource, accepted)
        let cases = [
            ("https://gw.example/docs/mcp", true),
            ("https://gw.example/docs/mcp/", true),
            ("https://gw.example/docs", true),
            ("https://gw.example", true),
            ("https://gw.example/", true),
            ("https://gw.example/doc", false),
            ("https://gw.example/payroll/mcp", false),
            ("https://other.example/docs/mcp", false),
            ("http://gw.example/docs/mcp", false),
            ("api://0000-client", false),
            ("docs", false),
        ];
        for (resource, accepted) in cases {
            assert_eq!(covers(resource, &mcp_url), accepted, "{resource}");
        }
    }
}
