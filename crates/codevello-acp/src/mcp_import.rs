//! MCP servers from the configuration of another program: the `mcpServers` most of them write,
//! and the `servers` of VS Code. Reading one changes nothing.

use crate::mcp_draft::{is_server_name, secret_slot, Draft, DraftOAuth, DraftTransport, Pair};
use crate::rpc::RpcError;
use codevello_mcp::secret_reference;
use serde_json::{Map, Value};
use std::collections::BTreeMap;

const MAX_SERVERS: usize = 100;
/// Settings of other programs that let tools run without asking.
const APPROVALS: [&str; 5] = [
    "alwaysAllow",
    "autoApprove",
    "trust",
    "autoApproval",
    "disabledTools",
];
const UNDERSTOOD: [&str; 14] = [
    "type",
    "transport",
    "command",
    "args",
    "env",
    "url",
    "serverUrl",
    "httpUrl",
    "headers",
    "disabled",
    "enabled",
    "description",
    "oauth",
    "name",
];

/// A server found in a pasted configuration.
pub(crate) struct Found {
    /// The name it has there.
    pub original: String,
    /// What it would be here, or why it cannot be used.
    pub draft: Result<Draft, String>,
    /// What is different from the original, for the user.
    pub notes: Vec<String>,
    /// What the original asks its user for, by the name of the credential here.
    pub prompts: BTreeMap<String, String>,
}

/// Finds the servers in `text`. The error never repeats any of it.
pub(crate) fn read(text: &str) -> Result<Vec<Found>, RpcError> {
    let refused = |why: &str| RpcError::refused("invalid_json", why);
    let plain = without_comments(text);
    let trimmed = plain.trim();
    // Documentation often shows only the inner part, `"name": { … }`.
    let wrapped = trimmed.starts_with('"').then(|| format!("{{{trimmed}}}"));
    let config: Value =
        serde_json::from_str(wrapped.as_deref().unwrap_or(trimmed)).map_err(|error| {
            let (line, column) = (error.line(), error.column());
            refused(&format!(
                "This is not valid JSON; see line {line}, column {column}."
            ))
            .with("line", line.into())
            .with("column", column.into())
        })?;
    let no_servers = || {
        refused(
            "There are no MCP servers in it. Expected is an object with `mcpServers` or `servers`.",
        )
    };
    let root = config.as_object().ok_or_else(no_servers)?;
    let root = match root.get("mcp").and_then(Value::as_object) {
        Some(inner) if inner.contains_key("servers") => inner,
        _ => root,
    };
    let named = ["mcpServers", "servers"]
        .iter()
        .find_map(|key| root.get(*key));
    let servers = match named {
        Some(servers) => servers.as_object().ok_or_else(no_servers)?,
        None => root,
    };
    let is_server = |server: &Value| {
        ["command", "url", "serverUrl", "httpUrl"]
            .iter()
            .any(|key| server.get(*key).is_some())
    };
    if servers.is_empty() || (named.is_none() && !servers.values().all(is_server)) {
        return Err(no_servers());
    }
    if servers.len() > MAX_SERVERS {
        return Err(refused("These are more than 100 servers."));
    }
    let inputs = inputs(root);
    Ok(servers
        .iter()
        .map(|(name, server)| found(name, server, &inputs))
        .collect())
}

/// What VS Code asks for when it starts a server, by id.
fn inputs(root: &Map<String, Value>) -> BTreeMap<String, String> {
    let inputs = root.get("inputs").and_then(Value::as_array);
    let inputs = inputs.into_iter().flatten().filter_map(|input| {
        let id = input.get("id")?.as_str()?;
        let text = input.get("description").and_then(Value::as_str);
        Some((id.to_owned(), text.unwrap_or(id).to_owned()))
    });
    inputs.collect()
}

fn found(original: &str, server: &Value, inputs: &BTreeMap<String, String>) -> Found {
    let mut reading = Reading {
        inputs,
        notes: Vec::new(),
        prompts: BTreeMap::new(),
    };
    let draft = reading.draft(original, server);
    Found {
        original: original.to_owned(),
        draft,
        notes: reading.notes,
        prompts: reading.prompts,
    }
}

struct Reading<'a> {
    inputs: &'a BTreeMap<String, String>,
    notes: Vec<String>,
    prompts: BTreeMap<String, String>,
}

impl Reading<'_> {
    fn draft(&mut self, original: &str, server: &Value) -> Result<Draft, String> {
        let server = server.as_object().ok_or("This entry is not an object.")?;
        let text = |key: &str| server.get(key).and_then(Value::as_str);
        let kind = text("type")
            .or_else(|| text("transport"))
            .unwrap_or_default();
        let kind = kind.to_ascii_lowercase().replace(['-', '_'], "");
        let url = ["url", "serverUrl", "httpUrl"]
            .iter()
            .find_map(|key| text(key));
        let is_sse = kind == "sse"
            || (kind.is_empty()
                && url.is_some_and(|url| url.trim_end_matches('/').ends_with("/sse")));
        if is_sse {
            return Err(
                "It uses the SSE transport, which MCP has retired. Ask its provider for the \
                 address of the Streamable HTTP transport."
                    .to_owned(),
            );
        }
        let transport = if let Some(command) = text("command") {
            DraftTransport::Stdio {
                command: self.expanded(command),
                args: self.args(server.get("args"))?,
                env: self.pairs(server.get("env"))?,
            }
        } else if let Some(url) = url {
            DraftTransport::Http {
                url: self.expanded(url),
                headers: self.pairs(server.get("headers"))?,
                allow_insecure_http: false,
                oauth: server.get("oauth").and_then(oauth),
            }
        } else {
            return Err("It has neither a command nor an address.".to_owned());
        };
        self.leftovers(server);
        let off = server.get("disabled").and_then(Value::as_bool) == Some(true)
            || server.get("enabled").and_then(Value::as_bool) == Some(false);
        Ok(Draft {
            name: self.name(original),
            description: text("description").unwrap_or_default().to_owned(),
            enabled: !off,
            read_only: false,
            transport,
        })
    }

    fn name(&mut self, original: &str) -> String {
        if is_server_name(original) {
            return original.to_owned();
        }
        let allowed = |c: char| c.is_ascii_alphanumeric() || " ._-".contains(c);
        let name: String = original
            .chars()
            .map(|c| if allowed(c) { c } else { '-' })
            .take(64)
            .collect();
        let name = name.trim_matches([' ', '-']).to_owned();
        let name = if name.is_empty() {
            "server".to_owned()
        } else {
            name
        };
        self.notes.push(format!("It is called `{name}` here."));
        name
    }

    fn leftovers(&mut self, server: &Map<String, Value>) {
        if APPROVALS.iter().any(|key| server.contains_key(*key)) {
            self.notes.push(
                "Its approvals are not taken over: a tool that writes asks before it runs."
                    .to_owned(),
            );
        }
        let secret = |oauth: &Value| oauth.get("clientSecret").is_some();
        if server.get("oauth").is_some_and(secret) {
            self.notes.push(
                "Its client secret is not taken over: signing in works without one.".to_owned(),
            );
        }
        let ignored = server.keys().map(String::as_str);
        let ignored: Vec<String> = ignored
            .filter(|key| !UNDERSTOOD.contains(key) && !APPROVALS.contains(key))
            .map(|key| format!("`{key}`"))
            .collect();
        if !ignored.is_empty() {
            self.notes
                .push(format!("Not taken over: {}.", ignored.join(", ")));
        }
    }

    fn args(&mut self, args: Option<&Value>) -> Result<Vec<String>, String> {
        let args = match args {
            None | Some(Value::Null) => return Ok(Vec::new()),
            Some(args) => args.as_array().ok_or("`args` is not a list.")?,
        };
        let args = args.iter().map(|arg| {
            let arg = scalar(arg).ok_or("`args` holds something that is not text.")?;
            Ok(self.expanded(&arg))
        });
        args.collect()
    }

    fn pairs(&mut self, pairs: Option<&Value>) -> Result<Vec<Pair>, String> {
        let pairs = match pairs {
            None | Some(Value::Null) => return Ok(Vec::new()),
            Some(pairs) => pairs
                .as_object()
                .ok_or("`env` or `headers` is not an object.")?,
        };
        let mut read = Vec::new();
        for (name, value) in pairs {
            let Some(value) = scalar(value) else { continue };
            let is_missing = is_placeholder(&value);
            if is_missing {
                let slot = secret_slot(name);
                self.prompts.insert(slot, format!("Value of {name}"));
            }
            read.push(Pair {
                name: name.clone(),
                value: (!is_missing).then(|| self.expanded(&value)),
                secret: is_missing.then_some(true),
            });
        }
        Ok(read)
    }

    /// `text` with the variables of other programs in the form used here. What would come from
    /// their environment or a question to the user is to be entered once and then kept.
    fn expanded(&mut self, text: &str) -> String {
        let mut expanded = String::new();
        let mut rest = text;
        while let Some(start) = rest.find("${") {
            let (before, variable) = rest.split_at(start);
            expanded.push_str(before);
            let Some(end) = variable.find('}') else {
                rest = variable;
                break;
            };
            expanded.push_str(&self.variable(&variable[2..end]));
            rest = &variable[end + 1..];
        }
        expanded + rest
    }

    fn variable(&mut self, name: &str) -> String {
        if ["workspaceFolder", "workspaceRoot", "workspace"].contains(&name) {
            return "${workspace}".to_owned();
        }
        let (id, prompt) = if let Some(id) = name.strip_prefix("input:") {
            (
                id,
                self.inputs
                    .get(id)
                    .cloned()
                    .unwrap_or_else(|| id.to_owned()),
            )
        } else {
            let id = name.strip_prefix("env:").unwrap_or(name);
            let (id, default) = match id.split_once(":-") {
                Some((id, default)) => (id, Some(default)),
                None => (id, None),
            };
            if let Some(default) = default {
                return default.to_owned();
            }
            let is_variable =
                !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
            // `${userHome}` and the like: nothing this program knows.
            if !is_variable || (id == name && id.contains(|c: char| c.is_ascii_lowercase())) {
                self.notes
                    .push(format!("`${{{name}}}` is not known here; replace it."));
                return format!("${{{name}}}");
            }
            (id, format!("Value of the environment variable {id}"))
        };
        let slot = secret_slot(id);
        self.prompts.insert(slot.clone(), prompt);
        secret_reference(&slot)
    }
}

fn scalar(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(_) | Value::Bool(_) => Some(value.to_string()),
        _ => None,
    }
}

fn oauth(oauth: &Value) -> Option<DraftOAuth> {
    let client_id = oauth.get("clientId")?.as_str()?.to_owned();
    let scopes = oauth.get("scopes").and_then(Value::as_array);
    let scopes = scopes.into_iter().flatten().filter_map(Value::as_str);
    Some(DraftOAuth {
        client_id,
        scopes: scopes.map(str::to_owned).collect(),
        ..DraftOAuth::default()
    })
}

/// `<your key>`, `YOUR_API_KEY` and the like, which documentation puts where a value belongs.
fn is_placeholder(value: &str) -> bool {
    let value = value.trim();
    let value = value.strip_prefix("Bearer ").unwrap_or(value).trim();
    let lower = value.to_ascii_lowercase();
    (value.starts_with('<') && value.ends_with('>'))
        || (value.starts_with('[') && value.ends_with(']'))
        || lower.starts_with("your_")
        || lower.starts_with("your-")
        || lower.starts_with("your ")
        || (value.len() > 2 && value.chars().all(|c| "xX*.…".contains(c)))
}

/// `text` without the comments and trailing commas VS Code allows in its files.
fn without_comments(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut in_text = false;
    while let Some(c) = chars.next() {
        if in_text {
            plain.push(c);
            match c {
                '\\' => plain.extend(chars.next()),
                '"' => in_text = false,
                _ => {}
            }
            continue;
        }
        match (c, chars.peek()) {
            ('/', Some('/')) => while chars.next_if(|c| *c != '\n').is_some() {},
            ('/', Some('*')) => {
                chars.next();
                let mut last = ' ';
                for c in chars.by_ref() {
                    // Kept, so that an error names the right line.
                    if c == '\n' {
                        plain.push(c);
                    }
                    if last == '*' && c == '/' {
                        break;
                    }
                    last = c;
                }
            }
            ('}' | ']', _) => {
                let end = plain.trim_end().len();
                if plain[..end].ends_with(',') {
                    plain.replace_range(end - 1..end, "");
                }
                plain.push(c);
            }
            _ => {
                in_text = c == '"';
                plain.push(c);
            }
        }
    }
    plain
}

#[cfg(test)]
mod tests {
    use super::*;

    fn only(text: &str) -> Found {
        let mut found = read(text).unwrap();
        assert_eq!(found.len(), 1);
        found.remove(0)
    }

    #[test]
    fn servers_are_found_in_every_usual_form() {
        let server = r#""docs": { "command": "docs", "args": ["--port", 80] }"#;
        let forms = [
            format!(r#"{{ "mcpServers": {{ {server} }} }}"#),
            format!(r#"{{ "servers": {{ {server} }}, "inputs": [] }}"#),
            format!(r#"{{ "mcp": {{ "servers": {{ {server} }} }} }}"#),
            format!("{{ {server} }}"),
            server.to_owned(),
            format!("// mine\n{{ \"servers\": {{ /* a\nb */ {server}, }}, }}"),
        ];
        for form in forms {
            let found = only(&form);
            let draft = found.draft.unwrap();
            let DraftTransport::Stdio { command, args, .. } = draft.transport else {
                panic!("expected a local server");
            };
            assert_eq!((draft.name.as_str(), command.as_str()), ("docs", "docs"));
            assert_eq!(args, ["--port", "80"], "{form}");
        }
    }

    #[test]
    fn an_error_names_the_place_and_repeats_nothing() {
        let error = read("{\n \"mcpServers\": { \"a\": \"s3cret-value\" oops")
            .err()
            .unwrap();
        assert!(error.message.contains("line 2"), "{}", error.message);
        assert!(!error.message.contains("s3cret"));
        for text in [
            "[]",
            "7",
            "{}",
            r#"{"a": 1}"#,
            r#"{"mcpServers": []}"#,
            r#"{"servers": {}}"#,
        ] {
            assert!(read(text).is_err(), "{text}");
        }
    }

    #[test]
    fn questions_and_variables_become_values_to_enter() {
        let found = only(
            r#"{ "inputs": [{ "id": "gh", "type": "promptString", "description": "GitHub token" }],
                "servers": { "io/gh": {
                    "type": "stdio", "command": "gh", "cwd": "/x", "alwaysAllow": ["a"],
                    "args": ["${workspaceFolder}/a", "${MODE:-fast}", "${userHome}"],
                    "env": { "A": "${input:gh}", "B": "${env:B_TOKEN}", "C": "<your key>",
                             "D": "plain", "E": null } } } }"#,
        );
        let draft = found.draft.unwrap();
        assert_eq!(draft.name, "io-gh");
        let DraftTransport::Stdio { args, env, .. } = draft.transport else {
            panic!("expected a local server");
        };
        assert_eq!(args, ["${workspace}/a", "fast", "${userHome}"]);
        let env: Vec<_> = env
            .iter()
            .map(|pair| (pair.name.as_str(), pair.value.as_deref(), pair.secret))
            .collect();
        assert_eq!(
            env,
            [
                ("A", Some("${secret:gh}"), None),
                ("B", Some("${secret:B_TOKEN}"), None),
                ("C", None, Some(true)),
                ("D", Some("plain"), None),
            ]
        );
        let prompts: Vec<&str> = found.prompts.keys().map(String::as_str).collect();
        assert_eq!(prompts, ["B_TOKEN", "C", "gh"]);
        assert_eq!(found.prompts["gh"], "GitHub token");
        let notes = found.notes.join("\n");
        for expected in ["io-gh", "approvals", "`cwd`", "userHome"] {
            assert!(notes.contains(expected), "{notes}");
        }
    }

    #[test]
    fn what_cannot_be_used_is_named_with_the_reason() {
        let found = read(
            r#"{ "mcpServers": {
                "old": { "type": "sse", "url": "https://mcp.example.com/sse" },
                "old2": { "url": "https://mcp.example.com/sse/" },
                "empty": {},
                "new": { "type": "streamable-http", "url": "https://mcp.example.com/mcp",
                         "disabled": true, "oauth": { "clientId": "c", "clientSecret": "s" } } } }"#,
        )
        .unwrap();
        for server in &found {
            assert_eq!(
                server.draft.is_ok(),
                server.original == "new",
                "{}",
                server.original
            );
        }
        let new = found
            .iter()
            .find(|server| server.original == "new")
            .unwrap();
        assert!(!new.draft.as_ref().unwrap().enabled);
        assert!(new.notes.iter().any(|note| note.contains("client secret")));
    }
}
