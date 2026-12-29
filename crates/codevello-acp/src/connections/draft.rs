//! A connection as a form submits it, and the profile it describes.

use crate::rpc::RpcError;
use codevello_core::{
    boundary_of, AppConfig, AuthType, DataBoundary, Effort, ImageInput, ModelProfile, ProviderKind,
    Thinking, ThinkingDisplay, WireApi, DEMO_PROFILE,
};
use serde::{Deserialize, Deserializer};
use std::collections::BTreeMap;
use std::ops::RangeInclusive;
use std::path::Path;
use url::Url;

const MAX_NAME_CHARS: usize = 64;
const MAX_MODELS: usize = 200;
const MAX_MODEL_BYTES: usize = 256;
const CONTEXT_WINDOWS: RangeInclusive<usize> = 1_000..=100_000_000;
const MAX_TOKENS: RangeInclusive<u32> = 16..=10_000_000;
const IDLE_TIMEOUTS: RangeInclusive<u64> = 5..=86_400;
const TEMPERATURES: RangeInclusive<f32> = 0.0..=2.0;

/// What a form says about one setting: nothing (it stays), `null` (back to the default) or a
/// value.
type Change<T> = Option<Option<T>>;

fn change<'de, D, T>(value: D) -> Result<Change<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::deserialize(value).map(Some)
}

/// Only `name` is always needed. Of a connection that exists, what is left out stays as it is.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Draft {
    pub(super) name: String,
    pub(super) provider: Option<ProviderKind>,
    pub(super) base_url: Option<String>,
    pub(super) model: Option<String>,
    /// All models of the user's own there are to be, so that one can be removed.
    pub(super) models: Option<Vec<String>>,
    pub(super) label: Option<String>,
    /// Azure `OpenAI` and gateways that ask for one.
    pub(super) api_version: Option<String>,
    pub(super) auth_type: Option<AuthType>,
    #[serde(deserialize_with = "change")]
    pub(super) auth_header_name: Change<String>,
    pub(super) data_boundary: Option<DataBoundary>,
    #[serde(deserialize_with = "change")]
    pub(super) context_window: Change<usize>,
    #[serde(deserialize_with = "change")]
    pub(super) max_tokens: Change<u32>,
    #[serde(deserialize_with = "change")]
    pub(super) temperature: Change<f32>,
    #[serde(deserialize_with = "change")]
    pub(super) wire_api: Change<WireApi>,
    #[serde(deserialize_with = "change")]
    pub(super) images: Change<ImageInput>,
    #[serde(deserialize_with = "change")]
    pub(super) reasoning_effort: Change<Effort>,
    #[serde(deserialize_with = "change")]
    pub(super) thinking: Change<Thinking>,
    #[serde(deserialize_with = "change")]
    pub(super) thinking_display: Change<ThinkingDisplay>,
    #[serde(deserialize_with = "change")]
    pub(super) idle_timeout_secs: Change<u64>,
    #[serde(deserialize_with = "change")]
    pub(super) ca_cert_path: Change<String>,
    pub(super) allow_insecure_http: Option<bool>,
    /// All headers there are to be. Their values are never sent to the editor, so one it does
    /// not mean to change comes without: `null`.
    pub(super) extra_headers: Option<BTreeMap<String, Option<String>>>,
}

fn invalid(why: impl std::fmt::Display) -> RpcError {
    RpcError::invalid_params(why)
}

/// Refuses a name that cannot stand for a connection of the user's own.
pub(super) fn check_name(name: &str) -> Result<(), RpcError> {
    let plain = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    if name.is_empty() || name.len() > MAX_NAME_CHARS || !name.chars().all(plain) {
        return Err(invalid(
            "a connection name consists of up to 64 letters, digits, `-` and `_`",
        ));
    }
    if name == DEMO_PROFILE {
        return Err(invalid(format!(
            "'{DEMO_PROFILE}' is the built-in offline connection; choose another name"
        )));
    }
    Ok(())
}

impl Draft {
    /// The profile the draft describes: the configured one of that name with the form's values
    /// in it, or a new one.
    pub(super) fn profile(&self, config: &AppConfig) -> Result<ModelProfile, RpcError> {
        check_name(&self.name)?;
        if self.provider == Some(ProviderKind::Demo) {
            return Err(invalid("the demo provider is built in"));
        }
        let configured = config.profiles.get(&self.name);
        let mut profile = configured.cloned().unwrap_or_else(|| ModelProfile {
            label: self.name.clone(),
            ..ModelProfile::default()
        });
        set(&mut profile.provider, self.provider);
        self.set_address(&mut profile, configured)?;
        // A connection without a label is shown by its name, which a form may send back.
        let shown = |label: &String| profile.label.is_empty() && *label == self.name;
        let label = trimmed(self.label.as_ref()).filter(|label| !shown(label));
        set(&mut profile.label, label);
        set(&mut profile.model, trimmed(self.model.as_ref()));
        set(&mut profile.available_models, self.entered_models()?);
        if let Some(version) = trimmed(self.api_version.as_ref()) {
            profile.api_version = Some(version).filter(|version| !version.is_empty());
        }
        self.set_credentials(&mut profile)?;
        self.set_limits(&mut profile)?;
        self.set_behaviour(&mut profile);
        Ok(profile)
    }

    fn entered_models(&self) -> Result<Option<Vec<String>>, RpcError> {
        let Some(given) = &self.models else {
            return Ok(None);
        };
        let mut models: Vec<String> = Vec::new();
        for model in given.iter().map(|model| model.trim()) {
            if model.len() > MAX_MODEL_BYTES || model.contains(char::is_control) {
                return Err(invalid(
                    "a model name is a single line of up to 256 characters",
                ));
            }
            if !model.is_empty() && !models.iter().any(|known| known == model) {
                models.push(model.to_owned());
            }
        }
        if models.len() > MAX_MODELS {
            return Err(invalid(format!("enter at most {MAX_MODELS} models")));
        }
        Ok(Some(models))
    }

    fn set_address(
        &self,
        profile: &mut ModelProfile,
        configured: Option<&ModelProfile>,
    ) -> Result<(), RpcError> {
        if let Some(base_url) = &self.base_url {
            base_url
                .trim()
                .trim_end_matches('/')
                .clone_into(&mut profile.base_url);
        }
        let address = Url::parse(&profile.base_url).ok();
        if !address.is_some_and(|url| matches!(url.scheme(), "http" | "https")) {
            return Err(invalid("the base URL must start with http:// or https://"));
        }
        // A label is kept only while it describes the address it was given for.
        if configured.is_none_or(|known| known.base_url != profile.base_url) {
            profile.data_boundary = boundary_of(&profile.base_url);
        }
        set(&mut profile.data_boundary, self.data_boundary);
        Ok(())
    }

    fn set_credentials(&self, profile: &mut ModelProfile) -> Result<(), RpcError> {
        set(&mut profile.auth_type, self.auth_type);
        set(
            &mut profile.auth_header_name,
            text(self.auth_header_name.as_ref()),
        );
        if let Some(name) = &profile.auth_header_name {
            check_header(name, "")?;
        }
        set(&mut profile.allow_insecure_http, self.allow_insecure_http);
        set(&mut profile.ca_cert_path, text(self.ca_cert_path.as_ref()));
        let given = self
            .ca_cert_path
            .as_ref()
            .and(profile.ca_cert_path.as_ref());
        if let Some(path) = given.filter(|path| !Path::new(path).is_file()) {
            return Err(invalid(format!("there is no CA file at {path}")));
        }
        let Some(headers) = &self.extra_headers else {
            return Ok(());
        };
        let mut wanted = BTreeMap::new();
        for (name, value) in headers {
            let kept = || profile.extra_headers.get(name).cloned();
            let value = value
                .clone()
                .or_else(kept)
                .ok_or_else(|| invalid(format!("the header `{name}` is new and needs a value")))?;
            check_header(name, &value)?;
            wanted.insert(name.clone(), value);
        }
        profile.extra_headers = wanted;
        Ok(())
    }

    fn set_limits(&self, profile: &mut ModelProfile) -> Result<(), RpcError> {
        let defaults = ModelProfile::default();
        set(&mut profile.context_window, self.context_window);
        let tokens = self.max_tokens.map(|n| n.unwrap_or(defaults.max_tokens));
        set(&mut profile.max_tokens, tokens);
        set(&mut profile.temperature, self.temperature);
        set(&mut profile.idle_timeout_secs, self.idle_timeout_secs);
        check_range("contextWindow", self.context_window, &CONTEXT_WINDOWS)?;
        check_range("maxTokens", self.max_tokens, &MAX_TOKENS)?;
        check_range("temperature", self.temperature, &TEMPERATURES)?;
        check_range("idleTimeoutSecs", self.idle_timeout_secs, &IDLE_TIMEOUTS)
    }

    fn set_behaviour(&self, profile: &mut ModelProfile) {
        set(
            &mut profile.wire_api,
            self.wire_api.map(Option::unwrap_or_default),
        );
        set(
            &mut profile.images,
            self.images.map(Option::unwrap_or_default),
        );
        set(&mut profile.reasoning_effort, self.reasoning_effort);
        set(&mut profile.thinking, self.thinking);
        let display = self.thinking_display.map(Option::unwrap_or_default);
        set(&mut profile.thinking_display, display);
    }
}

fn set<T>(setting: &mut T, value: Option<T>) {
    if let Some(value) = value {
        *setting = value;
    }
}

fn trimmed(text: Option<&String>) -> Option<String> {
    text.map(|text| text.trim().to_owned())
}

/// An emptied field means the same as `null`.
fn text(change: Option<&Option<String>>) -> Change<String> {
    Some(trimmed(change?.as_ref()).filter(|text| !text.is_empty()))
}

fn check_range<T>(
    field: &str,
    value: Change<T>,
    allowed: &RangeInclusive<T>,
) -> Result<(), RpcError>
where
    T: PartialOrd + std::fmt::Display,
{
    match value.flatten() {
        Some(value) if !allowed.contains(&value) => {
            let (least, most) = (allowed.start(), allowed.end());
            Err(invalid(format!(
                "`{field}` must be between {least} and {most}"
            )))
        }
        _ => Ok(()),
    }
}

/// Never repeats the value, which may be a credential.
fn check_header(name: &str, value: &str) -> Result<(), RpcError> {
    let token = |c: char| c.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~".contains(c);
    if name.is_empty() || !name.chars().all(token) {
        return Err(invalid(format!("`{name}` is not a header name")));
    }
    if value.chars().any(char::is_control) {
        return Err(invalid(format!(
            "the value of `{name}` has control characters"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn draft(fields: Value) -> Draft {
        serde_json::from_value(fields).unwrap()
    }

    fn with_team(profile: ModelProfile) -> AppConfig {
        let mut config = AppConfig::default();
        config.profiles.insert("team".into(), profile);
        config
    }

    #[test]
    fn a_draft_needs_a_plain_name_and_an_http_address() {
        let config = AppConfig::default();
        // (name, base URL, accepted)
        let cases = [
            ("team", "https://ai.example.internal/v1/", true),
            ("team-2_b", "http://localhost:11434/v1", true),
            ("demo", "https://ai.example.internal/v1", false),
            ("", "https://ai.example.internal/v1", false),
            ("two words", "https://ai.example.internal/v1", false),
            ("a.b", "https://ai.example.internal/v1", false),
            ("team", "ftp://ai.example.internal", false),
            ("team", "ai.example.internal/v1", false),
            ("team", "", false),
        ];
        for (name, base_url, accepted) in cases {
            let draft = draft(json!({ "name": name, "baseUrl": base_url }));
            let profile = draft.profile(&config);
            assert_eq!(profile.is_ok(), accepted, "{name} {base_url}");
        }
    }

    #[test]
    fn a_new_address_is_labelled_by_where_it_is_and_a_kept_one_keeps_its_label() {
        use codevello_core::DataBoundary::{External, Internal, Local};
        let config = with_team(ModelProfile {
            base_url: "https://ai.example.internal/v1".into(),
            data_boundary: Internal,
            max_tokens: 99,
            ..ModelProfile::default()
        });
        let profile = |name: &str, base_url: &str| {
            let fields = json!({ "name": name, "baseUrl": base_url, "model": " gpt-4.1 " });
            draft(fields).profile(&config).unwrap()
        };

        let kept = profile("team", "https://ai.example.internal/v1/");
        let moved = profile("team", "http://127.0.0.1:4000");
        let new = profile("other", "https://api.example.com/v1");

        assert_eq!((kept.data_boundary, kept.max_tokens), (Internal, 99));
        assert_eq!(
            (kept.base_url.as_str(), kept.model.as_str()),
            ("https://ai.example.internal/v1", "gpt-4.1")
        );
        assert_eq!((moved.data_boundary, moved.max_tokens), (Local, 99));
        assert_eq!((new.data_boundary, new.label.as_str()), (External, "other"));
    }

    #[test]
    fn every_field_can_be_set_kept_and_reset() {
        let empty = with_team(ModelProfile {
            base_url: "https://ai.example.internal/v1".into(),
            ..ModelProfile::default()
        });
        let ca = tempfile::NamedTempFile::new().unwrap();
        let ca = ca.path().to_str().unwrap();
        let all = draft(json!({
            "name": "team", "label": "Team", "authType": "custom_header", "authHeaderName": "X-Key",
            "contextWindow": 200_000, "maxTokens": 16_000, "temperature": 0.2, "wireApi": "responses", "images": "no",
            "reasoningEffort": "high", "thinking": "adaptive", "thinkingDisplay": "omitted",
            "idleTimeoutSecs": 900, "caCertPath": ca, "allowInsecureHttp": true,
            "extraHeaders": { "X-Team": "blue" }, "dataBoundary": "internal",
        }));
        let full = all.profile(&empty).unwrap();
        assert_eq!(
            (full.context_window, full.max_tokens),
            (Some(200_000), 16_000)
        );
        assert_eq!(
            (full.temperature, full.idle_timeout_secs),
            (Some(0.2), Some(900))
        );
        assert_eq!(full.wire_api, WireApi::Responses);
        assert_eq!(full.images, ImageInput::No);
        assert_eq!(full.reasoning_effort, Some(Effort::High));
        assert_eq!(full.ca_cert_path.as_deref(), Some(ca));
        assert_eq!(full.extra_headers["X-Team"], "blue");

        let config = with_team(full.clone());
        let kept = draft(json!({ "name": "team" })).profile(&config).unwrap();
        assert_eq!(kept, full);

        let reset = draft(json!({
            "name": "team", "authHeaderName": null, "contextWindow": null, "maxTokens": null,
            "temperature": null, "wireApi": null, "images": null, "reasoningEffort": null, "thinking": null,
            "thinkingDisplay": null, "idleTimeoutSecs": null, "caCertPath": "", "extraHeaders": {},
            "authType": "bearer", "allowInsecureHttp": false, "dataBoundary": "external", "label": "",
        }));
        let reset = reset.profile(&config).unwrap();
        assert_eq!(
            reset,
            ModelProfile {
                base_url: full.base_url,
                ..ModelProfile::default()
            }
        );
    }

    #[test]
    fn a_header_keeps_its_value_without_the_editor_knowing_it() {
        let config = with_team(ModelProfile {
            base_url: "https://ai.example.internal/v1".into(),
            extra_headers: [("X-A", "1"), ("X-B", "2")]
                .map(|(name, value)| (name.to_owned(), value.to_owned()))
                .into(),
            ..ModelProfile::default()
        });
        let headers = |headers: Value| {
            let draft = draft(json!({ "name": "team", "extraHeaders": headers }));
            draft.profile(&config).map(|profile| profile.extra_headers)
        };
        let kept = headers(json!({ "X-A": null, "X-C": "3" })).unwrap();
        let kept: Vec<_> = kept.iter().map(|(n, v)| (n.as_str(), v.as_str())).collect();
        assert_eq!(kept, [("X-A", "1"), ("X-C", "3")]);
        for refused in [
            json!({ "X-New": null }),
            json!({ "bad name": "v" }),
            json!({ "X": "a\nb" }),
        ] {
            assert!(headers(refused).is_err());
        }
    }

    #[test]
    fn values_nobody_can_mean_are_refused() {
        for field in [
            json!({ "contextWindow": 5 }),
            json!({ "maxTokens": 0 }),
            json!({ "temperature": 3.0 }),
            json!({ "idleTimeoutSecs": 0 }),
            json!({ "caCertPath": "/no/such/bundle.pem" }),
            json!({ "authHeaderName": "two words" }),
        ] {
            let mut fields = json!({ "name": "team", "baseUrl": "https://ai.example.internal/v1" });
            let object = fields.as_object_mut().unwrap();
            object.extend(field.as_object().unwrap().clone());
            assert!(
                draft(fields).profile(&AppConfig::default()).is_err(),
                "{field}"
            );
        }
    }
}
