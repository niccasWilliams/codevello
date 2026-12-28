//! Model connections, set up from the editor: list them, test one, save one.
//!
//! This is the editor's counterpart of `setup`: base URL, key and model are entered in a
//! form instead of a terminal. A key arrives in one message and goes to the credential
//! store; it is never written to the configuration, never logged and never sent back.

use crate::rpc::RpcError;
use crate::server::Host;
use codevello_core::{
    boundary_of, is_exposed, AppConfig, AuthType, ModelProfile, ProviderKind, DEMO_PROFILE,
};
use codevello_llm::probe;
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;
use url::Url;

const MODEL_LIST_TIMEOUT: Duration = Duration::from_secs(8);
const PROBE_TIMEOUT: Duration = Duration::from_secs(45);
/// Models remembered per connection; gateways can list hundreds.
const MAX_REMEMBERED_MODELS: usize = 200;
const MAX_NAME_CHARS: usize = 64;

/// A connection as the form holds it.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Draft {
    name: String,
    provider: ProviderKind,
    base_url: String,
    #[serde(default)]
    model: String,
    /// Azure `OpenAI` only.
    #[serde(default)]
    api_version: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Submitted {
    connection: Draft,
    /// A newly typed key. Left out or empty, the stored one stays in use.
    #[serde(default)]
    api_key: Option<String>,
    /// Models the endpoint listed in a test, to be remembered with the connection.
    #[serde(default)]
    models: Vec<String>,
    /// Whether the saved connection becomes the one in use.
    #[serde(default = "yes")]
    activate: bool,
}

fn yes() -> bool {
    true
}

impl Submitted {
    fn typed_key(&self) -> Option<String> {
        let key = self.api_key.as_deref().map(str::trim).unwrap_or_default();
        (!key.is_empty()).then(|| key.to_owned())
    }
}

/// Every connection with what a form needs to show it. Keys are named as present or
/// absent, nothing more.
pub(crate) async fn list(host: &Host, config: &AppConfig) -> Value {
    let mut connections = Vec::new();
    for (name, profile) in &config.profiles {
        let needs_key = profile.auth_type != AuthType::None;
        connections.push(json!({
            "name": name,
            "label": profile.effective_label(name),
            "provider": profile.provider,
            "providerLabel": profile.provider.label(),
            "baseUrl": profile.base_url,
            "model": profile.model,
            "models": profile.available_models,
            "apiVersion": profile.api_version,
            "dataBoundary": profile.data_boundary,
            "dataBoundaryLabel": profile.data_boundary.label(),
            "needsKey": needs_key,
            "hasKey": host.stored_key(name, profile).await.is_some(),
            "builtIn": name == DEMO_PROFILE,
        }));
    }
    json!({
        "active": config.active_model_profile().0,
        "connections": connections,
        "configFile": host.paths.user_config_file.to_string_lossy(),
    })
}

/// The profile a draft describes: the configured one of that name with the form's values
/// in it, or a new one.
fn profile_of(config: &AppConfig, draft: &Draft) -> Result<ModelProfile, RpcError> {
    let name = draft.name.as_str();
    let plain = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    if name.is_empty() || name.len() > MAX_NAME_CHARS || !name.chars().all(plain) {
        return Err(RpcError::invalid_params(
            "a connection name consists of up to 64 letters, digits, `-` and `_`",
        ));
    }
    if name == DEMO_PROFILE || draft.provider == ProviderKind::Demo {
        return Err(RpcError::invalid_params(format!(
            "'{DEMO_PROFILE}' is the built-in offline connection; choose another name"
        )));
    }
    let base_url = draft.base_url.trim().trim_end_matches('/');
    let address = Url::parse(base_url).ok();
    if !address.is_some_and(|url| matches!(url.scheme(), "http" | "https")) {
        return Err(RpcError::invalid_params(
            "the base URL must start with http:// or https://",
        ));
    }
    let configured = config.profiles.get(name);
    let mut profile = configured.cloned().unwrap_or_else(|| ModelProfile {
        label: name.to_owned(),
        ..ModelProfile::default()
    });
    // A label is kept only while it describes the address it was given for.
    if configured.is_none_or(|known| known.base_url != base_url) {
        profile.data_boundary = boundary_of(base_url);
    }
    profile.provider = draft.provider;
    base_url.clone_into(&mut profile.base_url);
    draft.model.trim().clone_into(&mut profile.model);
    if let Some(version) = draft.api_version.as_deref().map(str::trim) {
        profile.api_version = Some(version.to_owned()).filter(|version| !version.is_empty());
    }
    Ok(profile)
}

/// The draft's profile with the key it would use: the typed one, or else the stored one.
/// Whether it authenticates at all follows from there being a key, as in `setup`.
async fn with_key(
    host: &Host,
    config: &AppConfig,
    submitted: &Submitted,
) -> Result<(ModelProfile, Option<String>), RpcError> {
    let mut profile = profile_of(config, &submitted.connection)?;
    let typed = submitted.typed_key();
    if let Some(key) = &typed {
        host.redactor.register_secret(key);
    }
    let stored = if typed.is_some() {
        None
    } else {
        // Asked with authentication on, or a connection saved without it hides its key.
        let asking = ModelProfile {
            auth_type: AuthType::default(),
            ..profile.clone()
        };
        host.stored_key(&submitted.connection.name, &asking).await
    };
    let key = typed.or(stored);
    profile.auth_type = match (key.is_some(), profile.auth_type) {
        (false, _) => AuthType::None,
        (true, AuthType::None) => AuthType::default(),
        (true, configured) => configured,
    };
    Ok((profile, key))
}

/// Asks the endpoint for its models and, when a model is chosen, for one short answer.
/// Nothing is saved: a key that fails here has not replaced one that worked.
pub(crate) async fn test(
    host: &Host,
    config: &AppConfig,
    submitted: &Submitted,
) -> Result<Value, RpcError> {
    let (profile, key) = with_key(host, config, submitted).await?;
    let redact = |error: &dyn std::fmt::Display| host.redactor.redact(&error.to_string());
    let connection = match (host.connect)(&profile, key, host.redactor.clone()) {
        Ok(connection) => connection,
        Err(error) => return Ok(json!({ "ok": false, "error": redact(&error), "models": [] })),
    };
    let provider = connection.provider.as_ref();
    let listed = tokio::time::timeout(MODEL_LIST_TIMEOUT, provider.list_models()).await;
    let models: Vec<String> = match listed {
        Ok(Ok(models)) => models.into_iter().map(|model| model.id).collect(),
        Ok(Err(_)) | Err(_) => Vec::new(),
    };
    let outcome = if profile.model.is_empty() {
        Err("Choose a model to test the connection with.".to_owned())
    } else {
        match tokio::time::timeout(PROBE_TIMEOUT, probe(provider, &profile.model)).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(error)) => Err(redact(&error)),
            Err(_) => Err(format!("no answer after {} s", PROBE_TIMEOUT.as_secs())),
        }
    };
    Ok(json!({
        "ok": outcome.is_ok(),
        "error": outcome.err(),
        "models": models,
        "warning": exposure_warning(&profile),
    }))
}

/// What the user should know about an address before sending code to it.
fn exposure_warning(profile: &ModelProfile) -> Option<&'static str> {
    let exposed = Url::parse(&profile.base_url).is_ok_and(|url| is_exposed(&url));
    exposed.then_some(
        "This address is not encrypted; your code travels in clear. An API key is only sent \
         there with `allow_insecure_http = true` in the connection.",
    )
}

/// Stores the key, if one was typed, and writes the connection to the user's configuration.
pub(crate) async fn save(
    host: &Host,
    config: &mut AppConfig,
    submitted: &Submitted,
) -> Result<(), RpcError> {
    let (mut profile, _) = with_key(host, config, submitted).await?;
    if profile.model.is_empty() {
        return Err(RpcError::invalid_params("no model chosen"));
    }
    let name = submitted.connection.name.clone();
    if let Some(key) = submitted.typed_key() {
        let (secrets, key_ref) = (host.secrets.clone(), profile.effective_key_ref(&name));
        let stored = tokio::task::spawn_blocking(move || secrets.set_secret(&key_ref, &key));
        let failed = |error: &dyn std::fmt::Display| {
            RpcError::failed(format!("The key could not be stored: {error}"))
        };
        stored
            .await
            .map_err(|error| failed(&error))?
            .map_err(|error| failed(&error))?;
    }
    remember_models(&mut profile, submitted.models.iter().cloned());
    config.profiles.insert(name.clone(), profile);
    if submitted.activate {
        config.active_profile = name;
    }
    config
        .save_user_config(&host.paths)
        .map_err(|error| RpcError::failed(format!("The connection could not be saved: {error}")))
}

/// Adds the models that are not listed yet, the chosen one among them, keeping the order.
pub(crate) fn remember_models(profile: &mut ModelProfile, models: impl Iterator<Item = String>) {
    let chosen = std::iter::once(profile.model.clone());
    for model in chosen.chain(models.take(MAX_REMEMBERED_MODELS)) {
        if !model.is_empty() && !profile.available_models.contains(&model) {
            profile.available_models.push(model);
        }
    }
}

/// Asks the connection in use which models it serves and remembers them with it.
pub(crate) async fn refresh_models(
    host: &Host,
    config: &mut AppConfig,
    provider: &dyn codevello_llm::LlmProvider,
) -> Result<(), RpcError> {
    let listed = tokio::time::timeout(MODEL_LIST_TIMEOUT, provider.list_models()).await;
    let unanswered = |_| {
        RpcError::failed(format!(
            "no answer after {} s",
            MODEL_LIST_TIMEOUT.as_secs()
        ))
    };
    let models = listed.map_err(unanswered)?;
    let models =
        models.map_err(|error| RpcError::failed(host.redactor.redact(&error.to_string())))?;
    let name = config.active_model_profile().0.to_owned();
    if name == DEMO_PROFILE {
        return Ok(());
    }
    if let Some(profile) = config.profiles.get_mut(&name) {
        remember_models(profile, models.into_iter().map(|model| model.id));
    }
    config
        .save_user_config(&host.paths)
        .map_err(|error| RpcError::failed(format!("The models could not be saved: {error}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(name: &str, base_url: &str) -> Draft {
        Draft {
            name: name.into(),
            provider: ProviderKind::OpenAiCompatible,
            base_url: base_url.into(),
            model: " gpt-4.1 ".into(),
            api_version: None,
        }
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
            let profile = profile_of(&config, &draft(name, base_url));
            assert_eq!(profile.is_ok(), accepted, "{name} {base_url}");
        }
    }

    #[test]
    fn a_new_address_is_labelled_by_where_it_is_and_a_kept_one_keeps_its_label() {
        use codevello_core::DataBoundary::{External, Internal, Local};
        let mut config = AppConfig::default();
        let known = ModelProfile {
            base_url: "https://ai.example.internal/v1".into(),
            data_boundary: Internal,
            max_tokens: 99,
            ..ModelProfile::default()
        };
        config.profiles.insert("team".into(), known);

        let kept = profile_of(&config, &draft("team", "https://ai.example.internal/v1/")).unwrap();
        let moved = profile_of(&config, &draft("team", "http://127.0.0.1:4000")).unwrap();
        let new = profile_of(&config, &draft("other", "https://api.example.com/v1")).unwrap();

        assert_eq!((kept.data_boundary, kept.max_tokens), (Internal, 99));
        assert_eq!(
            (kept.base_url.as_str(), kept.model.as_str()),
            ("https://ai.example.internal/v1", "gpt-4.1")
        );
        assert_eq!((moved.data_boundary, moved.max_tokens), (Local, 99));
        assert_eq!((new.data_boundary, new.label.as_str()), (External, "other"));
    }

    #[test]
    fn remembered_models_keep_their_order_and_include_the_chosen_one() {
        let mut profile = ModelProfile {
            model: "b".into(),
            available_models: vec!["a".into()],
            ..ModelProfile::default()
        };

        remember_models(
            &mut profile,
            ["c", "a", "", "c"].map(String::from).into_iter(),
        );

        assert_eq!(profile.available_models, ["a", "b", "c"]);
    }
}
