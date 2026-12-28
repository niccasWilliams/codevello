//! OAuth 2.0 Authorization Code + PKCE login for remote MCP servers.

use crate::discovery::{discover, Discovered};
use crate::{Challenge, SecretStore, SecretStoreError};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use codevello_core::{is_exposed, OAuthConfig, UtcTime};
use rand::Rng;
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::process::{Command, Stdio};
use std::time::Duration as StdDuration;
use thiserror::Error;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use url::Url;

/// How long a sign-in waits for the browser.
pub const LOGIN_TIMEOUT: StdDuration = StdDuration::from_secs(180);
/// Browsers open speculative connections that never send a request.
const REQUEST_TIMEOUT: StdDuration = StdDuration::from_secs(2);
const MAX_REQUEST_LINE: u64 = 8 * 1024;
/// A token this close to expiry is refreshed first, so no request races the deadline.
const EXPIRY_MARGIN_SECS: i64 = 60;

#[derive(Debug, Error)]
pub enum OAuthError {
    #[error("could not determine the OAuth endpoints: {0}")]
    DiscoveryFailed(String),
    #[error("OAuth endpoint must use https (or loopback http): {0}")]
    InsecureEndpoint(String),
    #[error("could not start the local callback listener: {0}")]
    CallbackBind(String),
    #[error("sign-in was cancelled or failed: {0}")]
    CallbackError(String),
    #[error("token exchange failed: {0}")]
    TokenExchange(String),
    /// Says nothing about the tokens: the same request may succeed later.
    #[error("the token endpoint cannot be reached: {0}")]
    Unavailable(String),
}

/// Tokens of one MCP server. Has no `Debug` on purpose, so it cannot end up in a log.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct OAuthTokenBundle {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub token_type: String,
    pub expires_at: Option<UtcTime>,
    /// The permissions granted, separated by spaces.
    pub scope: Option<String>,
    /// Further permissions the server asked for since. The next sign-in requests them as well.
    #[serde(default)]
    pub missing_scope: Option<String>,
    /// What the tokens were issued for and by whom. They are used for nothing else.
    #[serde(default)]
    pub grant: Grant,
}

/// The parties to a sign-in. An entry in the credential store is found by the name of a server,
/// and the configuration may meanwhile give that name to another one.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Grant {
    pub mcp_url: String,
    pub token_url: String,
    pub client_id: String,
    /// The resource indicator (RFC 8707) that a refresh has to repeat.
    pub resource: Option<String>,
}

pub(crate) type Result<T, E = OAuthError> = std::result::Result<T, E>;

impl OAuthTokenBundle {
    pub fn is_expired(&self) -> bool {
        self.expires_at
            .is_some_and(|at| UtcTime::in_seconds(EXPIRY_MARGIN_SECS) >= at)
    }

    /// Whether the tokens belong to the server at `mcp_url` as it is configured now.
    pub fn is_for(&self, mcp_url: &str, cfg: &OAuthConfig) -> bool {
        let grant = &self.grant;
        let token_url = cfg.token_url.as_ref();
        grant.mcp_url == mcp_url
            && grant.client_id == cfg.client_id
            && token_url.is_none_or(|configured| *configured == grant.token_url)
    }

    /// Whether every permission in `scope` was granted.
    pub fn grants(&self, scope: &str) -> bool {
        let granted: Vec<&str> = words(self.scope.as_deref()).collect();
        words(Some(scope)).all(|wanted| granted.contains(&wanted))
    }

    pub fn load_from_store(store: &dyn SecretStore, server_name: &str) -> Option<Self> {
        let raw = store.get_secret(&token_key(server_name)).ok()??;
        serde_json::from_str(&raw).ok()
    }

    pub fn save_to_store(
        &self,
        store: &dyn SecretStore,
        server_name: &str,
    ) -> Result<(), SecretStoreError> {
        let raw = serde_json::to_string(self).expect("a bundle of strings and dates serialises");
        store.set_secret(&token_key(server_name), &raw)
    }

    pub fn delete_from_store(
        store: &dyn SecretStore,
        server_name: &str,
    ) -> Result<(), SecretStoreError> {
        store.delete_secret(&token_key(server_name))
    }

    /// Trades the refresh token for a new bundle. Servers that do not rotate
    /// refresh tokens omit it from the response, so the current one is kept.
    pub async fn refresh(&self, http: &reqwest::Client) -> Result<Self> {
        let Some(refresh_token) = &self.refresh_token else {
            let missing = "no refresh token available";
            return Err(OAuthError::TokenExchange(missing.into()));
        };
        let mut form = vec![
            ("grant_type", "refresh_token"),
            ("client_id", self.grant.client_id.as_str()),
            ("refresh_token", refresh_token.as_str()),
        ];
        let resource = self.grant.resource.as_deref();
        form.extend(resource.map(|resource| ("resource", resource)));
        let token = request_token(http, &self.grant.token_url, &form).await?;
        let mut bundle = token.into_bundle(self.grant.clone(), self.scope.clone());
        bundle.refresh_token = bundle.refresh_token.or_else(|| self.refresh_token.clone());
        bundle.missing_scope.clone_from(&self.missing_scope);
        Ok(bundle)
    }
}

pub fn token_key(server_name: &str) -> String {
    format!("mcp-oauth:{server_name}")
}

/// What a sign-in is for.
pub struct LoginRequest<'a> {
    pub mcp_url: &'a str,
    pub config: &'a OAuthConfig,
    /// The server's answer to a request without a token, if it gave one.
    pub challenge: Option<Challenge>,
    /// The bundle this sign-in replaces.
    pub previous: Option<OAuthTokenBundle>,
}

/// A login in progress: the loopback listener is bound and the authorize URL is
/// ready, so the caller can show the URL before the browser takes over.
pub struct PkceLogin {
    listener: TcpListener,
    authorize_url: Url,
    redirect: ExpectedRedirect,
    grant: Grant,
    scope: Option<String>,
    /// The token request, complete except for the authorization code.
    token_form: Vec<(&'static str, String)>,
}

/// What tells the redirect of this login from any other.
struct ExpectedRedirect {
    state: String,
    /// Unknown when the configuration names the endpoints and nothing was discovered.
    issuer: Option<String>,
    /// The authorization server announced that it always names itself.
    issuer_required: bool,
}

impl PkceLogin {
    pub async fn begin(http: &reqwest::Client, login: LoginRequest<'_>) -> Result<Self> {
        let cfg = login.config;
        let found = discover_unless_configured(http, &login).await?;
        let server = found.as_ref().map(|found| &found.server);
        let endpoint = |configured: &Option<String>, found: Option<&String>| {
            let endpoint = configured.as_ref().or(found);
            endpoint.cloned().unwrap_or_default()
        };
        let authorization_endpoint = server.map(|server| &server.authorization_endpoint);
        let authorization_endpoint = endpoint(&cfg.authorization_url, authorization_endpoint);
        let mut authorize_url = secure_endpoint(&authorization_endpoint)?;
        let token_url = endpoint(&cfg.token_url, server.map(|server| &server.token_endpoint));
        secure_endpoint(&token_url)?;

        // Loopback only: the authorization code must not be reachable from the network.
        let bind = |err: std::io::Error| OAuthError::CallbackBind(err.to_string());
        let listener = TcpListener::bind(("127.0.0.1", cfg.redirect_port)).await;
        let listener = listener.map_err(bind)?;
        let port = listener.local_addr().map_err(bind)?.port();
        let redirect_uri = format!("http://127.0.0.1:{port}/callback");

        let (verifier, state) = (random_token(), random_token());
        let scope = requested_scope(&login, found.as_ref());
        let resource = resource_indicator(&login, found.as_ref());
        authorize_url
            .query_pairs_mut()
            .append_pair("response_type", "code")
            .append_pair("client_id", &cfg.client_id)
            .append_pair("redirect_uri", &redirect_uri)
            .append_pair("code_challenge", &code_challenge(&verifier))
            .append_pair("code_challenge_method", "S256")
            .append_pair("state", &state)
            .extend_pairs(scope.iter().map(|scope| ("scope", scope)))
            .extend_pairs(resource.iter().map(|resource| ("resource", resource)));

        let mut token_form = vec![
            ("grant_type", "authorization_code".to_owned()),
            ("redirect_uri", redirect_uri),
            ("client_id", cfg.client_id.clone()),
            ("code_verifier", verifier),
        ];
        token_form.extend(resource.clone().map(|resource| ("resource", resource)));
        Ok(Self {
            listener,
            authorize_url,
            redirect: ExpectedRedirect {
                state,
                issuer: server.map(|server| server.issuer.clone()),
                issuer_required: server
                    .is_some_and(|server| server.authorization_response_iss_parameter_supported),
            },
            grant: Grant {
                mcp_url: login.mcp_url.to_owned(),
                token_url,
                client_id: cfg.client_id.clone(),
                resource,
            },
            scope,
            token_form,
        })
    }

    /// The loopback port the browser is sent back to; an editor on another machine than this
    /// program has to forward it.
    pub fn callback_port(&self) -> Option<u16> {
        Some(self.listener.local_addr().ok()?.port())
    }

    pub fn authorize_url(&self) -> &str {
        self.authorize_url.as_str()
    }

    /// Opens the browser, waits for the redirect and exchanges the code for tokens.
    pub async fn complete(self, http: &reqwest::Client) -> Result<OAuthTokenBundle> {
        // Best effort: on a machine without a browser the user opens the URL by hand.
        let _ = open_browser(&self.authorize_url);
        self.finish(http).await
    }

    /// Like [`Self::complete`] for a caller that shows [`Self::authorize_url`] itself, as an
    /// editor does. Dropping the future ends the sign-in and closes the listener.
    pub async fn finish(mut self, http: &reqwest::Client) -> Result<OAuthTokenBundle> {
        let redirect = wait_for_code(&self.listener, &self.redirect);
        let code = tokio::time::timeout(LOGIN_TIMEOUT, redirect)
            .await
            .map_err(|_| OAuthError::CallbackError("timed out waiting for the browser".into()))??;
        self.token_form.push(("code", code));
        let token = request_token(http, &self.grant.token_url, &self.token_form).await?;
        Ok(token.into_bundle(self.grant, self.scope))
    }
}

async fn discover_unless_configured(
    http: &reqwest::Client,
    login: &LoginRequest<'_>,
) -> Result<Option<Discovered>> {
    let cfg = login.config;
    if cfg.authorization_url.is_some() && cfg.token_url.is_some() {
        return Ok(None);
    }
    let mcp_url =
        Url::parse(login.mcp_url).map_err(|e| OAuthError::DiscoveryFailed(e.to_string()))?;
    let trusted_resource = cfg.resource.is_some();
    let found = discover(http, &mcp_url, login.challenge.as_ref(), trusted_resource).await?;
    Ok(Some(found))
}

/// The scopes to ask for, in the order of "Scope Selection Strategy" and "Step-Up Authorization
/// Flow" in the MCP specification 2026-07-28: what is configured, else what the server's
/// challenge names, else what its metadata lists. Permissions found missing come on top, together
/// with those granted before, which a new token would otherwise lack.
fn requested_scope(login: &LoginRequest<'_>, found: Option<&Discovered>) -> Option<String> {
    let configured = login.config.scopes.iter().map(String::as_str);
    let mut scopes: Vec<&str> = configured.collect();
    if scopes.is_empty() {
        let challenge = login.challenge.as_ref();
        scopes.extend(words(challenge.and_then(|c| c.scope.as_deref())));
        if let Some(found) = found {
            if scopes.is_empty() {
                scopes.extend(found.scopes.iter().map(String::as_str));
            }
            // Without it many servers issue no refresh token, and the sign-in ends within an hour.
            let offered = &found.server.scopes_supported;
            let offline = offered.iter().find(|scope| *scope == "offline_access");
            scopes.extend(offline.filter(|_| !scopes.is_empty()).map(String::as_str));
        }
    }
    let same_server = |bundle: &&OAuthTokenBundle| bundle.is_for(login.mcp_url, login.config);
    if let Some(previous) = login.previous.as_ref().filter(same_server) {
        if previous.missing_scope.is_some() {
            scopes.extend(words(previous.scope.as_deref()));
            scopes.extend(words(previous.missing_scope.as_deref()));
        }
    }
    let mut unique = Vec::with_capacity(scopes.len());
    for scope in scopes {
        if !unique.contains(&scope) {
            unique.push(scope);
        }
    }
    (!unique.is_empty()).then(|| unique.join(" "))
}

/// Sent exactly as somebody wrote it: authorization servers compare it as text, and to some a
/// slash added at the end is another resource. An empty setting leaves it out, for servers that
/// accept no resource next to a scope that already names one.
fn resource_indicator(login: &LoginRequest<'_>, found: Option<&Discovered>) -> Option<String> {
    let named = found.and_then(|found| found.resource.as_deref());
    let configured = login.config.resource.as_deref();
    let resource = configured.or(named).unwrap_or(login.mcp_url);
    Some(resource.to_owned()).filter(|resource| !resource.is_empty())
}

fn words(text: Option<&str>) -> impl Iterator<Item = &str> {
    text.unwrap_or_default().split_whitespace()
}

/// Codes and tokens may only travel over TLS, or stay on this machine.
pub(crate) fn secure_endpoint(raw: &str) -> Result<Url> {
    let invalid = |err| OAuthError::DiscoveryFailed(format!("{raw}: {err}"));
    let url = Url::parse(raw).map_err(invalid)?;
    if !matches!(url.scheme(), "http" | "https") || is_exposed(&url) {
        return Err(OAuthError::InsecureEndpoint(raw.to_owned()));
    }
    Ok(url)
}

/// 256 bits of randomness, URL-safe: serves as PKCE verifier and as `state`.
fn random_token() -> String {
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

fn code_challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier))
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    refresh_token: Option<String>,
    token_type: Option<String>,
    expires_in: Option<i64>,
    scope: Option<String>,
}

impl TokenResponse {
    /// A server names the scope only if it granted something other than `requested`.
    fn into_bundle(self, grant: Grant, requested: Option<String>) -> OAuthTokenBundle {
        OAuthTokenBundle {
            access_token: self.access_token,
            refresh_token: self.refresh_token,
            token_type: self.token_type.unwrap_or_else(|| "Bearer".into()),
            expires_at: self.expires_in.map(UtcTime::in_seconds),
            scope: self.scope.or(requested),
            missing_scope: None,
            grant,
        }
    }
}

async fn request_token<F>(
    http: &reqwest::Client,
    token_url: &str,
    form: &F,
) -> Result<TokenResponse>
where
    F: Serialize + ?Sized,
{
    // Checked here as well as at login: a refresh uses an endpoint out of the credential store.
    secure_endpoint(token_url)?;
    // Only the status is reported: an error body may echo the request's secrets.
    let sent = http.post(token_url).form(form).send().await;
    let response = sent.map_err(|err| OAuthError::Unavailable(err.to_string()))?;
    let status = response.status();
    if status.is_server_error() || status == StatusCode::TOO_MANY_REQUESTS {
        return Err(OAuthError::Unavailable(format!("it answered {status}")));
    }
    // Anything but a success, a redirect included: its body is not a token.
    if !status.is_success() {
        let answer = format!("the token endpoint answered {status}");
        return Err(OAuthError::TokenExchange(answer));
    }
    let token = response.json().await;
    token.map_err(|err| OAuthError::TokenExchange(err.to_string()))
}

/// Serves the loopback redirect until a request carries this login's `state`.
///
/// Everything else (favicon requests, port scanners, other local processes) is
/// answered with 404 and ignored, so it can neither abort nor hijack the login.
async fn wait_for_code(listener: &TcpListener, expected: &ExpectedRedirect) -> Result<String> {
    loop {
        let accepted = listener.accept().await;
        let (mut socket, _) = accepted.map_err(|e| OAuthError::CallbackError(e.to_string()))?;
        let target = read_request_target(&mut socket).await;
        let outcome = target.and_then(|target| callback_outcome(&target, expected));
        let (status, message) = match &outcome {
            Some(Ok(_)) => ("200 OK", "Signed in. You can close this window."),
            Some(Err(_)) => (
                "400 Bad Request",
                "Sign-in failed. The program that opened this page says why.",
            ),
            None => ("404 Not Found", "Not found."),
        };
        let page = format!("<!doctype html><meta charset=\"utf-8\"><p>{message}</p>");
        let length = page.len();
        let head =
            format!("HTTP/1.1 {status}\r\nContent-Type: text/html\r\nContent-Length: {length}");
        let response = format!("{head}\r\nConnection: close\r\n\r\n{page}");
        // The browser may already be gone; the login does not depend on the page.
        let _ = socket.write_all(response.as_bytes()).await;
        if let Some(result) = outcome {
            return result;
        }
    }
}

/// The request target of an HTTP request line, such as `/callback?code=...`.
async fn read_request_target(socket: &mut TcpStream) -> Option<String> {
    let mut line = String::new();
    let mut reader = BufReader::new(socket.take(MAX_REQUEST_LINE));
    let read = tokio::time::timeout(REQUEST_TIMEOUT, reader.read_line(&mut line));
    read.await.ok()?.ok()?;
    line.split_whitespace().nth(1).map(str::to_owned)
}

/// `None` unless the request is the redirect of this login attempt.
fn callback_outcome(target: &str, expected: &ExpectedRedirect) -> Option<Result<String>> {
    let url = Url::parse(&format!("http://127.0.0.1{target}")).ok()?;
    let params: HashMap<_, _> = url.query_pairs().collect();
    let param = |name: &str| params.get(name).map_or("", |value| value.as_ref());
    if url.path() != "/callback" || param("state") != expected.state {
        return None;
    }
    let failed = |reason: String| Err(OAuthError::CallbackError(reason));
    // RFC 9207: an answer in the name of another server may carry a code that belongs to it.
    // Nothing else it says is shown.
    let wrong_issuer = match (params.get("iss"), &expected.issuer) {
        (Some(named), Some(issuer)) => named.as_ref() != issuer,
        (None, _) => expected.issuer_required,
        (Some(_), None) => false,
    };
    if wrong_issuer {
        let reason = "the answer does not come from the authorization server that was asked";
        return Some(failed(reason.into()));
    }
    Some(match (param("error"), param("code")) {
        ("", "") => failed("the redirect carried no authorization code".into()),
        ("", code) => Ok(code.to_owned()),
        (error, _) => failed(
            format!("{error} {}", param("error_description"))
                .trim()
                .into(),
        ),
    })
}

fn open_browser(url: &Url) -> std::io::Result<()> {
    // Windows: not `cmd /C start`. cmd treats the `&` between query parameters
    // as a command separator, which would let a hostile endpoint run commands.
    let (program, args): (&str, &[&str]) = if cfg!(target_os = "macos") {
        ("open", &[])
    } else if cfg!(windows) {
        ("rundll32", &["url.dll,FileProtocolHandler"])
    } else {
        ("xdg-open", &[])
    };
    let mut command = Command::new(program);
    command.args(args).arg(url.as_str());
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command.spawn().map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MemorySecretStore;

    fn bundle(expires_in_secs: Option<i64>) -> OAuthTokenBundle {
        OAuthTokenBundle {
            access_token: "access".into(),
            refresh_token: Some("refresh".into()),
            token_type: "Bearer".into(),
            expires_at: expires_in_secs.map(UtcTime::in_seconds),
            grant: Grant {
                client_id: "client-1".into(),
                ..Grant::default()
            },
            ..OAuthTokenBundle::default()
        }
    }

    /// A bundle past its lifetime whose refresh goes to `token_url`.
    fn expired(token_url: String) -> OAuthTokenBundle {
        let mut expired = bundle(Some(-5));
        expired.grant.token_url = token_url;
        expired
    }

    fn redirect(issuer: Option<&str>, issuer_required: bool) -> ExpectedRedirect {
        ExpectedRedirect {
            state: "expected".into(),
            issuer: issuer.map(str::to_owned),
            issuer_required,
        }
    }

    fn login<'a>(mcp_url: &'a str, config: &'a OAuthConfig) -> LoginRequest<'a> {
        LoginRequest {
            mcp_url,
            config,
            challenge: None,
            previous: None,
        }
    }

    fn config(token_url: Option<String>) -> OAuthConfig {
        OAuthConfig {
            authorization_url: Some("https://login.example.com/authorize?tenant=a".into()),
            token_url,
            client_id: "client-1".into(),
            scopes: vec!["read".into(), "offline_access".into()],
            resource: Some("https://mcp.example.com".into()),
            ..OAuthConfig::default()
        }
    }

    /// Answers one HTTP request with `body` and hands back what was sent.
    async fn serve_once(body: &'static str) -> (String, tokio::task::JoinHandle<String>) {
        serve_status("200 OK", body).await
    }

    async fn serve_status(
        status: &'static str,
        body: &'static str,
    ) -> (String, tokio::task::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/token", listener.local_addr().unwrap());
        let request = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut received = String::new();
            while !is_complete(&received) {
                let mut chunk = [0u8; 2048];
                let read = socket.read(&mut chunk).await.unwrap();
                received.push_str(std::str::from_utf8(&chunk[..read]).unwrap());
            }
            let head = "Content-Type: application/json\r\nConnection: close";
            let length = body.len();
            let reply =
                format!("HTTP/1.1 {status}\r\n{head}\r\nContent-Length: {length}\r\n\r\n{body}");
            socket.write_all(reply.as_bytes()).await.unwrap();
            received
        });
        (url, request)
    }

    /// Whether the headers and the announced body length have fully arrived.
    fn is_complete(request: &str) -> bool {
        let Some((head, body)) = request.split_once("\r\n\r\n") else {
            return false;
        };
        let announced = head.lines().find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse::<usize>().unwrap())
        });
        body.len() >= announced.unwrap_or(0)
    }

    async fn get(addr: &str, target: &str) -> String {
        let mut socket = TcpStream::connect(addr).await.unwrap();
        let request = format!("GET {target} HTTP/1.1\r\nHost: {addr}\r\n\r\n");
        socket.write_all(request.as_bytes()).await.unwrap();
        let mut response = String::new();
        socket.read_to_string(&mut response).await.unwrap();
        response
    }

    fn http() -> reqwest::Client {
        reqwest::Client::builder().no_proxy().build().unwrap()
    }

    #[test]
    fn challenge_matches_the_rfc_7636_test_vector() {
        assert_eq!(
            code_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn verifiers_are_long_url_safe_and_unique() {
        let (first, second) = (random_token(), random_token());
        assert_eq!(first.len(), 43);
        assert!(first
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
        assert_ne!(first, second);
    }

    #[test]
    fn only_the_matching_redirect_ends_the_login() {
        // (request target, outcome: None = ignored, Some(Ok(code)), Some(Err(text)))
        let cases = [
            ("/callback?code=abc&state=expected", Some(Ok("abc"))),
            ("/callback?state=expected&code=a%2Fb", Some(Ok("a/b"))),
            ("/callback?code=abc&state=wrong", None),
            ("/callback?code=abc", None),
            ("/other?code=abc&state=expected", None),
            ("/favicon.ico", None),
            ("not a target", None),
            (
                "/callback?error=access_denied&error_description=No+consent&state=expected",
                Some(Err("access_denied No consent")),
            ),
            ("/callback?error=access_denied&state=wrong", None),
            (
                "/callback?state=expected",
                Some(Err("no authorization code")),
            ),
        ];
        for (target, expected) in cases {
            let outcome = callback_outcome(target, &redirect(None, false));
            match (outcome, expected) {
                (None, None) => {}
                (Some(Ok(code)), Some(Ok(expected))) => assert_eq!(code, expected, "{target}"),
                (Some(Err(err)), Some(Err(expected))) => {
                    assert!(err.to_string().contains(expected), "{target}: {err}");
                }
                (outcome, _) => panic!("{target}: unexpected {:?}", outcome.map(|r| r.is_ok())),
            }
        }
    }

    #[test]
    fn endpoints_must_be_https_or_loopback() {
        // (endpoint, accepted)
        let cases = [
            ("https://login.example.com/authorize", true),
            ("http://127.0.0.1:8080/token", true),
            ("http://localhost/token", true),
            ("http://[::1]:9000/token", true),
            ("http://login.example.com/authorize", false),
            ("http://127.0.0.1.example.com/token", false),
            ("file:///etc/passwd", false),
            ("javascript:alert(1)", false),
            ("not a url", false),
        ];
        for (endpoint, accepted) in cases {
            assert_eq!(secure_endpoint(endpoint).is_ok(), accepted, "{endpoint}");
        }
    }

    #[test]
    fn tokens_expire_a_minute_early() {
        // (seconds until expiry, expired)
        let cases = [
            (None, false),
            (Some(3600), false),
            (Some(30), true),
            (Some(-5), true),
        ];
        for (expires_in, expired) in cases {
            assert_eq!(bundle(expires_in).is_expired(), expired, "{expires_in:?}");
        }
    }

    #[test]
    fn bundles_round_trip_through_the_secret_store() {
        let store = MemorySecretStore::default();
        assert!(OAuthTokenBundle::load_from_store(&store, "docs").is_none());

        bundle(Some(3600)).save_to_store(&store, "docs").unwrap();
        let loaded = OAuthTokenBundle::load_from_store(&store, "docs").unwrap();
        assert_eq!(loaded.access_token, "access");
        assert!(OAuthTokenBundle::load_from_store(&store, "other").is_none());

        OAuthTokenBundle::delete_from_store(&store, "docs").unwrap();
        assert!(OAuthTokenBundle::load_from_store(&store, "docs").is_none());
    }

    #[tokio::test]
    async fn login_ignores_stray_requests_and_proves_possession_of_the_verifier() {
        let (token_url, token_request) =
            serve_once(r#"{"access_token":"at-1","refresh_token":"rt-1","expires_in":3600}"#).await;
        let config = config(Some(token_url.clone()));
        let login = PkceLogin::begin(&http(), login("https://mcp.example.com/mcp", &config))
            .await
            .unwrap();

        let authorize = Url::parse(login.authorize_url()).unwrap();
        let query: HashMap<_, _> = authorize.query_pairs().into_owned().collect();
        assert_eq!(authorize.host_str(), Some("login.example.com"));
        assert_eq!(query["tenant"], "a");
        assert_eq!(query["response_type"], "code");
        assert_eq!(query["client_id"], "client-1");
        assert_eq!(query["code_challenge_method"], "S256");
        assert_eq!(query["scope"], "read offline_access");
        assert_eq!(query["resource"], "https://mcp.example.com");
        let redirect = Url::parse(&query["redirect_uri"]).unwrap();
        assert_eq!(redirect.host_str(), Some("127.0.0.1"));
        let addr = format!("127.0.0.1:{}", redirect.port().unwrap());
        assert!(login.listener.local_addr().unwrap().ip().is_loopback());

        let (challenge, state) = (query["code_challenge"].clone(), query["state"].clone());
        let browser = tokio::spawn(async move {
            let stray = get(&addr, "/favicon.ico").await;
            let forged = get(&addr, "/callback?code=evil&state=guess").await;
            let real = get(&addr, &format!("/callback?code=good&state={state}")).await;
            (stray, forged, real)
        });
        let tokens = login.finish(&http()).await.unwrap();

        let (stray, forged, real) = browser.await.unwrap();
        assert!(stray.starts_with("HTTP/1.1 404") && forged.starts_with("HTTP/1.1 404"));
        assert!(real.starts_with("HTTP/1.1 200"));
        assert_eq!(tokens.access_token, "at-1");
        assert_eq!(tokens.grant.token_url, token_url);
        assert_eq!(tokens.scope.as_deref(), Some("read offline_access"));
        assert!(tokens.is_for("https://mcp.example.com/mcp", &config));
        assert!(!tokens.is_expired());

        let request = token_request.await.unwrap();
        let body = request.rsplit("\r\n\r\n").next().unwrap();
        let form: HashMap<_, _> = url::form_urlencoded::parse(body.as_bytes()).collect();
        assert_eq!(form["grant_type"], "authorization_code");
        assert_eq!(form["code"], "good");
        assert_eq!(form["redirect_uri"], query["redirect_uri"]);
        assert_eq!(code_challenge(&form["code_verifier"]), challenge);
    }

    #[tokio::test]
    async fn refresh_uses_the_remembered_endpoint_and_keeps_the_refresh_token() {
        let (token_url, token_request) = serve_once(r#"{"access_token":"at-2"}"#).await;

        let refreshed = expired(token_url).refresh(&http()).await.unwrap();

        assert_eq!(refreshed.access_token, "at-2");
        assert_eq!(refreshed.refresh_token.as_deref(), Some("refresh"));
        assert_eq!(refreshed.token_type, "Bearer");
        let request = token_request.await.unwrap();
        assert!(request.contains("grant_type=refresh_token"));
        assert!(request.contains("refresh_token=refresh"));
    }

    #[tokio::test]
    async fn an_answer_that_is_not_a_success_carries_no_token() {
        let (token_url, _request) = serve_status("302 Found", r#"{"access_token":"at-2"}"#).await;

        let Err(error) = expired(token_url).refresh(&http()).await else {
            panic!("a redirect was taken for a token");
        };

        assert!(error.to_string().contains("302"), "{error}");
    }

    #[tokio::test]
    async fn refresh_without_a_refresh_token_fails_without_a_request() {
        let stored = OAuthTokenBundle {
            refresh_token: None,
            ..bundle(Some(-5))
        };
        assert!(stored.refresh(&http()).await.is_err());
    }

    #[test]
    fn an_answer_in_the_name_of_another_issuer_ends_the_login() {
        const OURS: &str = "https://login.example.com/tenant";
        // (iss parameter, recorded issuer, always announced, accepted)
        let cases = [
            (
                "&iss=https%3A%2F%2Flogin.example.com%2Ftenant",
                Some(OURS),
                true,
                true,
            ),
            (
                "&iss=https%3A%2F%2Flogin.example.com%2Ftenant",
                Some(OURS),
                false,
                true,
            ),
            (
                "&iss=https%3A%2F%2Flogin.example.com%2Ftenant%2F",
                Some(OURS),
                false,
                false,
            ),
            ("&iss=https%3A%2F%2Fevil.example", Some(OURS), false, false),
            ("&iss=", Some(OURS), false, false),
            ("", Some(OURS), true, false),
            ("", Some(OURS), false, true),
            ("", None, false, true),
        ];
        for (iss, issuer, required, accepted) in cases {
            for answer in ["code=abc", "error=access_denied&error_description=lies"] {
                let target = format!("/callback?{answer}&state=expected{iss}");
                let outcome = callback_outcome(&target, &redirect(issuer, required)).unwrap();
                let text = outcome.unwrap_or_else(|error| error.to_string());
                let refused = text.contains("does not come from");
                assert_eq!(refused, !accepted, "{target}: {text}");
                assert_eq!(text.contains("lies"), accepted && answer.contains("lies"));
            }
        }
    }

    #[test]
    fn tokens_are_only_for_the_server_client_and_issuer_they_were_issued_to() {
        const SERVER: &str = "https://mcp.example.com/mcp";
        let mut tokens = bundle(None);
        tokens.grant.mcp_url = SERVER.into();
        tokens.grant.token_url = "https://login.example.com/token".into();
        let other_client = OAuthConfig {
            client_id: "client-2".into(),
            ..config(None)
        };
        // (address, configuration, usable)
        let cases = [
            (SERVER, config(None), true),
            (
                SERVER,
                config(Some("https://login.example.com/token".into())),
                true,
            ),
            (
                SERVER,
                config(Some("https://other.example.com/token".into())),
                false,
            ),
            (SERVER, other_client, false),
            ("https://mcp.example.com/other", config(None), false),
            ("https://evil.example/mcp", config(None), false),
        ];
        for (mcp_url, config, usable) in cases {
            assert_eq!(tokens.is_for(mcp_url, &config), usable, "{mcp_url}");
        }
    }

    /// Answers requests by path until the test ends; other paths get 404. `{origin}` in a
    /// document stands for the address of this server. Returns the origin.
    async fn serve_documents(documents: Vec<(&'static str, &'static str)>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let own = origin.clone();
        tokio::spawn(async move {
            loop {
                let (mut socket, _) = listener.accept().await.unwrap();
                let target = read_request_target(&mut socket).await.unwrap_or_default();
                let document = documents.iter().find(|(path, _)| *path == target);
                let (status, body) = match document {
                    Some((_, body)) => ("200 OK", body.replace("{origin}", &own)),
                    None => ("404 Not Found", String::new()),
                };
                let length = body.len();
                let head = format!("HTTP/1.1 {status}\r\nContent-Length: {length}");
                let reply = format!("{head}\r\nConnection: close\r\n\r\n{body}");
                let _ = socket.write_all(reply.as_bytes()).await;
            }
        });
        origin
    }

    const TENANT: (&str, &str) = (
        "/tenant/.well-known/openid-configuration",
        r#"{"issuer":"{origin}/tenant","authorization_endpoint":"{origin}/tenant/authorize",
            "token_endpoint":"{origin}/tenant/token","scopes_supported":["offline_access"]}"#,
    );

    fn query(login: &PkceLogin) -> HashMap<String, String> {
        login.authorize_url.query_pairs().into_owned().collect()
    }

    #[tokio::test]
    async fn the_challenge_leads_to_the_tenant_and_its_resource_is_kept_as_written() {
        let origin = serve_documents(vec![
            (
                "/meta/docs",
                r#"{"resource":"{origin}/docs/mcp","authorization_servers":["{origin}/tenant"],
                    "scopes_supported":["listed"]}"#,
            ),
            (
                "/.well-known/oauth-protected-resource",
                r#"{"resource":"{origin}","authorization_servers":["{origin}/wrong"]}"#,
            ),
            TENANT,
        ])
        .await;
        let mcp_url = format!("{origin}/docs/mcp");
        let config = OAuthConfig {
            client_id: "client-1".into(),
            ..OAuthConfig::default()
        };
        let challenge = Challenge {
            resource_metadata: Some(format!("{origin}/meta/docs")),
            scope: Some("docs.read".into()),
            ..Challenge::default()
        };
        let request = LoginRequest {
            challenge: Some(challenge),
            ..login(&mcp_url, &config)
        };

        let begun = PkceLogin::begin(&http(), request).await.unwrap();

        assert_eq!(begun.grant.token_url, format!("{origin}/tenant/token"));
        assert_eq!(begun.redirect.issuer, Some(format!("{origin}/tenant")));
        let sent = query(&begun);
        assert_eq!(sent["resource"], mcp_url);
        assert_eq!(sent["scope"], "docs.read offline_access");
        assert!(begun.token_form.contains(&("resource", mcp_url)));
    }

    #[tokio::test]
    async fn servers_under_different_paths_of_a_host_have_their_own_metadata() {
        let origin = serve_documents(vec![
            (
                "/.well-known/oauth-protected-resource/docs/mcp",
                r#"{"resource":"{origin}/docs/","authorization_servers":["{origin}/tenant"],
                    "scopes_supported":["listed"]}"#,
            ),
            (
                "/.well-known/oauth-protected-resource/payroll/mcp",
                r#"{"resource":"{origin}/docs","authorization_servers":["{origin}/tenant"]}"#,
            ),
            TENANT,
        ])
        .await;
        let config = OAuthConfig::default();

        let docs = format!("{origin}/docs/mcp");
        let begun = PkceLogin::begin(&http(), login(&docs, &config)).await;
        let sent = query(&begun.unwrap());
        assert_eq!(sent["resource"], format!("{origin}/docs/"));
        assert_eq!(sent["scope"], "listed offline_access");

        // A server that claims to be another one gets no token for it, unless the user says so.
        let payroll = format!("{origin}/payroll/mcp");
        let Err(error) = PkceLogin::begin(&http(), login(&payroll, &config)).await else {
            panic!("a server passed itself off as another one");
        };
        assert!(error.to_string().contains("set `resource`"), "{error}");
        // (configured resource, sent)
        for (resource, expected) in [("api://docs", Some("api://docs")), ("", None)] {
            let config = OAuthConfig {
                resource: Some(resource.into()),
                ..OAuthConfig::default()
            };
            let begun = PkceLogin::begin(&http(), login(&payroll, &config)).await;
            let sent = query(&begun.unwrap());
            assert_eq!(sent.get("resource").map(String::as_str), expected);
        }
    }

    #[tokio::test]
    async fn metadata_in_the_name_of_another_issuer_is_not_used() {
        let origin = serve_documents(vec![(
            "/.well-known/oauth-authorization-server",
            r#"{"issuer":"https://login.example.com","authorization_endpoint":"{origin}/a",
                "token_endpoint":"{origin}/t"}"#,
        )])
        .await;
        let begun = PkceLogin::begin(&http(), login(&origin, &OAuthConfig::default())).await;
        assert!(matches!(begun, Err(OAuthError::DiscoveryFailed(_))));
    }

    #[test]
    fn a_sign_in_for_missing_permissions_keeps_the_granted_ones() {
        const SERVER: &str = "https://mcp.example.com/mcp";
        let config = config(None);
        let mut previous = bundle(None);
        previous.grant.mcp_url = SERVER.into();
        previous.scope = Some("read write".into());
        let scope = |previous: &OAuthTokenBundle| {
            let request = LoginRequest {
                previous: Some(previous.clone()),
                ..login(SERVER, &config)
            };
            requested_scope(&request, None).unwrap()
        };

        assert_eq!(scope(&previous), "read offline_access");
        previous.missing_scope = Some("delete read".into());
        assert_eq!(scope(&previous), "read offline_access write delete");
        previous.grant.mcp_url = "https://other.example.com/mcp".into();
        assert_eq!(scope(&previous), "read offline_access");
    }
}
