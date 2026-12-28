//! An MCP server as a form or a pasted configuration describes it, turned into one that can be
//! saved. Credentials are taken out on the way: the configuration gets a reference, the
//! credential store the value.

use crate::rpc::RpcError;
use crate::server::Host;
use codevello_core::{is_exposed, McpServerConfig, McpTransportConfig, OAuthConfig};
use codevello_mcp::{secret_names, secret_reference};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::{env, iter};
use url::Url;

const MAX_NAME_CHARS: usize = 64;
/// What the redactor leaves in place of a credential.
const HIDDEN: &str = "[REDACTED]";

// No `Debug` on these: they hold credentials.
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Draft {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub read_only: bool,
    #[serde(flatten)]
    pub transport: DraftTransport,
}

fn yes() -> bool {
    true
}

#[derive(Clone, Deserialize)]
#[serde(
    tag = "transport",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub(crate) enum DraftTransport {
    Stdio {
        command: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        env: Vec<Pair>,
    },
    Http {
        url: String,
        #[serde(default)]
        headers: Vec<Pair>,
        #[serde(default)]
        allow_insecure_http: bool,
        #[serde(default)]
        oauth: Option<DraftOAuth>,
    },
}

/// A header or variable. Without a value, the one it has stays.
#[derive(Clone, Deserialize)]
pub(crate) struct Pair {
    pub name: String,
    #[serde(default)]
    pub value: Option<String>,
    /// Whether the value belongs into the credential store. Left out, it is recognised.
    #[serde(default)]
    pub secret: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct DraftOAuth {
    pub client_id: String,
    pub scopes: Vec<String>,
    pub authorization_url: Option<String>,
    pub token_url: Option<String>,
    pub redirect_port: u16,
    pub resource: Option<String>,
}

/// A draft that can be saved.
pub(crate) struct Prepared {
    pub name: String,
    pub config: McpServerConfig,
    /// Values for the credential store, by the name the configuration refers to them.
    pub secrets: BTreeMap<String, String>,
    /// Names whose stored value stays in use.
    pub kept: Vec<String>,
    /// Names nobody gave a value for.
    pub missing: Vec<String>,
    pub warnings: Vec<String>,
}

/// Whether what `name` holds is a credential, judged by the name.
fn names_credential(name: &str) -> bool {
    let name = name.to_ascii_lowercase().replace(['-', '.', ' '], "_");
    let words: Vec<&str> = name.split('_').filter(|word| !word.is_empty()).collect();
    let about = [
        "file", "path", "type", "mode", "url", "uri", "id", "dir", "name", "scheme",
    ];
    if words.last().is_some_and(|last| about.contains(last)) {
        return false;
    }
    let marks = [
        "key",
        "token",
        "secret",
        "password",
        "passwd",
        "credential",
        "authorization",
    ];
    words.contains(&"auth")
        || words.contains(&"pat")
        || words.contains(&"cookie")
        || marks.iter().any(|mark| name.contains(mark))
}

/// Whether `text` holds something in a format only credentials have, or one that is known.
fn has_credential_format(host: &Host, text: &str) -> bool {
    host.redactor.redact(text) != text
}

/// Whether the value of a header or variable must not be shown or written to a file.
pub(crate) fn looks_secret(host: &Host, name: &str, value: &str) -> bool {
    let is_reference = value.starts_with("${") && value.ends_with('}');
    let by_name = names_credential(name) && !value.trim().is_empty() && !is_reference;
    by_name || has_credential_format(host, value)
}

/// An argument or address as it may be shown.
pub(crate) fn plain_arg(host: &Host, text: &str) -> String {
    let shown = host.redactor.redact(text);
    let Some((prefix, _)) = credential_in_flag(&shown).filter(|_| shown == text) else {
        return shown;
    };
    format!("{prefix}{HIDDEN}")
}

/// Splits `--api-key=value` where the flag names a credential.
fn credential_in_flag(arg: &str) -> Option<(String, &str)> {
    let (flag, value) = arg.split_once('=')?;
    let name = flag.trim_start_matches('-');
    let holds = arg.starts_with('-') && names_credential(name);
    (holds && !value.is_empty() && !value.starts_with("${")).then(|| (format!("{flag}="), value))
}

/// Text a value of which was hidden when it was shown: the text it stood for, if there is one.
fn unhidden(host: &Host, text: String, known: &[&String]) -> Result<String, RpcError> {
    if !text.contains(HIDDEN) {
        return Ok(text);
    }
    let original = known.iter().find(|known| plain_arg(host, known) == text);
    original.map(|known| (*known).clone()).ok_or_else(|| {
        RpcError::refused(
            "hidden_value",
            format!("Replace {HIDDEN} with the value it stands for."),
        )
    })
}

/// Collects credentials while the references to them are written.
struct Taken<'a> {
    host: &'a Host,
    secrets: BTreeMap<String, String>,
}

impl Taken<'_> {
    /// Takes `value` out and returns what stands in its place.
    fn take(&mut self, wanted: &str, value: &str) -> String {
        let name = secret_slot(wanted);
        let numbered = iter::once(name.clone()).chain((2..).map(|n| format!("{name}-{n}")));
        let mut free = numbered.filter(|name| {
            let taken = self.secrets.get(name);
            taken.is_none_or(|taken| taken == value)
        });
        let name = free.next().unwrap_or(name);
        // Known from here on, so that no error message can repeat it.
        self.host.redactor.register_secret(value);
        self.secrets.insert(name.clone(), value.to_owned());
        secret_reference(&name)
    }

    fn pairs(
        &mut self,
        pairs: Vec<Pair>,
        existing: &BTreeMap<String, String>,
    ) -> Result<BTreeMap<String, String>, RpcError> {
        let mut texts = BTreeMap::new();
        for Pair {
            name,
            value,
            secret,
        } in pairs
        {
            let name = name.trim().to_owned();
            let unusable = |c: char| c.is_control() || c.is_whitespace() || c == '=';
            if name.is_empty() || name.contains(unusable) {
                let why = format!("`{name}` is not a name for a header or variable.");
                return Err(RpcError::refused("invalid_name", why));
            }
            let text = match value.or_else(|| existing.get(&name).cloned()) {
                None if secret == Some(true) => secret_reference(&secret_slot(&name)),
                None => {
                    let why = format!("`{name}` has no value.");
                    return Err(RpcError::refused("missing_value", why));
                }
                Some(value) if value.contains(['\0', '\n', '\r']) => {
                    let why = format!("The value of `{name}` has more than one line.");
                    return Err(RpcError::refused("invalid_value", why));
                }
                Some(value) if refers(&value) => value,
                Some(value) => {
                    let by_format = has_credential_format(self.host, &value);
                    let recognised = || looks_secret(self.host, &name, &value);
                    if by_format || (secret.unwrap_or_else(recognised) && !value.is_empty()) {
                        self.take(&name, value.trim())
                    } else {
                        value
                    }
                }
            };
            if texts.insert(name.clone(), text).is_some() {
                let why = format!("`{name}` is there twice.");
                return Err(RpcError::refused("duplicate_name", why));
            }
        }
        Ok(texts)
    }

    /// Arguments are visible to every program on the machine, but they still do not belong
    /// into a file in plain text.
    fn args(&mut self, args: Vec<String>) -> Vec<String> {
        let mut texts: Vec<String> = Vec::with_capacity(args.len());
        let mut flag: Option<String> = None;
        for (at, arg) in args.into_iter().enumerate() {
            let named = flag.take();
            let name = arg.trim_start_matches('-');
            let is_flag = arg.starts_with('-') && !arg.contains('=');
            if is_flag && names_credential(name) {
                flag = Some(name.to_owned());
            }
            let text = if refers(&arg) {
                arg
            } else if let Some((prefix, value)) = credential_in_flag(&arg) {
                let name = prefix.trim_matches(['-', '=']).to_owned();
                format!("{prefix}{}", self.take(&name, value))
            } else if let Some(name) = named.filter(|_| !arg.starts_with('-') && !arg.is_empty()) {
                self.take(&name, &arg)
            } else if has_credential_format(self.host, &arg) {
                self.take(&format!("argument-{}", at + 1), &arg)
            } else {
                arg
            };
            texts.push(text);
        }
        texts
    }

    /// Credentials in the query of an address.
    fn url(&mut self, url: &str) -> String {
        let Some((address, query)) = url.split_once('?') else {
            return url.to_owned();
        };
        let mut parts = Vec::new();
        for part in query.split('&') {
            let taken = part
                .split_once('=')
                .filter(|(name, value)| !refers(value) && looks_secret(self.host, name, value));
            parts.push(match taken {
                Some((name, value)) => format!("{name}={}", self.take(name, value)),
                None => part.to_owned(),
            });
        }
        format!("{address}?{}", parts.join("&"))
    }
}

fn refers(text: &str) -> bool {
    !names_in(text).is_empty()
}

/// The names of the credentials `text` refers to.
pub(crate) fn names_in(text: &str) -> Vec<String> {
    secret_names(&McpTransportConfig::Stdio {
        command: String::new(),
        args: vec![text.to_owned()],
        env: BTreeMap::new(),
    })
}

/// The name a value without one goes by in the credential store.
pub(crate) fn secret_slot(name: &str) -> String {
    let allowed = |c: char| c.is_ascii_alphanumeric() || "_.-".contains(c);
    let mut slot = name.replace(|c| !allowed(c), "_");
    // Leaves room for a number behind it.
    slot.truncate(MAX_NAME_CHARS - 4);
    if slot.is_empty() {
        "value".clone_into(&mut slot);
    }
    slot
}

pub(crate) fn is_server_name(name: &str) -> bool {
    let allowed = |c: char| c.is_ascii_alphanumeric() || " ._-".contains(c);
    (1..=MAX_NAME_CHARS).contains(&name.len()) && name.chars().all(allowed) && name.trim() == name
}

/// Checks a draft and separates its credentials. `existing` is the server it changes, whose
/// values stay where the draft has none; `values` are given for names the draft refers to.
pub(crate) fn prepare(
    host: &Host,
    draft: Draft,
    existing: Option<&McpServerConfig>,
    values: &BTreeMap<String, String>,
) -> Result<Prepared, RpcError> {
    let name = draft.name.trim().to_owned();
    if !is_server_name(&name) {
        let why = "A server name consists of up to 64 letters, digits, spaces, `.`, `-` and `_`.";
        return Err(RpcError::refused("invalid_name", why));
    }
    let mut taken = Taken {
        host,
        secrets: BTreeMap::new(),
    };
    let none = BTreeMap::new();
    let transport = match draft.transport {
        DraftTransport::Stdio { command, args, env } => {
            let (known, known_env) = match existing.map(|server| &server.transport) {
                Some(McpTransportConfig::Stdio { command, args, env }) => {
                    (iter::once(command).chain(args).collect(), env)
                }
                _ => (Vec::new(), &none),
            };
            let command = unhidden(host, command.trim().to_owned(), &known)?;
            if command.is_empty() || command.contains('\0') {
                return Err(RpcError::refused("missing_command", "Enter a command."));
            }
            let args = args.into_iter().map(|arg| unhidden(host, arg, &known));
            let args: Vec<String> = args.collect::<Result<_, _>>()?;
            // First: a name an argument refers to must not be given to another value.
            let env = taken.pairs(env, known_env)?;
            McpTransportConfig::Stdio {
                command,
                args: taken.args(args),
                env,
            }
        }
        DraftTransport::Http {
            url,
            headers,
            allow_insecure_http,
            oauth,
        } => {
            let (known, known_headers) = match existing.map(|server| &server.transport) {
                Some(McpTransportConfig::StreamableHttp { url, headers, .. }) => {
                    (vec![url], headers)
                }
                _ => (Vec::new(), &none),
            };
            let url = unhidden(host, url.trim().to_owned(), &known)?;
            check_address(&url)?;
            let headers = taken.pairs(headers, known_headers)?;
            McpTransportConfig::StreamableHttp {
                url: taken.url(&url),
                headers,
                allow_insecure_http,
                oauth: oauth.map(oauth_config).transpose()?,
            }
        }
    };
    let mut secrets = taken.secrets;
    let known = existing.map(|server| secret_names(&server.transport));
    let known = known.unwrap_or_default();
    let (mut kept, mut missing) = (Vec::new(), Vec::new());
    for name in secret_names(&transport) {
        if secrets.contains_key(&name) {
            continue;
        }
        match values.get(&name).map(|value| value.trim()) {
            Some(value) if !value.is_empty() => {
                host.redactor.register_secret(value);
                secrets.insert(name, value.to_owned());
            }
            _ if known.contains(&name) => kept.push(name),
            _ => missing.push(name),
        }
    }
    check_destination(existing, &transport, &kept)?;
    let config = McpServerConfig {
        enabled: draft.enabled,
        description: draft.description.trim().to_owned(),
        read_only: draft.read_only,
        transport,
    };
    Ok(Prepared {
        warnings: warnings(&config),
        name,
        config,
        secrets,
        kept,
        missing,
    })
}

fn check_address(url: &str) -> Result<(), RpcError> {
    let refused = |why: &str| Err(RpcError::refused("invalid_address", why));
    let Some(parsed) = parsed(url) else {
        return refused("The address must start with http:// or https://.");
    };
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return refused("Enter the sign-in as an Authorization header, not in the address.");
    }
    Ok(())
}

/// The address with something harmless where it refers to a credential.
fn parsed(url: &str) -> Option<Url> {
    let filled = names_in(url).iter().fold(url.to_owned(), |url, name| {
        url.replace(&secret_reference(name), "x")
    });
    let parsed = Url::parse(&filled).ok()?;
    (matches!(parsed.scheme(), "http" | "https") && parsed.has_host()).then_some(parsed)
}

/// A stored credential was given for one address. Sent to another without being asked for
/// again, a slip in the address would hand it to a stranger.
fn check_destination(
    existing: Option<&McpServerConfig>,
    transport: &McpTransportConfig,
    kept: &[String],
) -> Result<(), RpcError> {
    let origin = |transport: &McpTransportConfig| match transport {
        McpTransportConfig::StreamableHttp { url, .. } => parsed(url).map(|url| url.origin()),
        McpTransportConfig::Stdio { .. } => None,
    };
    let Some(existing) = existing.filter(|_| !kept.is_empty()) else {
        return Ok(());
    };
    if origin(&existing.transport) == origin(transport) {
        return Ok(());
    }
    let names = kept.join(", ");
    let why = format!("The address changed. Enter the value of {names} again to send it there.");
    Err(RpcError::refused("address_changed", why).with("names", json!(kept)))
}

fn oauth_config(draft: DraftOAuth) -> Result<OAuthConfig, RpcError> {
    let some = |text: Option<String>| {
        let text = text.map(|text| text.trim().to_owned());
        text.filter(|text| !text.is_empty())
    };
    let client_id = draft.client_id.trim().to_owned();
    if client_id.is_empty() {
        let why = "Enter the client ID your identity provider registered for this program.";
        return Err(RpcError::refused("missing_client_id", why));
    }
    let scopes = draft.scopes.iter().map(|scope| scope.trim().to_owned());
    Ok(OAuthConfig {
        client_id,
        scopes: scopes.filter(|scope| !scope.is_empty()).collect(),
        authorization_url: some(draft.authorization_url),
        token_url: some(draft.token_url),
        redirect_port: draft.redirect_port,
        // An empty one leaves the parameter out, which some providers need.
        resource: draft.resource.map(|resource| resource.trim().to_owned()),
    })
}

fn warnings(config: &McpServerConfig) -> Vec<String> {
    let mut warnings = Vec::new();
    match &config.transport {
        McpTransportConfig::Stdio { command, args, .. } => {
            if resolved(command).is_none() {
                warnings.push(format!("`{command}` was not found on this machine."));
            }
            if args.iter().any(|arg| refers(arg)) {
                warnings.push(
                    "A credential in an argument can be read by other programs on this machine \
                     while the server runs. Prefer a variable if the server knows one."
                        .to_owned(),
                );
            }
        }
        McpTransportConfig::StreamableHttp {
            url,
            headers,
            allow_insecure_http,
            oauth,
        } => {
            let exposed = parsed(url).is_some_and(|url| is_exposed(&url));
            if exposed && oauth.is_some() {
                warnings.push("Signing in needs an https:// address.".to_owned());
            } else if exposed && !headers.is_empty() && !allow_insecure_http {
                warnings.push(
                    "The address is not encrypted, so the headers are not sent there. Use \
                     https://, or allow unencrypted HTTP if you trust the network."
                        .to_owned(),
                );
            } else if exposed {
                warnings.push("What is sent to this address is not encrypted.".to_owned());
            }
        }
    }
    if config.read_only {
        warnings.push(
            "Tools of this server run without asking, unless a tool says that it writes."
                .to_owned(),
        );
    }
    warnings
}

/// The file a command starts, as far as that can be told without starting it.
fn resolved(command: &str) -> Option<PathBuf> {
    let named = PathBuf::from(command);
    let suffixes: &[&str] = if cfg!(windows) {
        &["", ".exe", ".cmd", ".bat"]
    } else {
        &[""]
    };
    let with_suffix = |base: PathBuf| {
        suffixes.iter().find_map(|suffix| {
            let mut file = base.clone().into_os_string();
            file.push(suffix);
            Some(PathBuf::from(file)).filter(|file| file.is_file())
        })
    };
    if named.components().count() > 1 || named.is_absolute() {
        return with_suffix(named);
    }
    let path = env::var_os("PATH")?;
    env::split_paths(&path)
        .filter(|dir| dir.is_absolute())
        .find_map(|dir| with_suffix(dir.join(command)))
}

/// Everything that happens when a local server is started, complete, for the user to confirm.
/// A credential is named, not shown. `None` for a remote server.
pub(crate) fn launch(config: &McpServerConfig) -> Option<Value> {
    let McpTransportConfig::Stdio { command, args, env } = &config.transport else {
        return None;
    };
    Some(json!({ "command": command, "args": args, "env": env }))
}

/// The file behind the command of a launch.
pub(crate) fn program(config: &McpServerConfig) -> Option<String> {
    let McpTransportConfig::Stdio { command, .. } = &config.transport else {
        return None;
    };
    Some(resolved(command)?.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credentials_are_recognised_by_the_name_of_what_holds_them() {
        for name in [
            "API_KEY",
            "githubToken",
            "x-api-key",
            "Authorization",
            "DB_PASSWORD",
            "GITHUB_PAT",
        ] {
            assert!(names_credential(name), "{name}");
        }
        for name in [
            "PATH",
            "AUTH_TYPE",
            "KEY_FILE",
            "MODE",
            "client-id",
            "TOKEN_URL",
            "pattern",
        ] {
            assert!(!names_credential(name), "{name}");
        }
    }

    #[test]
    fn server_names_are_plain() {
        for name in ["docs", "My docs 2", "io.github.x-y_z"] {
            assert!(is_server_name(name), "{name}");
        }
        for name in ["", " docs", "a:b", "a/b", "a\nb", &"x".repeat(65)] {
            assert!(!is_server_name(name), "{name}");
        }
    }
}
