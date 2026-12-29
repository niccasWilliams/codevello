//! HTTP plumbing shared by the network providers: client setup, retries, error mapping.

use crate::images;
use crate::memory::Pauses;
use crate::overflow::{is_overflow, named_limit};
use crate::types::{LlmError, ModelInfo};
use codevello_core::{
    ca_bundle, is_exposed, is_loopback, Effort, ModelProfile, ProviderKind, SecretRedactor,
};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, LOCATION, RETRY_AFTER};
use reqwest::redirect::Policy;
use reqwest::{Certificate, Client, Response, Url};
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::error::Error as _;
use std::fmt::Display;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::Duration;
use tokio::time::Instant;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// Longest silence tolerated while waiting for response headers or the next body chunk.
/// Only idleness is bounded: a limit on the whole request would cut long generations short.
const IDLE_TIMEOUT: Duration = Duration::from_secs(300);
/// The same for a model on this machine, which may first have to be loaded from disk and then
/// reads a long conversation at the speed of the hardware.
const LOCAL_IDLE_TIMEOUT: Duration = Duration::from_secs(1_200);
/// For questions whose answer is merely nice to have.
const ASIDE_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_RETRIES: u32 = 3;
/// A server that asks for a longer pause than this is not retried automatically.
const MAX_RETRY_WAIT: Duration = Duration::from_secs(20);
/// Timeouts, rate limiting, server and gateway failures and Anthropic's "overloaded".
const RETRYABLE: [u16; 7] = [408, 429, 500, 502, 503, 504, 529];
/// Error codes inside a stream that stand for the same.
const TRANSIENT_CODES: [&str; 6] = [
    "server_error",
    "internal_server_error",
    "rate_limit_exceeded",
    "overloaded_error",
    "api_error",
    "rate_limit_error",
];
const MAX_ERROR_CHARS: usize = 400;

/// An HTTP client set up for one profile.
pub(crate) struct Http {
    pub(crate) client: Client,
    pub(crate) profile: ModelProfile,
    api_key: Option<String>,
    redactor: SecretRedactor,
    /// Pause before the first retry; doubles with every further attempt.
    pub(crate) retry_delay: Duration,
    /// Pauses that were asked for, also by way of other chats.
    pub(crate) pauses: Pauses,
    idle_timeout: Duration,
}

/// The retries of one model turn, shared by everything that can fail in it.
#[derive(Default)]
pub(crate) struct Retries(u32);

fn is_local(profile: &ModelProfile) -> bool {
    let endpoint = Url::parse(profile.base_url.trim());
    endpoint.is_ok_and(|url| is_loopback(&url))
}

/// The longest silence tolerated while waiting for the endpoint of `profile`: what the profile
/// says, or else what suits the place the model runs in.
pub fn idle_timeout(profile: &ModelProfile) -> Duration {
    match profile.idle_timeout_secs {
        Some(seconds) => Duration::from_secs(seconds.max(1)),
        None if is_local(profile) || profile.provider == ProviderKind::Ollama => LOCAL_IDLE_TIMEOUT,
        None => IDLE_TIMEOUT,
    }
}

impl Http {
    pub(crate) fn new(
        profile: ModelProfile,
        api_key: Option<String>,
        redactor: SecretRedactor,
    ) -> Result<Self, LlmError> {
        // Registered so that the key can never surface in an error message.
        if let Some(key) = &api_key {
            redactor.register_secret(key);
        }
        // Following a redirect would hand the key header and the conversation to whatever
        // host the answer names; reqwest only withholds `Authorization` and cookies.
        let idle_timeout = idle_timeout(&profile);
        let mut builder = Client::builder()
            .redirect(Policy::none())
            .referer(false)
            .connect_timeout(CONNECT_TIMEOUT)
            .read_timeout(idle_timeout);
        if is_local(&profile) {
            // Through a proxy, a request to this machine would leave it.
            builder = builder.no_proxy();
        }
        for certificate in extra_root_certificates(&profile)? {
            builder = builder.add_root_certificate(certificate);
        }
        Ok(Self {
            client: builder
                .build()
                .map_err(|e| LlmError::HttpInit(e.to_string()))?,
            profile,
            api_key,
            redactor,
            retry_delay: Duration::from_millis(500),
            pauses: Pauses::default(),
            idle_timeout,
        })
    }

    pub(crate) fn key(&self) -> Result<&str, LlmError> {
        setting(self.api_key.as_deref()).ok_or(LlmError::MissingApiKey)
    }

    /// Request headers: the credential, if any, followed by the profile's `extra_headers`.
    pub(crate) fn headers(&self, auth: Option<(&str, String)>) -> Result<HeaderMap, LlmError> {
        let extra = self.profile.extra_headers.iter();
        let extra = extra.map(|(name, value)| (name.as_str(), value.clone()));
        self.check_exposure(auth.is_some() || !self.profile.extra_headers.is_empty())?;
        let mut headers = HeaderMap::new();
        for (name, value) in auth.into_iter().chain(extra) {
            // The value is never echoed: it may be the API key.
            let invalid = |part| LlmError::Config(format!("header `{name}` has an invalid {part}"));
            let mut value = HeaderValue::from_str(&value).map_err(|_| invalid("value"))?;
            // Keeps it out of debug output; an extra header can carry a credential as well.
            value.set_sensitive(true);
            let name = HeaderName::from_bytes(name.as_bytes()).map_err(|_| invalid("name"))?;
            headers.insert(name, value);
        }
        Ok(headers)
    }

    /// Fails if a credential would cross the network unencrypted. An invalid address is not
    /// judged here: no request can be made to it.
    fn check_exposure(&self, credential: bool) -> Result<(), LlmError> {
        let login = |url: &Url| !url.username().is_empty() || url.password().is_some();
        let at_risk = |url: Url| is_exposed(&url) && (credential || login(&url));
        let endpoint = Url::parse(self.profile.base_url.trim());
        if self.profile.allow_insecure_http || !endpoint.is_ok_and(at_risk) {
            return Ok(());
        }
        Err(LlmError::Config(
            "`base_url` is not encrypted, so the key and headers of this profile are not sent \
             to it; use an https address, or set `allow_insecure_http = true` in the profile if \
             the network can be trusted"
                .into(),
        ))
    }

    /// Sends a JSON `POST` (or a `GET` without `body`) and returns the successful response.
    ///
    /// Transient failures are retried with exponential backoff. That is safe because a
    /// retry only happens before any part of a response has been handed to the caller.
    pub(crate) async fn send(
        &self,
        url: &Url,
        headers: &HeaderMap,
        body: Option<&Value>,
        retries: &mut Retries,
    ) -> Result<Response, LlmError> {
        let limited = body.map(|body| self.limited(url, body));
        loop {
            if let Some(until) = limited.and_then(|of| self.pauses.until(of)) {
                tokio::time::sleep_until(until).await;
            }
            let request = match body {
                Some(body) => self.client.post(url.clone()).json(body),
                None => self.client.get(url.clone()),
            };
            let result = request.headers(headers.clone()).send().await;
            let (transient, wait) = match &result {
                Ok(response) => (
                    RETRYABLE.contains(&response.status().as_u16()),
                    retry_after(response),
                ),
                // A timeout is not retried: it already took long enough. While connecting, it
                // usually means a missing proxy setting rather than a blip; later on, the
                // endpoint may still be working on the request.
                Err(error) => (!error.is_timeout() && !error.is_builder(), None),
            };
            let is_limit = matches!(&result, Ok(response) if response.status().as_u16() == 429);
            let asked = wait.filter(|wait| is_limit && *wait <= MAX_RETRY_WAIT);
            if let (Some(of), Some(wait)) = (limited, asked) {
                self.pauses.note(of, Instant::now() + wait);
            }
            if transient && self.pause(retries, wait).await {
                continue;
            }
            return match result {
                Ok(response) if response.status().is_success() => Ok(response),
                Ok(response) => Err(self.status_error(response).await),
                Err(error) => Err(self.transport_error(error)),
            };
        }
    }

    /// What a rate limit counts together: the requests of one key to one model.
    fn limited(&self, url: &Url, body: &Value) -> u64 {
        let mut hasher = DefaultHasher::new();
        let model = body["model"].as_str();
        (url.as_str(), model, &self.api_key).hash(&mut hasher);
        hasher.finish()
    }

    /// Waits before another attempt, for as long as the server asked or else a little longer
    /// each time. `false` if there should not be one.
    pub(crate) async fn pause(&self, retries: &mut Retries, wait: Option<Duration>) -> bool {
        let pause = wait.unwrap_or(self.retry_delay * 2u32.pow(retries.0));
        if retries.0 >= MAX_RETRIES || pause > MAX_RETRY_WAIT {
            return false;
        }
        retries.0 += 1;
        tracing::debug!(attempt = retries.0, ?pause, "retrying the model request");
        tokio::time::sleep(pause).await;
        true
    }

    /// A question that may go unanswered: no retries, little patience, `None` for any failure.
    pub(crate) async fn aside(
        &self,
        url: Url,
        headers: &HeaderMap,
        body: Option<&Value>,
    ) -> Option<Value> {
        let request = match body {
            Some(body) => self.client.post(url).json(body),
            None => self.client.get(url),
        };
        let request = request.headers(headers.clone()).timeout(ASIDE_TIMEOUT);
        let response = request.send().await.ok()?.error_for_status().ok()?;
        serde_json::from_str(&response.text().await.ok()?).ok()
    }

    pub(crate) async fn list_models(
        &self,
        url: &Url,
        headers: &HeaderMap,
    ) -> Result<Option<Vec<ModelInfo>>, LlmError> {
        #[derive(serde::Deserialize)]
        struct Listing {
            data: Vec<Value>,
        }
        let response = self.send(url, headers, None, &mut Retries::default()).await;
        // Many gateways have no such endpoint.
        if matches!(
            response,
            Err(LlmError::Api {
                status: 404 | 405 | 501,
                ..
            })
        ) {
            return Ok(None);
        }
        let cards = self.json::<Listing>(response?).await?.data;
        let mut models: Vec<ModelInfo> = cards.iter().filter_map(model_info).collect();
        models.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(Some(models))
    }

    pub(crate) fn configured_models(&self) -> Vec<ModelInfo> {
        let ids = self.profile.available_models.iter().cloned();
        let named = |id| ModelInfo {
            id,
            ..ModelInfo::default()
        };
        ids.map(named).collect()
    }

    pub(crate) async fn json<T: DeserializeOwned>(&self, body: Response) -> Result<T, LlmError> {
        let body = body.text().await.map_err(|e| self.transport_error(e))?;
        serde_json::from_str(&body).map_err(|e| LlmError::Parse(format!("invalid JSON body: {e}")))
    }

    /// Maps a failed send or an interrupted body to an error that names the likely fix.
    pub(crate) fn transport_error(&self, mut error: reqwest::Error) -> LlmError {
        // The message names the URL, whose query carries a key on some gateways.
        if let Some(url) = error.url_mut() {
            url.set_query(None);
        }
        // reqwest keeps the informative part of an error in its source chain.
        let causes = std::iter::successors(error.source(), |&cause| cause.source());
        let detail = causes.fold(error.to_string(), |text, cause| format!("{text}: {cause}"));
        let mut message = diagnose(error.is_timeout(), error.is_connect(), &detail);
        if !error.is_timeout() {
            return LlmError::Network(self.redactor.redact(&message));
        }
        if !error.is_connect() {
            let seconds = self.idle_timeout.as_secs();
            message = format!(
                "{message}. It may stay silent for {seconds} s; raise `idle_timeout_secs` of the \
                 connection if the model needs longer"
            );
        }
        LlmError::Timeout(self.redactor.redact(&message))
    }

    /// An error the provider reported inside an otherwise successful response.
    pub(crate) fn aborted(&self, payload: &Value) -> LlmError {
        let message = self.scrub(&error_text(payload));
        let code = error_code(payload);
        if is_overflow(code, &message) {
            let limit = named_limit(&message);
            return LlmError::ContextTooLong { message, limit };
        }
        let status = payload["code"]
            .as_u64()
            .and_then(|code| code.try_into().ok());
        let transient = TRANSIENT_CODES.contains(&code)
            || status.is_some_and(|status| RETRYABLE.contains(&status));
        if transient {
            return LlmError::Unavailable(message);
        }
        LlmError::Aborted(message)
    }

    async fn status_error(&self, response: Response) -> LlmError {
        let status = response.status().as_u16();
        if response.status().is_redirection() {
            let message = redirect_text(&response);
            return LlmError::Api { status, message };
        }
        let wait = retry_after(&response).map_or(0, |wait| wait.as_secs());
        let mut url = response.url().clone();
        // Some gateways carry a key in the query.
        url.set_query(None);
        let body = response.text().await.unwrap_or_default();
        let payload: Option<Value> = serde_json::from_str(&body).ok();
        let detail = match &payload {
            Some(payload) => error_text(payload),
            None if body.trim_start().starts_with('<') => HTML_PAGE.to_owned(),
            None => body.trim().to_owned(),
        };
        let code = payload
            .as_ref()
            .map_or("", |payload| error_code(&payload["error"]));
        if [400, 413, 422].contains(&status) && is_overflow(code, &detail) {
            return LlmError::ContextTooLong {
                message: self.scrub(&detail),
                limit: named_limit(&detail),
            };
        }
        let hint = match status {
            401 => return LlmError::Unauthorized(status),
            403 => " (the key is not permitted to use this endpoint or model)".to_owned(),
            404 => format!(" (check `base_url`, which led to {url}, and the model id)"),
            429 if wait > 0 => format!(" (rate limited; retry in {wait} s)"),
            429 => " (rate limit or quota reached)".to_owned(),
            408 => " (the gateway gave up waiting for the model; try again)".to_owned(),
            500..=599 => " (the gateway or model backend failed; try again shortly)".to_owned(),
            _ => String::new(),
        };
        let message = format!("{}{hint}", self.scrub(&detail)).trim().to_owned();
        LlmError::Api { status, message }
    }

    /// Redacts first, so that truncation can never leave half a secret behind.
    fn scrub(&self, text: &str) -> String {
        let redacted = self.redactor.redact(text);
        redacted.chars().take(MAX_ERROR_CHARS).collect()
    }
}

const HTML_PAGE: &str = "received an HTML page instead of an API response; \
    a proxy or login portal is probably intercepting the request";

/// Parses `base_url` and replaces its path, minus any trailing slash, with `route(path)`.
pub(crate) fn url(base_url: &str, route: impl FnOnce(&str) -> String) -> Result<Url, LlmError> {
    let invalid = |e| LlmError::Config(format!("`base_url` is not a valid URL: {e}"));
    let mut url = Url::parse(base_url.trim()).map_err(invalid)?;
    let path = route(url.path().trim_end_matches('/'));
    url.set_path(&path);
    Ok(url)
}

/// A profile setting that is present and not blank.
pub(crate) fn setting(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

/// The server's explanation when it refused a request as malformed.
pub(crate) fn rejection<T>(result: &Result<T, LlmError>) -> Option<&str> {
    match result {
        Err(LlmError::Api { status, message }) if [400, 422].contains(status) => Some(message),
        _ => None,
    }
}

/// Where the servers that name the context window of a model put it.
const WINDOW_FIELDS: [&str; 6] = [
    // vLLM
    "/max_model_len",
    // OpenRouter; the provider that answers may allow less than the model.
    "/top_provider/context_length",
    "/context_length",
    "/context_window",
    // Anthropic
    "/max_input_tokens",
    "/model_info/max_input_tokens",
];

/// A positive number of tokens at the first of `pointers` that has one.
pub(crate) fn tokens_at(card: &Value, pointers: &[&str]) -> Option<usize> {
    let found = pointers.iter().find_map(|at| card.pointer(at)?.as_u64());
    found.and_then(|n| n.try_into().ok()).filter(|n| *n > 0)
}

/// One entry of a model listing, with whatever the server says about the model.
fn model_info(card: &Value) -> Option<ModelInfo> {
    let named = card.pointer("/reasoning/supported_efforts");
    let named = named.and_then(Value::as_array).into_iter().flatten();
    let named = named.filter_map(|effort| Effort::parse(effort.as_str()?));
    let levels = &card["capabilities"]["effort"];
    let supported = |effort: &Effort| levels[effort.as_str()]["supported"] == true;
    let mut efforts: Vec<Effort> = named
        .chain(Effort::ALL.into_iter().filter(supported))
        .collect();
    efforts.sort_unstable();
    efforts.dedup();
    let parameters = card["supported_parameters"].as_array();
    Some(ModelInfo {
        id: card["id"].as_str()?.to_owned(),
        owned_by: card["owned_by"].as_str().map(str::to_owned),
        context_window: tokens_at(card, &WINDOW_FIELDS),
        efforts,
        images: images::stated(card),
        tools: parameters.map(|names| names.iter().any(|name| name == "tools")),
    })
}

/// Extra trust anchors for TLS-inspecting corporate proxies, on top of the OS trust store.
fn extra_root_certificates(profile: &ModelProfile) -> Result<Vec<Certificate>, LlmError> {
    let Some((source, path)) = ca_bundle(profile.ca_cert_path.as_deref()) else {
        return Ok(Vec::new());
    };
    let invalid = |reason: &dyn Display| {
        LlmError::Config(format!("CA bundle `{path}` (from `{source}`): {reason}"))
    };
    let pem = std::fs::read(&path).map_err(|e| invalid(&e))?;
    let certificates = Certificate::from_pem_bundle(&pem).map_err(|e| invalid(&e))?;
    if certificates.is_empty() {
        return Err(invalid(&"it contains no PEM certificates"));
    }
    Ok(certificates)
}

/// `Retry-After` in its delay-seconds form; the HTTP-date form is not used by model APIs. Some
/// add the same in milliseconds, which is more exact.
fn retry_after(response: &Response) -> Option<Duration> {
    let exact = response.headers().get("retry-after-ms");
    let exact = exact.and_then(|value| value.to_str().ok()?.trim().parse().ok());
    if let Some(milliseconds) = exact {
        return Some(Duration::from_millis(milliseconds));
    }
    let value = response.headers().get(RETRY_AFTER)?.to_str().ok()?;
    Some(Duration::from_secs(value.trim().parse().ok()?))
}

/// Names only the origin: the rest of a redirect target can carry a sign-in token.
fn redirect_text(response: &Response) -> String {
    let location = response.headers().get(LOCATION);
    let target = location
        .and_then(|location| location.to_str().ok())
        .and_then(|location| response.url().join(location).ok())
        .map_or_else(
            || "an unknown address".to_owned(),
            |target| target.origin().ascii_serialization(),
        );
    format!(
        "the endpoint redirects to {target}; redirects are not followed, because the key and \
         the conversation would go with them. Correct `base_url` if that is the right address"
    )
}

/// The human-readable part of a JSON error payload, in any of the common gateway shapes.
fn error_text(payload: &Value) -> String {
    let pointers = ["/error/message", "/error", "/message", "/detail", ""];
    let mut texts = pointers
        .iter()
        .filter_map(|pointer| payload.pointer(pointer)?.as_str());
    texts
        .next()
        .map(str::to_owned)
        .or_else(|| validation_text(&payload["detail"]))
        .unwrap_or_else(|| payload.to_string())
}

/// What a gateway built with `FastAPI` found wrong with a request. It repeats the refused value
/// in front of the reason, and an image or a long text would leave no room for that.
fn validation_text(detail: &Value) -> Option<String> {
    let found = detail.as_array()?.iter().map(|one| {
        let place = one["loc"].as_array().into_iter().flatten();
        let place: Vec<String> = place
            .map(|part| {
                part.as_str()
                    .map_or_else(|| part.to_string(), str::to_owned)
            })
            .collect();
        let place = place.join(".");
        match one["msg"].as_str() {
            Some(why) => format!("{place}: {why}"),
            None => place,
        }
    });
    let found: Vec<String> = found.filter(|text| !text.is_empty()).collect();
    (!found.is_empty()).then(|| found.join("; "))
}

/// The machine-readable part of an error object, `""` without one.
fn error_code(error: &Value) -> &str {
    let texts = [&error["code"], &error["type"]].map(|value| value.as_str().unwrap_or_default());
    // An `error` event of the Responses API is its own error object.
    let mut texts = texts
        .into_iter()
        .filter(|text| !matches!(*text, "" | "error"));
    texts.next().unwrap_or_default()
}

fn diagnose(timeout: bool, connect: bool, detail: &str) -> String {
    let lower = detail.to_ascii_lowercase();
    let cause = if lower.contains("certificate") || lower.contains("unknownissuer") {
        "the server's TLS certificate is not trusted; if a corporate proxy inspects TLS, \
         set `ca_cert_path` (or CODEVELLO_CA_CERT) to its root CA bundle"
    } else if connect {
        "could not connect; check `base_url`, the VPN and the HTTPS_PROXY / NO_PROXY settings"
    } else if timeout {
        "timed out waiting for the server"
    } else {
        "the connection failed"
    };
    format!("{cause} ({detail})")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Write as _;

    fn profile_with_ca(path: &str) -> ModelProfile {
        ModelProfile {
            ca_cert_path: Some(path.to_owned()),
            ..ModelProfile::default()
        }
    }

    #[test]
    fn a_local_model_gets_more_time_and_a_configured_limit_holds() {
        // (base URL, provider, configured, seconds)
        let cases = [
            (
                "https://ai.example.com/v1",
                ProviderKind::OpenAiCompatible,
                None,
                300,
            ),
            (
                "http://localhost:8000/v1",
                ProviderKind::OpenAiCompatible,
                None,
                1_200,
            ),
            (
                "http://gpu.example.com:11434",
                ProviderKind::Ollama,
                None,
                1_200,
            ),
            (
                "http://localhost:8000/v1",
                ProviderKind::OpenAiCompatible,
                Some(60),
                60,
            ),
        ];
        for (base_url, provider, idle_timeout_secs, expected) in cases {
            let profile = ModelProfile {
                base_url: base_url.into(),
                provider,
                idle_timeout_secs,
                ..ModelProfile::default()
            };
            assert_eq!(idle_timeout(&profile).as_secs(), expected, "{base_url}");
        }
    }

    #[test]
    fn diagnoses_transport_failures() {
        let cases = [
            (
                false,
                true,
                "invalid peer certificate: UnknownIssuer",
                "set `ca_cert_path`",
            ),
            (true, true, "operation timed out", "HTTPS_PROXY"),
            (
                false,
                true,
                "dns error: failed to lookup address",
                "could not connect",
            ),
            (
                true,
                false,
                "operation timed out",
                "timed out waiting for the server",
            ),
            (
                false,
                false,
                "connection reset by peer",
                "the connection failed",
            ),
        ];
        for (timeout, connect, detail, expected) in cases {
            let message = diagnose(timeout, connect, detail);
            assert!(
                message.contains(expected) && message.contains(detail),
                "{message}"
            );
        }
    }

    #[test]
    fn extracts_the_message_from_common_error_shapes() {
        let cases = [
            (
                json!({"error": {"message": "bad model", "code": 404}}),
                "bad model",
            ),
            (json!({"error": "model not loaded"}), "model not loaded"),
            (json!({"message": "quota exceeded"}), "quota exceeded"),
            (json!({"detail": "Not authenticated"}), "Not authenticated"),
            (json!("plain"), "plain"),
            (
                json!({"detail": [{"loc": ["body", "stream_options"]}]}),
                "stream_options",
            ),
        ];
        for (payload, expected) in cases {
            assert!(error_text(&payload).contains(expected), "{payload}");
        }
    }

    #[test]
    fn a_refused_value_does_not_hide_the_reason() {
        let image = format!("data:image/png;base64,{}", "A".repeat(2_000));
        let sent = json!([{ "type": "image_url", "image_url": { "url": image } }]);
        let payload = json!({ "detail": [{
            "type": "string_type",
            "loc": ["body", "messages", 1, "content"],
            "msg": "Input should be a valid string",
            "input": sent,
        }] });
        assert_eq!(
            error_text(&payload),
            "body.messages.1.content: Input should be a valid string"
        );
    }

    #[test]
    fn routes_relative_to_the_base_url_path() {
        let cases = [
            ("https://gw.example/v1", "https://gw.example/v1/models"),
            ("https://gw.example/v1/", "https://gw.example/v1/models"),
            (" https://gw.example ", "https://gw.example/models"),
            (
                "https://gw.example/v1?tenant=a",
                "https://gw.example/v1/models?tenant=a",
            ),
        ];
        for (base_url, expected) in cases {
            let url = url(base_url, |path| format!("{path}/models")).unwrap();
            assert_eq!(url.as_str(), expected);
        }
        let error = url("gw.example/v1", str::to_owned).unwrap_err();
        assert!(matches!(error, LlmError::Config(m) if m.contains("base_url")));
    }

    #[test]
    fn rejects_invalid_headers_without_echoing_their_value() {
        let http = |profile| Http::new(profile, None, SecretRedactor::new()).unwrap();
        let credential = Some(("x-api-key", "secret\nvalue".to_owned()));
        let error = http(ModelProfile::default())
            .headers(credential)
            .unwrap_err()
            .to_string();
        assert!(error.contains("`x-api-key` has an invalid value") && !error.contains("secret"));

        let mut profile = ModelProfile::default();
        profile.extra_headers.insert("bad name".into(), "v".into());
        let error = http(profile).headers(None).unwrap_err().to_string();
        assert!(error.contains("`bad name` has an invalid name"), "{error}");
    }

    #[test]
    fn header_values_never_show_in_debug_output() {
        let mut profile = ModelProfile::default();
        profile.extra_headers.insert("x-team".into(), "blue".into());
        let http = Http::new(profile, None, SecretRedactor::new()).unwrap();
        let headers = http.headers(Some(("x-api-key", "key-value".to_owned())));
        let shown = format!("{:?}", headers.unwrap());
        assert!(
            shown.contains("x-api-key") && shown.contains("x-team"),
            "{shown}"
        );
        assert!(
            !shown.contains("key-value") && !shown.contains("blue"),
            "{shown}"
        );
    }

    #[test]
    fn reports_an_unusable_ca_bundle_with_its_path_and_source() {
        let Err(error) = extra_root_certificates(&profile_with_ca("/no/such/bundle.pem")) else {
            panic!("a missing bundle must be an error");
        };
        let message = error.to_string();
        assert!(message.contains("/no/such/bundle.pem") && message.contains("ca_cert_path"));

        let mut empty = tempfile::NamedTempFile::new().unwrap();
        writeln!(empty, "not a certificate").unwrap();
        let path = empty.path().to_str().unwrap();
        let Err(error) = extra_root_certificates(&profile_with_ca(path)) else {
            panic!("a bundle without certificates must be an error");
        };
        assert!(error.to_string().contains("no PEM certificates"), "{error}");
    }

    #[test]
    fn credentials_are_not_sent_in_clear_to_another_machine() {
        let headers = |base_url: &str, key: bool, extra: bool, allowed: bool| {
            let mut profile = ModelProfile {
                base_url: base_url.to_owned(),
                allow_insecure_http: allowed,
                ..ModelProfile::default()
            };
            if extra {
                let headers = &mut profile.extra_headers;
                headers.insert("x-team".into(), "blue".into());
            }
            let http = Http::new(profile, None, SecretRedactor::new()).unwrap();
            http.headers(key.then(|| ("authorization", "Bearer key-value".to_owned())))
        };
        // Joined here, so that the source holds no address with a login in it, which a
        // secret scanner cannot tell from a leaked one.
        let with_login = ["http://me:word", "ai.example.com"].join("@");
        // (address, key, extra header, switch, sent)
        let cases = [
            ("https://ai.example.com/v1", true, true, false, true),
            ("http://localhost:11434/v1", true, true, false, true),
            ("http://127.0.0.1:4000", true, false, false, true),
            ("http://192.168.1.20:4000", true, false, false, false),
            (" http://ai.example.com/v1", true, false, false, false),
            ("http://ai.example.com/v1", false, true, false, false),
            ("http://ai.example.com/v1", false, false, false, true),
            (with_login.as_str(), false, false, false, false),
            ("http://ai.example.com/v1", true, true, true, true),
        ];
        for (base_url, key, extra, allowed, sent) in cases {
            let result = headers(base_url, key, extra, allowed);
            assert_eq!(result.is_ok(), sent, "{base_url} {key} {extra} {allowed}");
            if let Err(error) = result {
                let error = error.to_string();
                assert!(error.contains("allow_insecure_http = true"), "{error}");
                assert!(!error.contains("key-value"), "{error}");
            }
        }
    }
}
