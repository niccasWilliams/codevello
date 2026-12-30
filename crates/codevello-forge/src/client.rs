//! Requests to one server with one token.
//!
//! The token is sent to the address the user signed in to and nowhere else. No redirect is
//! followed by the HTTP library; the few that are followed are checked here first.

use crate::address::Address;
use crate::error::{optional, ForgeError};
use crate::field::{flag, number, text};
use crate::log::Logs;
use codevello_core::{ca_bundle, is_exposed, is_loopback, SecretRedactor};
use reqwest::header::{HeaderMap, HeaderValue, ETAG, IF_NONE_MATCH, LINK, LOCATION, RETRY_AFTER};
use reqwest::redirect::Policy;
use reqwest::{Certificate, Method, Response, StatusCode};
use serde_json::Value;
use std::collections::HashMap;
use std::error::Error as _;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use url::Url;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// Longest silence while waiting for an answer or its next part.
const IDLE_TIMEOUT: Duration = Duration::from_secs(30);
/// For a whole answer other than a log.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_ANSWER_BYTES: usize = 16 * 1024 * 1024;
const MAX_REDIRECTS: usize = 3;
const MAX_KEPT_ANSWERS: usize = 200;
const MAX_ERROR_CHARS: usize = 400;
/// A pause this short is waited for, once; a longer one is reported.
const SHORT_PAUSE: Duration = Duration::from_secs(2);
/// If the server asks for a pause without saying how long.
const UNKNOWN_PAUSE: Duration = Duration::from_secs(30);
const PER_PAGE: &str = "100";

/// How long an answer counts without asking again. After that the server is asked whether it
/// has changed, which costs it and the network little.
pub(crate) const LIVE: Duration = Duration::from_secs(2);
pub(crate) const STEADY: Duration = Duration::from_secs(60);

struct Kept {
    since: Instant,
    etag: Option<HeaderValue>,
    answer: Answer,
}

#[derive(Clone)]
struct Answer {
    body: Arc<Value>,
    /// The query of the next page, if there is one.
    next: Option<String>,
}

pub struct Client {
    pub(crate) address: Address,
    token: HeaderValue,
    http: reqwest::Client,
    pub(crate) redactor: SecretRedactor,
    kept: Mutex<HashMap<Url, Kept>>,
    /// The server asked not to be asked before this.
    resting: Mutex<Option<Instant>>,
    pub(crate) logs: Logs,
    /// The server is older than 19.2 and lists downstream pipelines under their former name.
    pub(crate) old_bridges: AtomicBool,
}

/// What the API says about a project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Project {
    pub id: u64,
    /// As it is now; an address may still have a former path.
    pub path: String,
    pub default_branch: Option<String>,
    pub url: String,
    /// The role of the user here: 20 Reporter, 30 Developer, 40 Maintainer, 50 Owner. `None` if
    /// GitLab does not say, as for administrators.
    pub level: Option<u64>,
    pub archived: bool,
}

pub(crate) fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Client {
    pub fn new(
        address: Address,
        token: &str,
        redactor: SecretRedactor,
    ) -> Result<Self, ForgeError> {
        redactor.register_secret(token);
        let token = token.trim();
        // The value is never echoed.
        let mut header = HeaderValue::from_str(token)
            .ok()
            .filter(|_| !token.is_empty())
            .ok_or_else(|| {
                ForgeError::Address("This is not a token: it has blanks or line breaks.".into())
            })?;
        header.set_sensitive(true);
        let http = http_client(&address)?;
        Ok(Self {
            address,
            token: header,
            http,
            redactor,
            kept: Mutex::default(),
            resting: Mutex::default(),
            logs: Logs::default(),
            old_bridges: AtomicBool::new(false),
        })
    }

    pub fn address(&self) -> &Address {
        &self.address
    }

    /// Whether this client was made for `token`.
    pub fn uses(&self, token: &str) -> bool {
        self.token.as_bytes() == token.trim().as_bytes()
    }

    /// An address below a project.
    pub(crate) fn at(&self, project: u64, parts: &[&str], query: &[(&str, &str)]) -> Url {
        let id = project.to_string();
        let parts: Vec<&str> = ["projects", &id].iter().chain(parts).copied().collect();
        self.address.api(&parts, query)
    }

    /// The project with this path, for the ids everything else is asked with.
    pub async fn project(&self, path: &str) -> Result<Project, ForgeError> {
        let url = self.address.api(&["projects", path], &[]);
        let found = self.get(url, STEADY).await.map_err(|error| match error {
            ForgeError::NotFound(_) => ForgeError::NotFound(format!(
                "GitLab knows no project {path} for this user. It also says so for a project you \
                 may not see: check the address of the remote, or ask for access."
            )),
            error => error,
        })?;
        let level = |of: &str| number(&found, &format!("/permissions/{of}/access_level"));
        Ok(Project {
            id: number(&found, "/id").ok_or_else(|| not_gitlab(&self.address))?,
            path: text(&found, "/path_with_namespace").unwrap_or_else(|| path.to_owned()),
            default_branch: text(&found, "/default_branch"),
            url: text(&found, "/web_url").unwrap_or_default(),
            level: level("project_access").max(level("group_access")),
            archived: flag(&found, "/archived"),
        })
    }

    pub(crate) async fn get(&self, url: Url, fresh: Duration) -> Result<Arc<Value>, ForgeError> {
        Ok(self.answer(url, fresh).await?.body)
    }

    /// The same without anything kept from before: what a change is decided on.
    pub(crate) async fn get_now(&self, url: Url) -> Result<Arc<Value>, ForgeError> {
        self.get(url, Duration::ZERO).await
    }

    /// Up to `limit` entries of a list, and whether there are more.
    pub(crate) async fn pages(
        &self,
        mut url: Url,
        limit: usize,
        fresh: Duration,
    ) -> Result<(Vec<Value>, bool), ForgeError> {
        if !url.query_pairs().any(|(name, _)| name == "per_page") {
            url.query_pairs_mut().append_pair("per_page", PER_PAGE);
        }
        let mut entries = Vec::new();
        loop {
            let answer = self.answer(url.clone(), fresh).await?;
            let page = answer.body.as_array();
            let page = page.ok_or_else(|| not_gitlab(&self.address))?;
            entries.extend(page.iter().cloned());
            let more = answer.next.filter(|_| !page.is_empty());
            if entries.len() >= limit || more.is_none() {
                let cut = entries.len() > limit || more.is_some();
                entries.truncate(limit);
                return Ok((entries, cut));
            }
            url.set_query(more.as_deref());
        }
    }

    async fn answer(&self, url: Url, fresh: Duration) -> Result<Answer, ForgeError> {
        let mut headers = HeaderMap::new();
        if let Some(kept) = locked(&self.kept).get(&url) {
            if kept.since.elapsed() < fresh {
                return Ok(kept.answer.clone());
            }
            if let Some(etag) = &kept.etag {
                headers.insert(IF_NONE_MATCH, etag.clone());
            }
        }
        let response = self.fetch(url.clone(), headers).await?;
        if response.status() == StatusCode::NOT_MODIFIED {
            if let Some(kept) = locked(&self.kept).get_mut(&url) {
                kept.since = Instant::now();
                return Ok(kept.answer.clone());
            }
            // Pushed out meanwhile.
            return Err(ForgeError::Server("The answer was lost. Try again.".into()));
        }
        let etag = response.headers().get(ETAG).cloned();
        let next = next_page(&url, response.headers());
        let body = self.body(response).await?;
        let body = serde_json::from_slice(&body).map_err(|_| not_gitlab(&self.address))?;
        let answer = Answer {
            body: Arc::new(body),
            next,
        };
        let mut kept = locked(&self.kept);
        if kept.len() >= MAX_KEPT_ANSWERS && !kept.contains_key(&url) {
            let oldest = kept.iter().min_by_key(|(_, kept)| kept.since);
            if let Some(oldest) = oldest.map(|(url, _)| url.clone()) {
                kept.remove(&oldest);
            }
        }
        let one = Kept {
            since: Instant::now(),
            etag,
            answer: answer.clone(),
        };
        kept.insert(url, one);
        Ok(answer)
    }

    /// The bytes behind an address of the API. They are not kept here.
    pub(crate) async fn raw(&self, url: Url) -> Result<Vec<u8>, ForgeError> {
        let response = self.fetch(url, HeaderMap::new()).await?;
        self.body(response).await
    }

    /// Asks a question in GraphQL. It is sent as a `POST`, but a `query` can change nothing.
    pub(crate) async fn query(
        &self,
        query: &'static str,
        variables: Value,
    ) -> Result<Value, ForgeError> {
        debug_assert!(query.starts_with("query"));
        let request = self.authorized(Method::POST, self.address.graphql())?;
        let body = serde_json::json!({ "query": query, "variables": variables });
        let sent = request.timeout(ANSWER_TIMEOUT).json(&body).send().await;
        let response = sent.map_err(|error| self.offline(&error))?;
        if !response.status().is_success() {
            return Err(self.failure(response, false).await);
        }
        let body = self.body(response).await?;
        serde_json::from_slice(&body).map_err(|_| not_gitlab(&self.address))
    }

    /// A `GET` that follows the redirects GitLab sends for a project that has moved. A success
    /// or `304 Not Modified` comes back.
    async fn fetch(&self, mut url: Url, headers: HeaderMap) -> Result<Response, ForgeError> {
        let mut waited = false;
        for _ in 0..=MAX_REDIRECTS {
            let request = self
                .authorized(Method::GET, url.clone())?
                .headers(headers.clone())
                .timeout(ANSWER_TIMEOUT);
            let response = request.send().await.map_err(|error| self.offline(&error))?;
            let status = response.status();
            if status.is_success() || status == StatusCode::NOT_MODIFIED {
                return Ok(response);
            }
            if status.is_redirection() {
                url = self.redirected(&response)?;
                continue;
            }
            let error = self.failure(response, false).await;
            match error {
                ForgeError::RateLimited(Some(seconds))
                    if !waited && Duration::from_secs(seconds) <= SHORT_PAUSE =>
                {
                    waited = true;
                    tokio::time::sleep(Duration::from_secs(seconds)).await;
                    *locked(&self.resting) = None;
                }
                error => return Err(error),
            }
        }
        Err(ForgeError::Server(format!(
            "{} redirects in circles.",
            self.address.name()
        )))
    }

    /// A request with the token, unless the server asked for a pause that is not over.
    fn authorized(&self, method: Method, url: Url) -> Result<reqwest::RequestBuilder, ForgeError> {
        if let Some(until) = *locked(&self.resting) {
            let left = until.saturating_duration_since(Instant::now());
            if !left.is_zero() {
                return Err(ForgeError::RateLimited(Some(left.as_secs() + 1)));
            }
        }
        let request = self.http.request(method, url);
        Ok(request.header("PRIVATE-TOKEN", self.token.clone()))
    }

    fn redirected(&self, response: &Response) -> Result<Url, ForgeError> {
        let target = redirect_target(response);
        if let Some(url) = target.as_ref().and_then(|url| self.address.within(url)) {
            return Ok(url);
        }
        // Only the origin: the rest can carry a sign-in token.
        let place = target.map_or_else(
            || "an unknown address".to_owned(),
            |url| url.origin().ascii_serialization(),
        );
        Err(ForgeError::Server(format!(
            "{} redirects to {place}. The token was not sent there. If GitLab has moved, sign in \
             with its new address.",
            self.address.name()
        )))
    }

    /// Sends a change, once. Whatever comes of it, answers kept from before no longer count.
    pub(crate) async fn change(
        &self,
        method: Method,
        url: Url,
        body: Option<&Value>,
    ) -> Result<Value, ForgeError> {
        let mut request = self.authorized(method, url)?.timeout(ANSWER_TIMEOUT);
        if let Some(body) = body {
            request = request.json(body);
        }
        let sent = request.send().await;
        locked(&self.kept).clear();
        let response = sent.map_err(|error| {
            let offline = self.offline(&error);
            match offline {
                // Without a connection nothing was sent.
                ForgeError::Offline(why) if !error.is_connect() => ForgeError::Unanswered(why),
                offline => offline,
            }
        })?;
        if !response.status().is_success() {
            return Err(match self.failure(response, true).await {
                // A proxy that lost patience, or a server that stumbled after it was done.
                ForgeError::Server(why) => ForgeError::Unanswered(why),
                error => error,
            });
        }
        // The status says that it was done; the body only tells more.
        let body = self.body(response).await.unwrap_or_default();
        Ok(serde_json::from_slice(&body).unwrap_or_default())
    }

    /// The log of a job from byte `from` on.
    pub(crate) async fn trace(
        &self,
        project: u64,
        job: u64,
        from: u64,
    ) -> Result<Option<Response>, ForgeError> {
        let url = self.at(project, &["jobs", &job.to_string(), "trace"], &[]);
        self.stored(url, from).await.map_err(|error| match error {
            ForgeError::NotFound(_) => ForgeError::NotFound(
                "GitLab has no log for this job: it has not started, the log was erased, or you \
                 may not see it."
                    .into(),
            ),
            error => error,
        })
    }

    /// One file a job kept, or `None` if there is no such file. It is not kept here.
    pub(crate) async fn artifact(
        &self,
        project: u64,
        job: u64,
        path: &str,
        limit: u64,
    ) -> Result<Option<Vec<u8>>, ForgeError> {
        let id = job.to_string();
        let parts = ["jobs", &id, "artifacts"].into_iter();
        let parts: Vec<&str> = parts.chain(path.split('/')).collect();
        let answer = optional(self.stored(self.at(project, &parts, &[]), 0).await)?;
        let Some(mut response) = answer.flatten() else {
            return Ok(None);
        };
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|error| self.offline(&error))?
        {
            bytes.extend_from_slice(&chunk);
            if bytes.len() as u64 > limit {
                return Err(ForgeError::Server(format!("The file {path} is too large.")));
            }
        }
        Ok(Some(bytes))
    }

    /// Something a job left behind, from byte `from` on. It may lie in another place, such as a
    /// bucket: the server then answers with an address that needs no token, and gets none.
    async fn stored(&self, url: Url, from: u64) -> Result<Option<Response>, ForgeError> {
        let range = format!("bytes={from}-");
        let ranged = |request: reqwest::RequestBuilder| {
            // A part of something compressed could not be read.
            let request = request.header("Accept-Encoding", "identity");
            if from > 0 {
                request.header("Range", &range)
            } else {
                request
            }
        };
        let request = ranged(self.authorized(Method::GET, url)?);
        let mut response = request.send().await.map_err(|error| self.offline(&error))?;
        if response.status().is_redirection() {
            let target = redirect_target(&response).filter(|url| !is_exposed(url));
            let target = target.ok_or_else(|| {
                ForgeError::Server("GitLab keeps this at an address that is not safe.".into())
            })?;
            let request = match self.address.within(&target) {
                Some(url) => self.authorized(Method::GET, url)?,
                None => self.http.get(target),
            };
            let sent = ranged(request).send().await;
            response = sent.map_err(|error| self.offline(&error))?;
            if response.status().is_redirection() {
                return Err(ForgeError::Server("It is not where GitLab says.".into()));
            }
        }
        if response.status() == StatusCode::RANGE_NOT_SATISFIABLE {
            return Ok(None);
        }
        if response.status().is_success() {
            return Ok(Some(response));
        }
        Err(self.failure(response, false).await)
    }

    async fn body(&self, mut response: Response) -> Result<Vec<u8>, ForgeError> {
        let mut body = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|error| self.offline(&error))?
        {
            body.extend_from_slice(&chunk);
            if body.len() > MAX_ANSWER_BYTES {
                return Err(ForgeError::Server(
                    "The answer of GitLab is too long.".into(),
                ));
            }
        }
        Ok(body)
    }

    /// What a refusal means. `change` tells which scope would have been needed.
    async fn failure(&self, response: Response, change: bool) -> ForgeError {
        let status = response.status().as_u16();
        let wait = response.headers().get(RETRY_AFTER);
        let wait = wait.and_then(|wait| wait.to_str().ok()?.trim().parse::<u64>().ok());
        let body = self.body(response).await.unwrap_or_default();
        let payload: Value = serde_json::from_slice(&body).unwrap_or_default();
        let message = self.scrub(&error_text(&payload));
        match status {
            401 => ForgeError::SignedOut(self.address.name()),
            403 => forbidden(&payload, &message, change),
            404 => ForgeError::NotFound(
                "GitLab does not find this. It says the same for what you may not see.".into(),
            ),
            429 => {
                let pause = wait.map_or(UNKNOWN_PAUSE, Duration::from_secs);
                *locked(&self.resting) = Instant::now().checked_add(pause);
                ForgeError::RateLimited(wait)
            }
            500.. => ForgeError::Server(format!(
                "{} has a problem of its own (HTTP {status}). Try again shortly.",
                self.address.name()
            )),
            _ if message.is_empty() => ForgeError::Refused {
                status,
                message: format!("HTTP {status}"),
            },
            _ => ForgeError::Refused { status, message },
        }
    }

    /// Redacts first, so that cutting can never leave half a secret behind.
    fn scrub(&self, text: &str) -> String {
        let text = self.redactor.redact(text);
        text.chars().take(MAX_ERROR_CHARS).collect()
    }

    pub(crate) fn offline(&self, error: &reqwest::Error) -> ForgeError {
        // The address in the message may carry a signature in its query, so only causes are read.
        let causes = std::iter::successors(error.source(), |&cause| cause.source());
        let detail: Vec<String> = causes.map(ToString::to_string).collect();
        let detail = self.scrub(&detail.join(": "));
        let lower = detail.to_ascii_lowercase();
        let host = self.address.name();
        let why = if lower.contains("certificate") || lower.contains("unknownissuer") {
            format!(
                "The certificate of {host} is not trusted. If your company has its own authority, \
                 name its file in CODEVELLO_CA_CERT."
            )
        } else if error.is_connect() {
            format!("{host} cannot be reached. Check the VPN and the proxy settings.")
        } else if error.is_timeout() {
            format!("{host} takes too long to answer.")
        } else {
            format!("The connection to {host} broke.")
        };
        ForgeError::Offline(if detail.is_empty() {
            why
        } else {
            format!("{why} ({detail})")
        })
    }
}

fn http_client(address: &Address) -> Result<reqwest::Client, ForgeError> {
    let mut builder = reqwest::Client::builder()
        .redirect(Policy::none())
        .referer(false)
        .user_agent("codevello")
        .connect_timeout(CONNECT_TIMEOUT)
        .read_timeout(IDLE_TIMEOUT);
    if Url::parse(address.url()).is_ok_and(|url| is_loopback(&url)) {
        // Through a proxy, a request to this machine would leave it.
        builder = builder.no_proxy();
    }
    if let Some((source, path)) = ca_bundle(None) {
        let invalid = |reason: String| {
            ForgeError::Offline(format!("CA bundle `{path}` (from `{source}`): {reason}"))
        };
        let pem = std::fs::read(&path).map_err(|error| invalid(error.to_string()))?;
        let certificates = Certificate::from_pem_bundle(&pem);
        for certificate in certificates.map_err(|error| invalid(error.to_string()))? {
            builder = builder.add_root_certificate(certificate);
        }
    }
    let client = builder.build();
    client.map_err(|error| ForgeError::Offline(error.to_string()))
}

fn redirect_target(response: &Response) -> Option<Url> {
    let location = response.headers().get(LOCATION)?.to_str().ok()?;
    response.url().join(location).ok()
}

/// The query of the next page. Only the query: behind a proxy the address before it is often one
/// that cannot be reached from here.
fn next_page(url: &Url, headers: &HeaderMap) -> Option<String> {
    let links = headers.get(LINK).and_then(|links| links.to_str().ok());
    let next = links.into_iter().flat_map(|links| links.split(','));
    let mut next = next.filter(|link| link.contains("rel=\"next\""));
    if let Some(link) = next.next() {
        let target = link.split_once('<')?.1.split_once('>')?.0;
        return url.join(target).ok()?.query().map(str::to_owned);
    }
    let page = headers.get("x-next-page")?.to_str().ok()?.trim().to_owned();
    if page.is_empty() {
        return None;
    }
    let mut next = url.clone();
    let others: Vec<(String, String)> = url
        .query_pairs()
        .filter(|(name, _)| name != "page")
        .map(|(name, value)| (name.into_owned(), value.into_owned()))
        .collect();
    next.query_pairs_mut()
        .clear()
        .extend_pairs(others)
        .append_pair("page", &page);
    next.query().map(str::to_owned)
}

fn not_gitlab(address: &Address) -> ForgeError {
    ForgeError::Server(format!(
        "{} does not answer like GitLab. Check the address: some servers are below a path, such \
         as example.com/gitlab. A sign-in page in between has the same effect.",
        address.name()
    ))
}

fn forbidden(payload: &Value, message: &str, change: bool) -> ForgeError {
    let kind = payload["error"].as_str().unwrap_or_default();
    if kind == "insufficient_scope" {
        let scope = if change { "api" } else { "read_api" };
        return ForgeError::Forbidden {
            message: format!("The token lacks the scope `{scope}`. Sign in with one that has it."),
            scope: Some(scope),
        };
    }
    let message = if kind == "insufficient_granular_scope" {
        format!("The token lacks a permission. GitLab says: {message}")
    } else if message.is_empty() || message.contains("403 Forbidden") {
        "Your role in this project does not allow this. Ask a maintainer.".to_owned()
    } else {
        format!("GitLab does not allow this: {message}")
    };
    ForgeError::Forbidden {
        message,
        scope: None,
    }
}

/// `message` is a text, a list, or an object of lists by field.
fn error_text(payload: &Value) -> String {
    fn flat(value: &Value) -> String {
        match value {
            Value::String(text) => text.clone(),
            Value::Array(items) => items.iter().map(flat).collect::<Vec<_>>().join(", "),
            Value::Object(fields) => {
                let fields = fields.iter();
                let fields = fields.map(|(name, value)| format!("{name}: {}", flat(value)));
                fields.collect::<Vec<_>>().join("; ")
            }
            Value::Null => String::new(),
            other => other.to_string(),
        }
    }
    ["message", "error_description", "error"]
        .iter()
        .map(|field| flat(&payload[*field]))
        .find(|text| !text.is_empty())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_next_page_is_found_in_either_header_and_stays_on_the_server() {
        let url = Url::parse("https://git.example.com/api/v4/x?per_page=2&page=1").unwrap();
        let next = |name: &'static str, value: &'static str| {
            let mut headers = HeaderMap::new();
            headers.insert(name, HeaderValue::from_static(value));
            next_page(&url, &headers)
        };
        let link = "<http://internal/api/v4/x?page=1>; rel=\"first\", \
                    <http://internal/api/v4/x?per_page=2&page_token=ab>; rel=\"next\"";
        assert_eq!(
            next("link", link).as_deref(),
            Some("per_page=2&page_token=ab")
        );
        assert_eq!(
            next("x-next-page", "2").as_deref(),
            Some("per_page=2&page=2")
        );
        assert_eq!(next("x-next-page", ""), None);
    }

    #[test]
    fn errors_are_read_in_every_shape_gitlab_uses() {
        let cases = [
            (json!({ "message": "404 Not found" }), "404 Not found"),
            (json!({ "message": ["a", "b"] }), "a, b"),
            (json!({ "message": { "ref": ["is bad"] } }), "ref: is bad"),
            (json!({ "error": "x", "error_description": "y" }), "y"),
            (json!(null), ""),
        ];
        for (payload, expected) in cases {
            assert_eq!(error_text(&payload), expected);
        }
    }
}
