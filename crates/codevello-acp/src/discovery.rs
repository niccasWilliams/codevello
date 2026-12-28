//! Finds out by itself which models the connection in use offers: when a chat opens and then,
//! while it is used, every few hours. No chat waits for it and no failure disturbs one.

use crate::protocol::params;
use crate::rpc::RpcError;
use crate::server::{Host, Server};
use crate::session::{config_error, Session};
use codevello_core::{
    Answer, AppConfig, ConfigError, ListStatus, ModelCatalog, ModelProfile, ProviderKind,
};
use codevello_llm::{LlmProvider, ModelInfo};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;

const MODEL_LIST_TIMEOUT: Duration = Duration::from_secs(8);

const AZURE: &str = "Azure lists the models it could run, not the deployments you can use. Enter \
    the name of your deployment as the model. Whoever set it up knows it; it is also in the \
    Azure portal under Deployments.";
pub(crate) const NO_LIST: &str =
    "This endpoint has no list of its models. Enter the name of the model as \
    whoever runs the endpoint gave it to you.";
const FAILED: &str = "The endpoint did not answer the last question for its models. Test the \
    connection to see why.";

#[derive(Deserialize)]
struct Seen {
    /// Values of the option `model`.
    models: Vec<String>,
}

/// Asks an endpoint which models it serves; `None` if it has no list.
pub(crate) async fn served_models(
    provider: &dyn LlmProvider,
) -> Result<Option<Vec<ModelInfo>>, String> {
    let listed = tokio::time::timeout(MODEL_LIST_TIMEOUT, provider.served_models()).await;
    let unanswered = |_| format!("no answer after {} s", MODEL_LIST_TIMEOUT.as_secs());
    let served = listed.map_err(unanswered)?;
    served.map_err(|error| error.to_string())
}

pub(crate) fn answer_of(served: Option<&[ModelInfo]>) -> Answer {
    served.map_or(Answer::NoList, |models| {
        Answer::Models(models.iter().map(|model| model.id.clone()).collect())
    })
}

/// Where the models of a connection come from, how old that is, and what to do if there is no
/// list. `null` for the demo.
pub(crate) fn model_list(name: &str, profile: &ModelProfile, catalog: &ModelCatalog) -> Value {
    if profile.provider == ProviderKind::Demo {
        return Value::Null;
    }
    let listing = catalog.listing(name, profile);
    let has_list = listing.is_some_and(|listing| !listing.models.is_empty());
    let (status, message) = match listing.map(|listing| listing.status).unwrap_or_default() {
        _ if profile.provider == ProviderKind::AzureOpenAi => ("deployments", Some(AZURE)),
        ListStatus::Unchecked => ("unchecked", None),
        ListStatus::Listed => ("listed", None),
        ListStatus::Unsupported => ("unsupported", Some(NO_LIST)),
        ListStatus::Failed => ("failed", Some(FAILED)),
    };
    json!({
        "source": if has_list { "server" } else { "configured" },
        "status": status,
        "message": message,
        "checkedAt": listing.and_then(|listing| listing.checked_at),
        "listedAt": listing.and_then(|listing| listing.listed_at),
    })
}

/// `config` with the listed models beside those the user entered, for showing and choosing.
/// Never saved: a model the endpoint drops is then no longer offered.
pub(crate) fn with_listed(config: &AppConfig, catalog: &ModelCatalog) -> AppConfig {
    let mut offered = config.clone();
    for (name, profile) in &mut offered.profiles {
        let listed = catalog.listing(name, profile);
        let listed = listed.map(|listing| listing.models.clone());
        for model in listed.unwrap_or_default() {
            if !profile.available_models.contains(&model) {
                profile.available_models.push(model);
            }
        }
    }
    offered
}

impl Host {
    /// Works on the file with the model lists, which other windows use too, off the runtime's
    /// threads.
    pub(crate) async fn catalog<T, F>(&self, work: F) -> Result<T, RpcError>
    where
        T: Send + 'static,
        F: FnOnce(&Host) -> Result<T, ConfigError> + Send + 'static,
    {
        let host = self.clone();
        let done = tokio::task::spawn_blocking(move || {
            work(&host).map_err(|error| config_error(&host, &error))
        });
        let crashed = |_| RpcError::failed("The list of models could not be read.");
        done.await.map_err(crashed)?
    }
}

impl Server {
    /// Has a look, without anybody waiting, whether the models of the connection `session` uses
    /// should be asked for again, and shows what other windows found out.
    pub(crate) fn look_for_models(self: &Arc<Self>, session: &Arc<Session>) {
        let (server, session) = (self.clone(), session.clone());
        self.aside(async move {
            if let Err(error) = server.discover(&session).await {
                tracing::debug!("models not looked up: {}", error.message);
            }
        });
    }

    async fn discover(&self, session: &Session) -> Result<(), RpcError> {
        let config = session.config();
        let (name, profile) = config.active_model_profile();
        let (name, profile) = (name.to_owned(), profile.clone());
        // The one has nothing to tell and the other tells the wrong names.
        let has_list = !matches!(
            profile.provider,
            ProviderKind::Demo | ProviderKind::AzureOpenAi
        );
        let asks = has_list && config.security.discover_models;
        let claim = (name.clone(), profile.clone());
        let claimed = self.host.catalog(move |host| {
            if asks {
                ModelCatalog::claim(&host.paths, &claim.0, &claim.1)
            } else {
                Ok((ModelCatalog::load(&host.paths), false))
            }
        });
        let (catalog, is_due) = claimed.await?;
        self.show_models(&catalog).await;
        if is_due {
            let answer = match self.ask(session, &name, &profile).await {
                Ok(served) => answer_of(served.as_deref()),
                Err(why) => {
                    tracing::debug!("no model list: {}", self.host.redactor.redact(&why));
                    Answer::Failed
                }
            };
            self.record_models(name, profile, answer).await?;
        }
        Ok(())
    }

    async fn ask(
        &self,
        session: &Session,
        name: &str,
        profile: &ModelProfile,
    ) -> Result<Option<Vec<ModelInfo>>, String> {
        let connection = session.connection(&self.host).await;
        let connection = connection.map_err(|error| error.to_string())?;
        // The answer is written down under this name.
        let config = session.config();
        let (now, in_use) = config.active_model_profile();
        if now != name || in_use.base_url != profile.base_url {
            return Err("another connection was chosen meanwhile".to_owned());
        }
        served_models(connection.provider.as_ref()).await
    }

    pub(crate) async fn record_models(
        &self,
        name: String,
        profile: ModelProfile,
        answer: Answer,
    ) -> Result<(), RpcError> {
        let record = move |host: &Host| ModelCatalog::record(&host.paths, &name, &profile, answer);
        let catalog = self.host.catalog(record).await?;
        self.show_models(&catalog).await;
        Ok(())
    }

    /// Hands the lists to every open chat and tells the editor where that changes something.
    pub(crate) async fn show_models(&self, catalog: &ModelCatalog) {
        for session in self.sessions() {
            let before = session.options().await;
            session.set_catalog(catalog.clone());
            if session.options().await != before {
                self.options_changed(&session).await;
            }
        }
    }

    /// `models/refresh`: the user asks now, whenever it was done last.
    pub(crate) async fn refresh_models(&self, session: &Session) -> Result<Value, RpcError> {
        let config = session.config();
        let (name, profile) = config.active_model_profile();
        let (name, profile) = (name.to_owned(), profile.clone());
        if profile.provider != ProviderKind::Demo {
            let served = self.ask(session, &name, &profile).await;
            let answer = served
                .as_ref()
                .map_or(Answer::Failed, |served| answer_of(served.as_deref()));
            self.record_models(name, profile, answer).await?;
            served.map_err(|why| RpcError::failed(self.host.redactor.redact(&why)))?;
        }
        Ok(json!({ "configOptions": session.options().await }))
    }

    /// `models/seen`: the user has looked at these, so they are no longer new.
    pub(crate) async fn models_seen(&self, request: Value) -> Result<Value, RpcError> {
        let Seen { models } = params(request)?;
        let named = models.iter().filter_map(|value| value.split_once("::"));
        let seen: Vec<_> = named
            .map(|(name, model)| (name.to_owned(), model.to_owned()))
            .collect();
        let mark = move |host: &Host| ModelCatalog::mark_seen(&host.paths, &seen);
        let catalog = self.host.catalog(mark).await?;
        self.show_models(&catalog).await;
        Ok(json!({}))
    }
}
