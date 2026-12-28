//! Model connections, set up from the editor: list, test, save, rename, delete and choose them.
//!
//! This is the editor's counterpart of `setup`: base URL, key and model are entered in a
//! form instead of a terminal. A key arrives in one message and goes to the credential
//! store; it is never written to the configuration, never logged and never sent back. Neither
//! are the values of extra headers, which can carry a credential as well.

mod draft;
mod report;

use crate::options::model_details;
use crate::rpc::RpcError;
use crate::server::Host;
use crate::session::config_error;
use codevello_agent::facts_by_name;
use codevello_core::{same_origin, AppConfig, AuthType, ModelProfile, DEMO_PROFILE};
use codevello_llm::{check, idle_timeout};
use draft::{check_name, Draft};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::time::Duration;

const MODEL_LIST_TIMEOUT: Duration = Duration::from_secs(8);
/// How long a test may take, unless the connection allows its model less.
const CHECK_TIMEOUT: Duration = Duration::from_secs(60);
/// The same for a local model, which may first have to be loaded.
const LOCAL_CHECK_TIMEOUT: Duration = Duration::from_secs(300);
/// Models remembered per connection; gateways can list hundreds.
const MAX_REMEMBERED_MODELS: usize = 200;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Submitted {
    connection: Draft,
    /// A newly typed key. Left out or empty, the stored one stays in use.
    #[serde(default)]
    api_key: Option<String>,
    /// Forgets the stored key.
    #[serde(default)]
    remove_key: bool,
    /// Models the endpoint listed in a test, to be remembered with the connection.
    #[serde(default)]
    models: Vec<String>,
    /// Whether the saved connection becomes the one in use.
    #[serde(default = "yes")]
    pub(crate) activate: bool,
}

fn yes() -> bool {
    true
}

/// The connection a request is about.
#[derive(Debug, Deserialize)]
pub(crate) struct Named {
    pub(crate) name: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Renaming {
    pub(crate) name: String,
    pub(crate) new_name: String,
}

impl Submitted {
    fn typed_key(&self) -> Option<String> {
        let key = self.api_key.as_deref().map(str::trim).unwrap_or_default();
        (!key.is_empty()).then(|| key.to_owned())
    }
}

/// The connections the organisation provides. Without knowing them none could be told from
/// the user's own, so a file that cannot be read is an error.
fn managed(host: &Host) -> Result<BTreeSet<String>, RpcError> {
    AppConfig::managed_profiles(&host.paths).map_err(|error| config_error(host, &error))
}

/// Every connection with what a form needs to show it. Keys are named as present or
/// absent, nothing more.
pub(crate) async fn list(host: &Host, config: &AppConfig) -> Result<Value, RpcError> {
    let managed = managed(host)?;
    let mut connections = Vec::new();
    for (name, profile) in &config.profiles {
        let has_key = host.stored_key(name, profile).await.is_some();
        let mut entry = described(name, profile);
        entry["hasKey"] = has_key.into();
        entry["managed"] = managed.contains(name).into();
        connections.push(entry);
    }
    Ok(json!({
        "active": config.active_model_profile().0,
        "connections": connections,
        "configFile": host.paths.user_config_file.to_string_lossy(),
    }))
}

fn described(name: &str, profile: &ModelProfile) -> Value {
    let models = std::iter::once(&profile.model).chain(&profile.available_models);
    let mut seen = BTreeSet::new();
    let details = models.filter(|model| !model.is_empty() && seen.insert(*model));
    let details = details.map(|model| {
        let mut details = model_details(&facts_by_name(profile, model));
        details["id"] = model.as_str().into();
        details
    });
    json!({
        "name": name,
        "label": profile.effective_label(name),
        "provider": profile.provider,
        "providerLabel": profile.provider.label(),
        "baseUrl": profile.base_url,
        "model": profile.model,
        "models": profile.available_models,
        "modelDetails": details.collect::<Vec<_>>(),
        "apiVersion": profile.api_version,
        "dataBoundary": profile.data_boundary,
        "dataBoundaryLabel": profile.data_boundary.label(),
        "needsKey": profile.auth_type != AuthType::None,
        "builtIn": name == DEMO_PROFILE,
        "authType": profile.auth_type,
        "authHeaderName": profile.auth_header_name,
        "contextWindow": profile.context_window,
        "maxTokens": profile.max_tokens,
        "temperature": profile.temperature,
        "wireApi": profile.wire_api,
        "reasoningEffort": profile.reasoning_effort,
        "thinking": profile.thinking,
        "thinkingDisplay": profile.thinking_display,
        "idleTimeoutSecs": profile.idle_timeout_secs,
        "effectiveIdleTimeoutSecs": idle_timeout(profile).as_secs(),
        "caCertPath": profile.ca_cert_path,
        "allowInsecureHttp": profile.allow_insecure_http,
        "extraHeaders": profile.extra_headers.keys().collect::<Vec<_>>(),
    })
}

/// A credential was given for one address. Sent to another without being asked for again, a slip
/// in the address would hand it to a stranger. Returns the entry of a key that belongs to the
/// old address and is to be replaced or removed.
async fn check_destination(
    host: &Host,
    config: &AppConfig,
    submitted: &Submitted,
    profile: &ModelProfile,
) -> Result<Option<String>, RpcError> {
    let draft = &submitted.connection;
    let Some(known) = config.profiles.get(&draft.name) else {
        return Ok(None);
    };
    if same_origin(&known.base_url, &profile.base_url) {
        return Ok(None);
    }
    let key_ref = known.effective_key_ref(&draft.name);
    // Also one that is not in use just now: it would be, once a key is asked for again.
    let (secrets, entry) = (host.secrets.clone(), key_ref.clone());
    let stored = tokio::task::spawn_blocking(move || secrets.get_secret(&entry)).await;
    let has_key = match stored.map_err(|error| error.to_string()) {
        Ok(Ok(key)) => key.is_some(),
        // A connection without a key works without a credential store.
        _ if known.auth_type == AuthType::None => false,
        Ok(Err(error)) => return Err(unreadable(&error.to_string())),
        Err(error) => return Err(unreadable(&error)),
    };
    let needs_key = has_key && !submitted.remove_key && submitted.typed_key().is_none();
    let is_kept = |name: &&String| match &draft.extra_headers {
        Some(headers) => headers.get(*name).is_some_and(Option::is_none),
        None => true,
    };
    let kept: Vec<&String> = known.extra_headers.keys().filter(is_kept).collect();
    if !needs_key && kept.is_empty() {
        return Ok(has_key.then_some(key_ref));
    }
    let mut missing: Vec<String> = Vec::new();
    missing.extend(needs_key.then(|| "the API key".to_owned()));
    missing.extend(kept.iter().map(|name| format!("the value of {name}")));
    let why = format!(
        "The address changed. Enter {} again to send it there, or remove it.",
        missing.join(", ")
    );
    Err(RpcError::refused("address_changed", why)
        .with("apiKey", needs_key.into())
        .with("names", json!(kept)))
}

fn unreadable(error: &str) -> RpcError {
    RpcError::failed(format!("The stored key could not be read: {error}"))
        .with("reason", "credential_store".into())
}

/// The draft's profile with the key it would use: the typed one, or else the stored one.
/// Unless the form says how to authenticate, whether to do so follows from there being a key,
/// as in `setup`. Also names the entry of a key that has to stay behind; see
/// [`check_destination`].
async fn with_key(
    host: &Host,
    config: &AppConfig,
    submitted: &Submitted,
) -> Result<(ModelProfile, Option<String>, Option<String>), RpcError> {
    let draft = &submitted.connection;
    let mut profile = draft.profile(config)?;
    let left_behind = check_destination(host, config, submitted, &profile).await?;
    let typed = submitted.typed_key();
    if let Some(key) = &typed {
        host.redactor.register_secret(key);
    }
    let stored = if typed.is_some() || submitted.remove_key {
        None
    } else {
        // Asked with authentication on, or a connection saved without it hides its key.
        let asking = ModelProfile {
            auth_type: AuthType::default(),
            ..profile.clone()
        };
        host.stored_key(&draft.name, &asking).await
    };
    let key = typed.or(stored);
    if draft.auth_type.is_none() && !managed(host)?.contains(&draft.name) {
        profile.auth_type = match (key.is_some(), profile.auth_type) {
            (false, _) => AuthType::None,
            (true, AuthType::None) => AuthType::default(),
            (true, configured) => configured,
        };
    }
    Ok((profile, key, left_behind))
}

/// Asks the endpoint for its models and, when a model is chosen, for one short answer with a
/// harmless tool call. Nothing is saved: a key that fails here has not replaced one that worked.
pub(crate) async fn test(
    host: &Host,
    config: &AppConfig,
    submitted: &Submitted,
) -> Result<Value, RpcError> {
    let (profile, key, _) = with_key(host, config, submitted).await?;
    let connection = match (host.connect)(&profile, key, host.redactor.clone()) {
        Ok(connection) => connection,
        Err(error) => {
            let why = Err(host.redactor.redact(&error.to_string()));
            return Ok(report::of(&profile, &[], why, &host.redactor));
        }
    };
    let provider = connection.provider.as_ref();
    let listed = tokio::time::timeout(MODEL_LIST_TIMEOUT, provider.list_models()).await;
    let listed = listed.ok().and_then(Result::ok).unwrap_or_default();
    let outcome = if profile.model.is_empty() {
        Err("Choose a model to test the connection with.".to_owned())
    } else {
        let silence = idle_timeout(&profile);
        let local = silence > LOCAL_CHECK_TIMEOUT;
        let patience = silence.min(if local {
            LOCAL_CHECK_TIMEOUT
        } else {
            CHECK_TIMEOUT
        });
        let checked = check(provider, &profile.model, profile.reasoning_effort);
        let checked = tokio::time::timeout(patience, checked).await;
        checked.map_err(|_| format!("no answer after {} s", patience.as_secs()))
    };
    Ok(report::of(&profile, &listed, outcome, &host.redactor))
}

/// Runs `work` on the credential store off the runtime's threads: it may wait for the user to
/// unlock it.
async fn on_secrets<F>(host: &Host, what: &str, work: F) -> Result<(), RpcError>
where
    F: FnOnce(&dyn codevello_auth::SecretStore) -> Result<(), String> + Send + 'static,
{
    let secrets = host.secrets.clone();
    let done = tokio::task::spawn_blocking(move || work(secrets.as_ref())).await;
    let done = done.unwrap_or_else(|error| Err(error.to_string()));
    done.map_err(|error| RpcError::failed(format!("The key could not be {what}: {error}")))
}

fn store(host: &Host, config: &mut AppConfig) -> Result<(), RpcError> {
    let saved = config.save_user_config(&host.paths);
    saved.map_err(|error| config_error(host, &error))
}

/// Stores the key, if one was typed, and writes the connection to the user's configuration.
pub(crate) async fn save(
    host: &Host,
    config: &mut AppConfig,
    submitted: &Submitted,
) -> Result<(), RpcError> {
    let name = submitted.connection.name.clone();
    let (mut profile, _, left_behind) = with_key(host, config, submitted).await?;
    if profile.model.is_empty() {
        return Err(RpcError::invalid_params("no model chosen"));
    }
    if managed(host)?.contains(&name) {
        only_choices_changed(config.profiles.get(&name), &profile)?;
    }
    if left_behind.is_some() {
        profile.key_ref = config.fresh_key_ref(&name);
    }
    let key_ref = profile.effective_key_ref(&name);
    if let Some(key) = submitted.typed_key() {
        let write = move |secrets: &dyn codevello_auth::SecretStore| {
            let stored = secrets.set_secret(&key_ref, &key);
            stored.map_err(|error| error.to_string())
        };
        on_secrets(host, "stored", write).await?;
    } else if submitted.remove_key {
        forget_key(host, config, &name, key_ref).await?;
    }
    remember_models(&mut profile, submitted.models.iter().cloned());
    config.profiles.insert(name.clone(), profile);
    if submitted.activate {
        config.active_profile.clone_from(&name);
    }
    store(host, config)?;
    // Last: had saving failed, the old address would still need its key.
    if let Some(entry) = left_behind.filter(|entry| !config.uses_key_ref(entry)) {
        if forget_key(host, config, &name, entry).await.is_err() {
            tracing::warn!("the key for the old address could not be removed");
        }
    }
    Ok(())
}

/// Of a connection the organisation provides, only what each user chooses may differ.
fn only_choices_changed(
    configured: Option<&ModelProfile>,
    wanted: &ModelProfile,
) -> Result<(), RpcError> {
    let Some(configured) = configured else {
        return Ok(());
    };
    let as_configured = ModelProfile {
        model: configured.model.clone(),
        reasoning_effort: configured.reasoning_effort,
        ..wanted.clone()
    };
    if as_configured == *configured {
        return Ok(());
    }
    Err(RpcError::invalid_params(
        "this connection is provided by your organisation; only its key, model and reasoning \
         effort can be changed. Save it under another name to change more",
    ))
}

/// Removes the key of `name` unless another connection uses the same entry.
async fn forget_key(
    host: &Host,
    config: &AppConfig,
    name: &str,
    key_ref: String,
) -> Result<(), RpcError> {
    let mut others = config.profiles.iter().filter(|(other, _)| *other != name);
    if others.any(|(other, profile)| profile.effective_key_ref(other) == key_ref) {
        return Ok(());
    }
    let remove = move |secrets: &dyn codevello_auth::SecretStore| {
        let removed = secrets.delete_secret(&key_ref);
        removed.map_err(|error| error.to_string())
    };
    on_secrets(host, "removed", remove).await
}

/// The profile of a connection the user may rename or delete.
fn own<'a>(host: &Host, config: &'a AppConfig, name: &str) -> Result<&'a ModelProfile, RpcError> {
    if name == DEMO_PROFILE {
        return Err(RpcError::invalid_params("the demo connection is built in"));
    }
    if managed(host)?.contains(name) {
        return Err(RpcError::invalid_params(
            "this connection is provided by your organisation and cannot be renamed or deleted",
        ));
    }
    config.profiles.get(name).ok_or_else(|| unknown(name))
}

fn unknown(name: &str) -> RpcError {
    RpcError::invalid_params(format!("there is no connection `{name}`"))
}

/// Gives a connection another name. Its key moves along, so that a new connection under the
/// old name does not inherit it.
pub(crate) async fn rename(
    host: &Host,
    config: &mut AppConfig,
    renaming: &Renaming,
) -> Result<(), RpcError> {
    let (name, new_name) = (&renaming.name, &renaming.new_name);
    let mut profile = own(host, config, name)?.clone();
    check_name(new_name)?;
    if config.profiles.contains_key(new_name) {
        let why = format!("there already is a connection `{new_name}`");
        return Err(RpcError::invalid_params(why));
    }
    let (from, to) = (
        profile.effective_key_ref(name),
        profile.effective_key_ref(new_name),
    );
    let moves = from != to;
    if moves {
        let (source, target) = (from.clone(), to);
        let copy = move |secrets: &dyn codevello_auth::SecretStore| {
            let copied = secrets.get_secret(&source).and_then(|key| match key {
                Some(key) => secrets.set_secret(&target, &key),
                None => Ok(()),
            });
            copied.map_err(|error| error.to_string())
        };
        on_secrets(host, "moved", copy).await?;
    }
    if profile.label == *name {
        profile.label.clone_from(new_name);
    }
    let previous = config.clone();
    config.profiles.remove(name);
    config.profiles.insert(new_name.clone(), profile);
    if config.active_profile == *name {
        config.active_profile.clone_from(new_name);
    }
    store(host, config)?;
    // Last, so that a failure before leaves the connection as it was. A copy that stays behind
    // does no harm.
    if moves && forget_key(host, &previous, name, from).await.is_err() {
        tracing::warn!("the key of a renamed connection was left under its old name");
    }
    Ok(())
}

/// Removes a connection and its key. If it was in use, another one takes its place.
pub(crate) async fn delete(
    host: &Host,
    config: &mut AppConfig,
    name: &str,
) -> Result<(), RpcError> {
    let key_ref = own(host, config, name)?.effective_key_ref(name);
    forget_key(host, config, name, key_ref).await?;
    config.profiles.remove(name);
    if config.active_profile == name {
        let next = config.profiles.keys().find(|other| *other != DEMO_PROFILE);
        let next = next.cloned();
        config.active_profile = next.unwrap_or_else(|| DEMO_PROFILE.to_owned());
    }
    store(host, config)
}

/// Makes a connection the one in use.
pub(crate) fn activate(host: &Host, config: &mut AppConfig, name: &str) -> Result<(), RpcError> {
    if !config.profiles.contains_key(name) {
        return Err(unknown(name));
    }
    name.clone_into(&mut config.active_profile);
    store(host, config)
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

/// Asks an endpoint which models it serves.
pub(crate) async fn served_models(
    host: &Host,
    provider: &dyn codevello_llm::LlmProvider,
) -> Result<Vec<String>, RpcError> {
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
    Ok(models.into_iter().map(|model| model.id).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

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
