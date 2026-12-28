//! A remote MCP server reached over Streamable HTTP.

use crate::lines::{too_large, LineBuffer, MAX_MESSAGE_BYTES};
use crate::protocol::{refusal, response_to, JsonRpcError, JsonRpcRequest};
use crate::transport::{Headers, McpError, McpTransport, RESPONSE_TIMEOUT};
use async_trait::async_trait;
use codevello_auth::{Challenge, OAuthError, OAuthTokenBundle, SecretStore};
use codevello_core::{ca_bundle, is_exposed, is_loopback, OAuthConfig, SecretRedactor};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, ACCEPT, CONTENT_TYPE, LOCATION};
use reqwest::redirect::Policy;
use reqwest::{Certificate, StatusCode, Url};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::error::Error as _;
use std::fmt::Display;
use std::fs;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as SyncMutex, PoisonError};
use tokio::sync::Mutex;

/// Only servers from before 2026-07-28 assign one.
const SESSION_HEADER: &str = "mcp-session-id";
const NOT_JSON_RPC: &str = "the reply is not a JSON-RPC response";

/// An HTTP client with a time limit that sends no `Referer`.
///
/// Requests that carry credentials need [`Policy::none`]: on a redirect to
/// another host reqwest removes the `Authorization` header, but neither other
/// headers nor the body.
pub fn http_client(redirects: Policy) -> Result<reqwest::Client, McpError> {
    built(client_builder(redirects)?)
}

fn client_builder(redirects: Policy) -> Result<reqwest::ClientBuilder, McpError> {
    let mut builder = reqwest::Client::builder()
        .timeout(RESPONSE_TIMEOUT)
        .redirect(redirects)
        .referer(false);
    if let Some((source, path)) = ca_bundle(None) {
        let invalid = |reason: &dyn Display| {
            McpError::Transport(format!("CA bundle `{path}` (from `{source}`): {reason}"))
        };
        let pem = fs::read(&path).map_err(|err| invalid(&err))?;
        for certificate in Certificate::from_pem_bundle(&pem).map_err(|err| invalid(&err))? {
            builder = builder.add_root_certificate(certificate);
        }
    }
    Ok(builder)
}

fn built(builder: reqwest::ClientBuilder) -> Result<reqwest::Client, McpError> {
    let client = builder.build();
    client.map_err(|err| McpError::Transport(err.to_string()))
}

/// Where a remote server is and what the configuration says to send it.
#[derive(Clone, Copy)]
pub struct HttpServer<'a> {
    pub url: &'a str,
    pub headers: &'a BTreeMap<String, String>,
    pub oauth: Option<&'a OAuthConfig>,
    pub allow_insecure_http: bool,
}

/// Asks the server without a token how to sign in. `None` if it does not say.
pub async fn sign_in_challenge(
    server: HttpServer<'_>,
    redactor: SecretRedactor,
) -> Result<Option<Challenge>, McpError> {
    let (url, headers) = checked(server)?;
    let connection = Connection::new(url, headers, redactor)?;
    // The body does not matter: a server that wants a token looks for that first.
    let message = JsonRpcRequest::request(0, "server/discover", json!({}));
    let response = connection.send(&message, &[], None).await?;
    let challenge = Challenge::from_headers(response.headers());
    Ok(challenge.filter(|_| response.status() == StatusCode::UNAUTHORIZED))
}

/// The address and headers in `server`, unless credentials would travel unencrypted.
fn checked(server: HttpServer<'_>) -> Result<(Url, HeaderMap), McpError> {
    let config = |problem: String| McpError::Transport(problem);
    let url = Url::parse(server.url).map_err(|err| config(format!("invalid url: {err}")))?;
    let login = !url.username().is_empty() || url.password().is_some();
    let refusal = if !is_exposed(&url) {
        None
    } else if server.oauth.is_some() {
        Some("OAuth tokens are only sent over https")
    } else if (login || !server.headers.is_empty()) && !server.allow_insecure_http {
        Some(
            "the configured headers are only sent over https; `allow_insecure_http = true` for \
             this server lifts that if the network can be trusted",
        )
    } else {
        None
    };
    if let Some(why) = refusal {
        let origin = url.origin().ascii_serialization();
        return Err(McpError::Exposed(format!("{origin}{}: {why}", url.path())));
    }
    let headers = header_map(server.headers.iter())
        .ok_or_else(|| config("a configured header has an invalid name or value".into()))?;
    Ok((url, headers))
}

fn header_map<'a>(headers: impl Iterator<Item = (&'a String, &'a String)>) -> Option<HeaderMap> {
    headers
        .map(|(name, value)| {
            let name = HeaderName::from_bytes(name.as_bytes()).ok()?;
            Some((name, HeaderValue::from_str(value).ok()?))
        })
        .collect()
}

/// Sends single requests; knows nothing of sessions and signing in.
struct Connection {
    url: Url,
    configured_headers: HeaderMap,
    http: reqwest::Client,
    redactor: SecretRedactor,
}

impl Connection {
    fn new(
        url: Url,
        configured_headers: HeaderMap,
        redactor: SecretRedactor,
    ) -> Result<Self, McpError> {
        let mut builder = client_builder(Policy::none())?;
        if is_loopback(&url) {
            // Through a proxy, a request to this machine would leave it.
            builder = builder.no_proxy();
        }
        Ok(Self {
            url,
            configured_headers,
            http: built(builder)?,
            redactor,
        })
    }

    async fn send(
        &self,
        message: &JsonRpcRequest<'_>,
        headers: &Headers,
        token: Option<&str>,
    ) -> Result<reqwest::Response, McpError> {
        let headers = header_map(headers.iter().map(|(name, value)| (name, value)));
        let headers = headers.ok_or_else(|| {
            McpError::Protocol("the server asks for a header that cannot be sent".into())
        })?;
        let mut request = self
            .http
            .post(self.url.clone())
            .header(ACCEPT, "application/json, text/event-stream")
            .headers(headers)
            .json(message);
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        // Applied last so explicitly configured headers win.
        let request = request.headers(self.configured_headers.clone());
        request.send().await.map_err(|err| self.network(err))
    }

    /// reqwest errors name the URL, which may carry a key in its query string.
    fn network(&self, err: reqwest::Error) -> McpError {
        if err.is_timeout() && !err.is_connect() {
            return McpError::Timeout;
        }
        let err = err.without_url();
        // reqwest keeps the informative part of an error in its source chain.
        let causes = std::iter::successors(err.source(), |&cause| cause.source());
        let detail = causes.fold(err.to_string(), |text, cause| format!("{text}: {cause}"));
        McpError::Transport(self.redactor.redact(&detail))
    }

    async fn body(&self, mut response: reqwest::Response) -> Result<Vec<u8>, McpError> {
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|err| self.network(err))? {
            body.extend_from_slice(&chunk);
            if body.len() > MAX_MESSAGE_BYTES {
                return Err(too_large());
            }
        }
        Ok(body)
    }

    /// Reads server-sent events until the response to `id` arrives.
    ///
    /// The server may send notifications first and may keep the stream open
    /// afterwards, so this returns as soon as the response is seen.
    async fn event_stream_response(
        &self,
        mut response: reqwest::Response,
        id: u64,
    ) -> Result<Result<Value, JsonRpcError>, McpError> {
        let mut received = LineBuffer::default();
        while let Some(chunk) = response.chunk().await.map_err(|err| self.network(err))? {
            received.extend(&chunk);
            while let Some(line) = received.next_line()? {
                let data = line.strip_prefix(b"data:");
                if let Some(outcome) = data.and_then(|data| response_to(data, id)) {
                    return Ok(outcome);
                }
            }
        }
        Err(McpError::Protocol(
            "the event stream ended without a response".into(),
        ))
    }
}

/// A remote server with the session and the tokens that belong to it.
///
/// Its OAuth token lives in the credential store under the server's name and is
/// unrelated to any model API key.
pub(crate) struct StreamableHttpMcpClient {
    server_name: String,
    mcp_url: String,
    oauth: Option<OAuthConfig>,
    secret_store: Arc<dyn SecretStore>,
    connection: Connection,
    session_id: SyncMutex<Option<String>>,
    /// Renewed tokens the credential store did not take. Held locked while tokens are renewed,
    /// as many servers accept a refresh token only once.
    unsaved: Mutex<Option<OAuthTokenBundle>>,
    next_id: AtomicU64,
}

impl StreamableHttpMcpClient {
    pub fn new(
        server_name: String,
        server: HttpServer<'_>,
        secret_store: Arc<dyn SecretStore>,
        redactor: SecretRedactor,
    ) -> Result<Self, McpError> {
        let (url, headers) = checked(server)?;
        Ok(Self {
            server_name,
            mcp_url: server.url.to_owned(),
            oauth: server.oauth.cloned(),
            secret_store,
            connection: Connection::new(url, headers, redactor)?,
            session_id: SyncMutex::new(None),
            unsaved: Mutex::new(None),
            next_id: AtomicU64::new(1),
        })
    }

    fn auth_required(&self, detail: impl Into<String>) -> McpError {
        McpError::AuthRequired {
            server: self.server_name.clone(),
            detail: detail.into(),
        }
    }

    /// The tokens to use, if the ones at hand were issued for this very server.
    fn tokens(
        &self,
        oauth: &OAuthConfig,
        unsaved: Option<&OAuthTokenBundle>,
    ) -> Result<OAuthTokenBundle, McpError> {
        let stored =
            || OAuthTokenBundle::load_from_store(self.secret_store.as_ref(), &self.server_name);
        let bundle = unsaved.cloned().or_else(stored);
        let bundle =
            bundle.ok_or_else(|| self.auth_required("not signed in yet, run `mcp login` first"))?;
        if !bundle.is_for(&self.mcp_url, oauth) {
            let why = "the stored sign-in belongs to another server or client, sign in again";
            return Err(self.auth_required(why));
        }
        Ok(bundle)
    }

    /// The access token. It is renewed first when it is about to expire and when it is the one
    /// the server just `rejected`.
    async fn bearer_token(&self, rejected: Option<&str>) -> Result<Option<String>, McpError> {
        let Some(oauth) = &self.oauth else {
            return Ok(None);
        };
        let redactor = &self.connection.redactor;
        let mut unsaved = self.unsaved.lock().await;
        let mut bundle = self.tokens(oauth, unsaved.as_ref())?;
        if bundle.is_expired() || rejected == Some(bundle.access_token.as_str()) {
            if bundle.refresh_token.is_none() {
                return Err(self.auth_required("the session expired, sign in again"));
            }
            let renewed = bundle.refresh(&self.connection.http).await;
            bundle = renewed.map_err(|err| {
                let detail = redactor.redact(&format!("cannot renew the session: {err}"));
                match err {
                    // The session may well be fine, so nobody has to sign in again.
                    OAuthError::Unavailable(_) => McpError::Transport(detail),
                    _ => self.auth_required(format!("{detail}; sign in again")),
                }
            })?;
            let saved = bundle.save_to_store(self.secret_store.as_ref(), &self.server_name);
            *unsaved = saved.err().map(|err| {
                tracing::warn!("cannot store the refreshed MCP token: {err:#}");
                bundle.clone()
            });
        }
        redactor.register_secret(&bundle.access_token);
        Ok(Some(bundle.access_token))
    }

    async fn post(
        &self,
        message: &JsonRpcRequest<'_>,
        headers: &Headers,
    ) -> Result<reqwest::Response, McpError> {
        let mut headers = headers.to_vec();
        let session = self.session().clone();
        headers.extend(session.map(|session| (SESSION_HEADER.to_owned(), session)));

        let mut token = self.bearer_token(None).await?;
        let mut response = self
            .connection
            .send(message, &headers, token.as_deref())
            .await?;
        if response.status() == StatusCode::UNAUTHORIZED && token.is_some() {
            // Servers can end a session before its time. One attempt: a new token that is
            // rejected as well will not get better.
            token = self.bearer_token(token.as_deref()).await?;
            response = self
                .connection
                .send(message, &headers, token.as_deref())
                .await?;
        }
        let response = self.accepted(response).await?;
        if let Some(session) = header(&response, SESSION_HEADER) {
            *self.session() = Some(session.to_owned());
        }
        Ok(response)
    }

    /// `response` if it is a success, otherwise what stands in the way.
    async fn accepted(&self, response: reqwest::Response) -> Result<reqwest::Response, McpError> {
        let status = response.status();
        if status == StatusCode::UNAUTHORIZED {
            return Err(self.auth_required(format!("the server answered HTTP {status}")));
        }
        if status == StatusCode::FORBIDDEN {
            return Err(self
                .forbidden(Challenge::from_headers(response.headers()))
                .await);
        }
        if let Some(origin) = redirect_origin(&response) {
            return Err(McpError::Transport(format!(
                "the server redirects to {origin}, which is not followed; \
                 configure the new address if you trust it"
            )));
        }
        if status.is_success() {
            return Ok(response);
        }
        let body = self.connection.body(response).await.unwrap_or_default();
        Err(match refusal(&body) {
            Some(error) => McpError::rpc(error, &self.connection.redactor),
            None => McpError::HttpStatus(status),
        })
    }

    /// Tells permissions that a new sign-in can add from a plain no. See "Scope Challenge
    /// Handling" in the authorization part of the MCP specification 2026-07-28.
    async fn forbidden(&self, challenge: Option<Challenge>) -> McpError {
        let challenge = challenge.unwrap_or_default();
        let wanted = challenge.scope.as_deref().unwrap_or_default();
        if challenge.is_insufficient_scope() && !wanted.is_empty() {
            if let Some(oauth) = &self.oauth {
                let unsaved = self.unsaved.lock().await;
                let bundle = self.tokens(oauth, unsaved.as_ref()).ok();
                // Granted already: asking for it again would go round in circles.
                if let Some(bundle) = bundle.filter(|bundle| !bundle.grants(wanted)) {
                    self.remember_missing(bundle, wanted);
                    let wanted = self.connection.redactor.redact(wanted);
                    return self.auth_required(format!(
                        "it needs further permissions ({wanted}), sign in again to grant them"
                    ));
                }
            }
        }
        let status = StatusCode::FORBIDDEN;
        let detail = match &challenge.error_description {
            Some(reason) => format!("HTTP {status}: {reason}"),
            None => format!("HTTP {status}"),
        };
        McpError::Forbidden {
            server: self.server_name.clone(),
            detail: self.connection.redactor.redact(&detail),
        }
    }

    /// Notes the permissions for `mcp login`, which is another process.
    fn remember_missing(&self, mut bundle: OAuthTokenBundle, wanted: &str) {
        bundle.missing_scope = Some(wanted.to_owned());
        if let Err(err) = bundle.save_to_store(self.secret_store.as_ref(), &self.server_name) {
            tracing::warn!("cannot note the missing MCP permissions: {err:#}");
        }
    }

    fn session(&self) -> std::sync::MutexGuard<'_, Option<String>> {
        self.session_id
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

fn redirect_origin(response: &reqwest::Response) -> Option<String> {
    if !response.status().is_redirection() {
        return None;
    }
    let target = header(response, LOCATION.as_str())?;
    let target = response.url().join(target).ok()?;
    Some(target.origin().ascii_serialization())
}

fn header<'a>(response: &'a reqwest::Response, name: &str) -> Option<&'a str> {
    response.headers().get(name)?.to_str().ok()
}

#[async_trait]
impl McpTransport for StreamableHttpMcpClient {
    async fn request(
        &self,
        method: &str,
        params: Value,
        headers: &Headers,
    ) -> Result<Value, McpError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let message = JsonRpcRequest::request(id, method, params);
        let response = self.post(&message, headers).await?;
        let is_event_stream = header(&response, CONTENT_TYPE.as_str())
            .is_some_and(|kind| kind.to_ascii_lowercase().starts_with("text/event-stream"));

        let outcome = if is_event_stream {
            self.connection.event_stream_response(response, id).await?
        } else {
            let body = self.connection.body(response).await?;
            response_to(&body, id).ok_or_else(|| McpError::Protocol(NOT_JSON_RPC.into()))?
        };
        outcome.map_err(|error| McpError::rpc(error, &self.connection.redactor))
    }

    async fn notify(&self, method: &str, headers: &Headers) -> Result<(), McpError> {
        self.post(&JsonRpcRequest::notification(method), headers)
            .await
            .map(drop)
    }

    async fn reset(&self) -> Result<(), McpError> {
        *self.session() = None;
        Ok(())
    }

    fn has_headers(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests;
