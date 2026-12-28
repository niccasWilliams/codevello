//! MCP servers as the editor shows them. No credential is part of it, wherever it is kept.

use crate::hub::Snapshot;
use crate::mcp_draft::{looks_secret, plain_arg};
use crate::server::Host;
use codevello_agent::tool_tokens;
use codevello_auth::OAuthTokenBundle;
use codevello_core::{ConfigLayers, Layer, McpServerConfig, McpTransportConfig, OAuthConfig};
use codevello_mcp::{secret_account, secret_names, McpProblem, McpServerHealth, NamespacedMcpTool};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};

/// Who brought a server along, which decides whether it can be changed here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Source {
    User,
    Organisation,
    Editor,
}

impl Source {
    pub(crate) fn of(layers: &ConfigLayers, name: &str) -> Self {
        match layers.organisation(&["mcp_servers", name]) {
            Some(_) => Self::Organisation,
            None => Self::User,
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Organisation => "organization",
            Self::Editor => "editor",
        }
    }

    /// Why a server from here cannot be changed.
    pub(crate) fn locked(self) -> Option<&'static str> {
        match self {
            Self::User => None,
            Self::Organisation => Some("Set up by your organisation; you can switch it off."),
            Self::Editor => Some("Passed along by the editor; change it there."),
        }
    }
}

/// The name of a layer on the wire.
pub(crate) fn layer_id(layer: Layer) -> &'static str {
    match layer {
        Layer::Default => "default",
        Layer::Organisation => "organization",
        Layer::User => "user",
    }
}

/// Whether the organisation switched a server off, which a user cannot undo.
pub(crate) fn is_switched_off(layers: &ConfigLayers, name: &str) -> bool {
    let switch = layers.organisation(&["mcp_servers", name, "enabled"]);
    switch.is_some_and(|switch| switch.as_bool() == Some(false))
}

pub(crate) struct Shown<'a> {
    pub name: &'a str,
    pub config: &'a McpServerConfig,
    pub source: Source,
    pub switched_off: bool,
    /// `None` while no chat uses the server as it is configured.
    pub health: Option<&'a McpServerHealth>,
    pub tools: &'a [NamespacedMcpTool],
}

impl<'a> Shown<'a> {
    pub(crate) fn connected(
        name: &'a str,
        snapshot: &'a Snapshot,
        source: Source,
        layers: &ConfigLayers,
    ) -> Self {
        Self {
            name,
            config: &snapshot.config,
            source,
            switched_off: is_switched_off(layers, name),
            health: Some(&snapshot.health),
            tools: &snapshot.tools,
        }
    }
}

pub(crate) async fn server(host: &Host, shown: Shown<'_>) -> Value {
    let Shown {
        name,
        config,
        source,
        switched_off,
        health,
        tools,
    } = shown;
    let Kept { secrets, signed_in } = kept(host, name, config).await;
    let mut view = json!({
        "name": name,
        "description": config.description,
        "enabled": config.enabled,
        "readOnly": config.read_only,
        "source": source.id(),
        "revision": revision(host, config),
        "editable": source.locked().is_none(),
        "lockedReason": source.locked(),
        "canToggle": source != Source::Editor && (config.enabled || !switched_off),
        "toolTokens": tools.iter().map(tool_tokens).sum::<usize>(),
        "tools": tools.iter().map(tool).collect::<Vec<_>>(),
    });
    let (state, problem) = state(host, config, health);
    let mut warnings = Vec::new();
    let mut add = |fields: Value| {
        if let (Some(view), Value::Object(fields)) = (view.as_object_mut(), fields) {
            view.extend(fields);
        }
    };
    add(json!({ "state": state, "problem": problem }));
    let mut pairs = |pairs: &BTreeMap<String, String>| -> Vec<Value> {
        let pairs = pairs.iter();
        pairs
            .map(|(name, text)| pair(host, name, text, &secrets, &mut warnings))
            .collect()
    };
    match &config.transport {
        McpTransportConfig::Stdio { command, args, env } => {
            let env = pairs(env);
            add(json!({
                "transport": "stdio",
                "command": plain_arg(host, command),
                "args": args.iter().map(|arg| plain_arg(host, arg)).collect::<Vec<_>>(),
                "env": env,
            }));
        }
        McpTransportConfig::StreamableHttp {
            url,
            headers,
            allow_insecure_http,
            oauth,
        } => {
            let headers = pairs(headers);
            add(json!({
                "transport": "http",
                "url": plain_arg(host, url),
                "headers": headers,
                "allowInsecureHttp": allow_insecure_http,
                "oauth": oauth.as_ref().map(oauth_view),
                "signedIn": oauth.as_ref().map(|_| signed_in),
            }));
        }
    }
    let missing: Vec<&String> = secrets
        .iter()
        .filter_map(|(name, stored)| (!stored).then_some(name))
        .collect();
    add(json!({ "missingSecrets": missing, "warnings": warnings }));
    view
}

/// Tells one state of a server's settings from another. A credential in it does not count:
/// what is derived from one must not be shown either.
pub(crate) fn revision(host: &Host, config: &McpServerConfig) -> String {
    let mut config = config.clone();
    let clear = |pairs: &mut BTreeMap<String, String>| {
        for (name, text) in pairs {
            if looks_secret(host, name, text) {
                text.clear();
            }
        }
    };
    match &mut config.transport {
        McpTransportConfig::Stdio { command, args, env } => {
            for text in args.iter_mut().chain([command]) {
                *text = plain_arg(host, text);
            }
            clear(env);
        }
        McpTransportConfig::StreamableHttp { url, headers, .. } => {
            *url = plain_arg(host, url);
            clear(headers);
        }
    }
    let mut hasher = DefaultHasher::new();
    format!("{config:?}").hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

fn oauth_view(oauth: &OAuthConfig) -> Value {
    json!({
        "clientId": oauth.client_id,
        "scopes": oauth.scopes,
        "authorizationUrl": oauth.authorization_url,
        "tokenUrl": oauth.token_url,
        "redirectPort": oauth.redirect_port,
        "resource": oauth.resource,
    })
}

/// A header or variable. A credential is named and never shown, also one that somebody wrote
/// into the configuration file.
fn pair(
    host: &Host,
    name: &str,
    text: &str,
    secrets: &BTreeMap<String, bool>,
    warnings: &mut Vec<String>,
) -> Value {
    let transport = McpTransportConfig::Stdio {
        command: String::new(),
        args: vec![text.to_owned()],
        env: BTreeMap::new(),
    };
    let named = secret_names(&transport);
    if !named.is_empty() {
        let stored = named.iter().all(|name| secrets.get(name) == Some(&true));
        return json!({ "name": name, "value": null, "secret": true, "stored": stored });
    }
    if looks_secret(host, name, text) {
        warnings.push(format!(
            "`{name}` is in the configuration file in plain text. Save the server to move it to \
             the credential store."
        ));
        return json!({
            "name": name, "value": null, "secret": true, "stored": true, "inPlainText": true,
        });
    }
    json!({ "name": name, "value": text, "secret": false })
}

pub(crate) fn tool(tool: &NamespacedMcpTool) -> Value {
    json!({
        "name": tool.raw_tool_name,
        "description": tool.info.description,
        "access": if tool.read_only { "read" } else { "write" },
        "tokens": tool_tokens(tool),
    })
}

/// The state of a server and, where something is wrong, what it is and what helps.
pub(crate) fn state(
    host: &Host,
    config: &McpServerConfig,
    health: Option<&McpServerHealth>,
) -> (&'static str, Value) {
    if !config.enabled {
        return ("disabled", Value::Null);
    }
    match health {
        None => ("idle", Value::Null),
        Some(McpServerHealth::Disabled) => ("disabled", Value::Null),
        Some(McpServerHealth::Starting) => ("starting", Value::Null),
        Some(McpServerHealth::Connected { .. }) => ("connected", Value::Null),
        Some(McpServerHealth::AuthRequired { detail }) => {
            let has_oauth = matches!(
                config.transport,
                McpTransportConfig::StreamableHttp { oauth: Some(_), .. }
            );
            let (next, action) = if has_oauth {
                ("Sign in with your browser.", "signIn")
            } else {
                let next = "Enter the client ID your identity provider registered for this \
                            program, or add an Authorization header with a token.";
                (next, "edit")
            };
            let problem = json!({
                "code": "signInRequired",
                "message": "The server wants to know who you are.",
                "detail": host.redactor.redact(detail),
                "nextStep": next,
                "action": action,
            });
            ("signInRequired", problem)
        }
        Some(McpServerHealth::Error { problem, detail }) => {
            let (code, message, action) = explained(*problem);
            let problem = json!({
                "code": code,
                "message": message,
                "detail": host.redactor.redact(detail),
                "nextStep": problem.next_step(),
                "action": action,
            });
            ("error", problem)
        }
    }
}

fn explained(problem: McpProblem) -> (&'static str, &'static str, &'static str) {
    match problem {
        McpProblem::ProgramNotFound => ("programNotFound", "The program was not found.", "edit"),
        McpProblem::NotStarted => ("notStarted", "The program could not be started.", "edit"),
        McpProblem::Ended => ("ended", "The program ended right after its start.", "edit"),
        McpProblem::MissingSecret => ("missingSecret", "A key or token is missing.", "edit"),
        McpProblem::Exposed => (
            "insecureAddress",
            "Credentials would travel unencrypted, so nothing was sent.",
            "edit",
        ),
        McpProblem::Unreachable => ("unreachable", "The server cannot be reached.", "reconnect"),
        McpProblem::TimedOut => (
            "timedOut",
            "The server did not answer in time.",
            "reconnect",
        ),
        McpProblem::Refused => ("refused", "The server refuses access.", "reconnect"),
        McpProblem::WrongAddress => (
            "wrongAddress",
            "There is no MCP server at this address.",
            "edit",
        ),
        McpProblem::Server => ("server", "The server answered with an error.", "reconnect"),
    }
}

struct Kept {
    /// The names the configuration refers to, and whether a value is stored for each.
    secrets: BTreeMap<String, bool>,
    signed_in: bool,
}

/// What the credential store holds for a server. Read off the runtime's threads: it may wait
/// for the user to unlock it.
async fn kept(host: &Host, name: &str, config: &McpServerConfig) -> Kept {
    let (store, server, transport) = (
        host.secrets.clone(),
        name.to_owned(),
        config.transport.clone(),
    );
    let read = tokio::task::spawn_blocking(move || {
        let names = secret_names(&transport).into_iter();
        let secrets = names.map(|name| {
            let stored = store.get_secret(&secret_account(&server, &name));
            (name, stored.is_ok_and(|value| value.is_some()))
        });
        let signed_in = match &transport {
            McpTransportConfig::StreamableHttp {
                url,
                oauth: Some(oauth),
                ..
            } => OAuthTokenBundle::load_from_store(store.as_ref(), &server)
                .is_some_and(|tokens| tokens.is_for(url, oauth)),
            _ => false,
        };
        Kept {
            secrets: secrets.collect(),
            signed_in,
        }
    });
    read.await.unwrap_or(Kept {
        secrets: BTreeMap::new(),
        signed_in: false,
    })
}
