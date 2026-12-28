//! Signing in to a remote server with OAuth, whoever opens the browser.

use crate::http::{http_client, sign_in_challenge, HttpServer};
use crate::secrets::with_secrets;
use crate::transport::McpError;
use codevello_auth::SecretStoreError;
use codevello_auth::{LoginRequest, OAuthError, OAuthTokenBundle, PkceLogin, SecretStore};
use codevello_core::{
    is_exposed, is_loopback, McpServerConfig, McpTransportConfig, SecretRedactor,
};
use reqwest::redirect::Policy;
use thiserror::Error;

const MAX_REDIRECTS: usize = 5;

#[derive(Debug, Error)]
pub enum SignInError {
    #[error("MCP server '{0}' has no [mcp_servers.{0}.oauth] section to sign in with")]
    NotConfigured(String),
    #[error(transparent)]
    Server(#[from] McpError),
    #[error(transparent)]
    OAuth(#[from] OAuthError),
    #[error(transparent)]
    Store(#[from] SecretStoreError),
}

/// A sign-in that waits for the browser.
pub struct SignIn {
    server: String,
    login: PkceLogin,
}

impl SignIn {
    /// Finds out where to sign in and starts listening for the browser's return.
    pub async fn begin(
        server: &str,
        config: &McpServerConfig,
        store: &dyn SecretStore,
        redactor: SecretRedactor,
    ) -> Result<Self, SignInError> {
        let not_configured = || SignInError::NotConfigured(server.to_owned());
        if !matches!(
            &config.transport,
            McpTransportConfig::StreamableHttp { oauth: Some(_), .. }
        ) {
            return Err(not_configured());
        }
        let McpTransportConfig::StreamableHttp {
            url,
            headers,
            oauth: Some(oauth),
            allow_insecure_http,
        } = with_secrets(server, &config.transport, store)?
        else {
            return Err(not_configured());
        };
        let settings = HttpServer {
            url: &url,
            headers: &headers,
            oauth: Some(&oauth),
            allow_insecure_http,
        };
        let request = LoginRequest {
            mcp_url: &url,
            config: &oauth,
            challenge: sign_in_challenge(settings, redactor).await?,
            previous: OAuthTokenBundle::load_from_store(store, server),
        };
        let login = PkceLogin::begin(&http_client(discovery_redirects())?, request).await?;
        Ok(Self {
            server: server.to_owned(),
            login,
        })
    }

    /// The page to open in the browser.
    pub fn authorize_url(&self) -> &str {
        self.login.authorize_url()
    }

    pub fn callback_port(&self) -> Option<u16> {
        self.login.callback_port()
    }

    /// Opens the browser, waits for its return and stores the tokens.
    pub async fn in_browser(self, store: &dyn SecretStore) -> Result<(), SignInError> {
        let tokens = self.login.complete(&exchange_client()?).await?;
        Ok(tokens.save_to_store(store, &self.server)?)
    }

    /// Like [`Self::in_browser`] for a caller that opened the page itself.
    pub async fn finish(self, store: &dyn SecretStore) -> Result<(), SignInError> {
        let tokens = self.login.finish(&exchange_client()?).await?;
        Ok(tokens.save_to_store(store, &self.server)?)
    }
}

/// Unlike the public discovery documents, the code must not follow a redirect elsewhere.
fn exchange_client() -> Result<reqwest::Client, McpError> {
    http_client(Policy::none())
}

/// Follows redirects, but neither from elsewhere to this machine nor out of TLS.
fn discovery_redirects() -> Policy {
    Policy::custom(|attempt| {
        let enters = is_loopback(attempt.url()) && !attempt.previous().iter().all(is_loopback);
        if enters || is_exposed(attempt.url()) || attempt.previous().len() > MAX_REDIRECTS {
            attempt.stop()
        } else {
            attempt.follow()
        }
    })
}
