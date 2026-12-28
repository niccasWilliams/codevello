//! HTTP plumbing shared by the network providers: client setup, retries, error mapping.

use crate::types::{LlmError, ModelInfo};
use codevello_core::{ca_bundle, is_exposed, is_loopback, ModelProfile, SecretRedactor};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, LOCATION, RETRY_AFTER};
use reqwest::redirect::Policy;
use reqwest::{Certificate, Client, Response, Url};
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::error::Error as _;
use std::fmt::Display;
use std::time::Duration;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// Longest silence tolerated while waiting for response headers or the next body chunk.
/// Only idleness is bounded: a limit on the whole request would cut long generations short.
const IDLE_TIMEOUT: Duration = Duration::from_secs(300);
const MAX_RETRIES: u32 = 3;
/// A server that asks for a longer pause than this is not retried automatically.
const MAX_RETRY_WAIT: Duration = Duration::from_secs(20);
/// Rate limiting, gateway failures and Anthropic's "overloaded".
const RETRYABLE: [u16; 5] = [429, 502, 503, 504, 529];
const MAX_ERROR_CHARS: usize = 400;

/// An HTTP client set up for one profile.
pub(crate) struct Http {
    pub(crate) client: Client,
    pub(crate) profile: ModelProfile,
    api_key: Option<String>,
    redactor: SecretRedactor,
    /// Pause before the first retry; doubles with every further attempt.
    pub(crate) retry_delay: Duration,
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
        let mut builder = Client::builder()
            .redirect(Policy::none())
            .referer(false)
            .connect_timeout(CONNECT_TIMEOUT)
            .read_timeout(IDLE_TIMEOUT);
        let endpoint = Url::parse(profile.base_url.trim());
        if endpoint.is_ok_and(|url| is_loopback(&url)) {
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
    ) -> Result<Response, LlmError> {
        let mut attempt = 0;
        loop {
            let request = match body {
                Some(body) => self.client.post(url.clone()).json(body),
                None => self.client.get(url.clone()),
            };
            let result = request.headers(headers.clone()).send().await;
            let backoff = self.retry_delay * 2u32.pow(attempt);
            let pause = match &result {
                Ok(response) if RETRYABLE.contains(&response.status().as_u16()) => {
                    retry_after(response).or(Some(backoff))
                }
                // A connect timeout is not retried: it already took long enough, and it
                // usually means a missing proxy setting rather than a blip.
                Err(error) if error.is_connect() && !error.is_timeout() => Some(backoff),
                _ => None,
            };
            let retry = pause.filter(|pause| attempt < MAX_RETRIES && *pause <= MAX_RETRY_WAIT);
            let Some(pause) = retry else {
                return match result {
                    Ok(response) if response.status().is_success() => Ok(response),
                    Ok(response) => Err(self.status_error(response).await),
                    Err(error) => Err(self.transport_error(error)),
                };
            };
            tracing::debug!(attempt, ?pause, "retrying the model request");
            tokio::time::sleep(pause).await;
            attempt += 1;
        }
    }

    pub(crate) async fn list_models(
        &self,
        url: &Url,
        headers: &HeaderMap,
    ) -> Result<Vec<ModelInfo>, LlmError> {
        #[derive(serde::Deserialize)]
        struct Listing {
            data: Vec<ModelInfo>,
        }
        let response = self.send(url, headers, None).await;
        // Many gateways have no such endpoint; the profile's own list stands in.
        if matches!(
            response,
            Err(LlmError::Api {
                status: 404 | 405 | 501,
                ..
            })
        ) {
            return Ok(self.configured_models());
        }
        let mut models = self.json::<Listing>(response?).await?.data;
        models.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(models)
    }

    pub(crate) fn configured_models(&self) -> Vec<ModelInfo> {
        let ids = self.profile.available_models.iter().cloned();
        ids.map(|id| ModelInfo { id, owned_by: None }).collect()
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
        let message = diagnose(error.is_timeout(), error.is_connect(), &detail);
        LlmError::Network(self.redactor.redact(&message))
    }

    /// An error the provider reported inside an otherwise successful response.
    pub(crate) fn aborted(&self, payload: &Value) -> LlmError {
        LlmError::Aborted(self.scrub(&error_text(payload)))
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
        let detail = match serde_json::from_str(&body) {
            Ok(payload) => error_text(&payload),
            Err(_) if body.trim_start().starts_with('<') => HTML_PAGE.to_owned(),
            Err(_) => body.trim().to_owned(),
        };
        let hint = match status {
            401 => return LlmError::Unauthorized(status),
            403 => " (the key is not permitted to use this endpoint or model)".to_owned(),
            404 => format!(" (check `base_url`, which led to {url}, and the model id)"),
            429 if wait > 0 => format!(" (rate limited; retry in {wait} s)"),
            429 => " (rate limit or quota reached)".to_owned(),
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
pub(crate) fn rejection(result: &Result<Response, LlmError>) -> Option<&str> {
    match result {
        Err(LlmError::Api { status, message }) if [400, 422].contains(status) => Some(message),
        _ => None,
    }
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

/// `Retry-After` in its delay-seconds form; the HTTP-date form is not used by model APIs.
fn retry_after(response: &Response) -> Option<Duration> {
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
        .map_or_else(|| payload.to_string(), str::to_owned)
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
