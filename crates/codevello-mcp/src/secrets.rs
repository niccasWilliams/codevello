//! Credentials of MCP servers, kept in the credential store and named in the configuration.
//!
//! `${secret:NAME}` in a header, a variable, an argument or the address stands for a value the
//! credential store holds for this server. The entry always carries the server's name: a
//! configuration somebody pasted cannot refer to the key of a model or of another server.

use crate::transport::McpError;
use codevello_auth::SecretStore;
use codevello_core::McpTransportConfig;
use regex::{Captures, Regex};
use std::collections::BTreeMap;
use std::sync::LazyLock;

const MAX_NAME_CHARS: usize = 64;

static REFERENCE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\$\{secret:([A-Za-z0-9_.-]{1,64})\}").expect("the pattern is valid")
});

/// Whether `${secret:name}` is a reference. No colon, so that no two servers share an entry.
pub fn is_secret_name(name: &str) -> bool {
    let allowed = |c: char| c.is_ascii_alphanumeric() || "_.-".contains(c);
    (1..=MAX_NAME_CHARS).contains(&name.len()) && name.chars().all(allowed)
}

/// What the configuration says in place of the value `name`.
pub fn secret_reference(name: &str) -> String {
    format!("${{secret:{name}}}")
}

/// The entry of the credential store that holds the value `name` of `server`.
pub fn secret_account(server: &str, name: &str) -> String {
    format!("mcp-secret:{server}:{name}")
}

/// The names a server's configuration refers to, each once.
pub fn secret_names(transport: &McpTransportConfig) -> Vec<String> {
    let mut names = Vec::new();
    let mut collect = |text: &str| {
        let found = REFERENCE
            .captures_iter(text)
            .map(|found| found[1].to_owned());
        names.extend(found);
        Ok(text.to_owned())
    };
    // Nothing fails here: the text is only looked at.
    let _ = each_text(transport, &mut collect);
    names.sort_unstable();
    names.dedup();
    names
}

/// The configuration with the stored values in place of the references to them.
pub fn with_secrets(
    server: &str,
    transport: &McpTransportConfig,
    store: &dyn SecretStore,
) -> Result<McpTransportConfig, McpError> {
    let mut values = BTreeMap::new();
    for name in secret_names(transport) {
        let stored = store.get_secret(&secret_account(server, &name));
        let stored = stored.map_err(|error| McpError::Transport(error.to_string()))?;
        let value = stored.ok_or_else(|| McpError::MissingSecret(format!("`{name}`")))?;
        values.insert(name, value);
    }
    each_text(transport, &mut |text: &str| {
        let filled = REFERENCE.replace_all(text, |found: &Captures| {
            values.get(&found[1]).cloned().unwrap_or_default()
        });
        Ok(filled.into_owned())
    })
}

/// Applies `change` to every text of the configuration that may hold a reference.
fn each_text(
    transport: &McpTransportConfig,
    change: &mut dyn FnMut(&str) -> Result<String, McpError>,
) -> Result<McpTransportConfig, McpError> {
    let mut changed = transport.clone();
    let mut in_place = |text: &mut String| {
        *text = change(text)?;
        Ok::<_, McpError>(())
    };
    match &mut changed {
        McpTransportConfig::Stdio { args, env, .. } => {
            args.iter_mut().try_for_each(&mut in_place)?;
            env.values_mut().try_for_each(&mut in_place)?;
        }
        McpTransportConfig::StreamableHttp { url, headers, .. } => {
            in_place(url)?;
            headers.values_mut().try_for_each(&mut in_place)?;
        }
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use codevello_auth::MemorySecretStore;

    fn transport(config: &str) -> McpTransportConfig {
        toml::from_str(config).unwrap()
    }

    #[test]
    fn references_are_filled_from_the_entries_of_this_server_only() {
        let store = MemorySecretStore::default();
        let entries = [
            ("mcp-secret:docs:token", "docs-token"),
            ("mcp-secret:docs:key", "docs-key"),
            ("mcp-secret:other:foreign", "foreign"),
            ("profile:team", "model-key"),
        ];
        for (account, value) in entries {
            store.set_secret(account, value).unwrap();
        }
        let local = transport(
            "type = \"stdio\"\ncommand = \"docs\"\nargs = [\"--key=${secret:key}\"]\n\
             env = { TOKEN = \"${secret:token}\", MODE = \"${workspace}\" }",
        );
        assert_eq!(secret_names(&local), ["key", "token"]);
        let filled = with_secrets("docs", &local, &store).unwrap();
        let McpTransportConfig::Stdio { args, env, .. } = filled else {
            panic!("the kind of server changed");
        };
        assert_eq!(args, ["--key=docs-key"]);
        assert_eq!(
            (env["TOKEN"].as_str(), env["MODE"].as_str()),
            ("docs-token", "${workspace}")
        );

        for reference in ["foreign", "missing"] {
            let remote = transport(&format!(
                "type = \"streamable_http\"\nurl = \"https://mcp.example.com\"\n\
                 headers = {{ Authorization = \"Bearer ${{secret:{reference}}}\" }}"
            ));
            let error = with_secrets("docs", &remote, &store).unwrap_err();
            assert!(matches!(error, McpError::MissingSecret(name) if name.contains(reference)));
        }
        // Neither names an entry elsewhere.
        for name in ["", "profile:team", "../x", "a b"] {
            assert!(!is_secret_name(name), "{name}");
            let odd = secret_reference(name);
            let odd = transport(&format!(
                "type = \"stdio\"\ncommand = \"x\"\nargs = ['{odd}']"
            ));
            assert!(secret_names(&odd).is_empty(), "{name}");
        }
    }
}
