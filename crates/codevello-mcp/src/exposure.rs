//! Makes the tools a server offers acceptable to every model provider.
//!
//! Providers reject a whole request when one tool in it has an invalid name or
//! schema, so a single odd tool would otherwise block every turn.

use crate::protocol::McpToolInfo;
use serde_json::json;
use sha2::{Digest, Sha256};

/// The strictest provider accepts names of `[A-Za-z0-9_-]{1,64}`.
const MAX_NAME_LEN: usize = 64;
/// `_` and eight hexadecimal digits, which end a shortened name.
const HASH_SUFFIX_LEN: usize = 9;
/// Stays below 1024, a common limit, with the server's name the agent puts in front.
const MAX_DESCRIPTION_CHARS: usize = 900;

/// The name the model sees: `mcp__<server>__<tool>`.
///
/// Different tools can end up with the same name; the caller has to check.
pub fn exposed_name(server: &str, tool: &str) -> String {
    let mut name = format!("{}{}", full_prefix(server), sanitized(tool));
    if name.len() > MAX_NAME_LEN {
        // Hashed rather than numbered: the name must not depend on the order of the tools.
        let digest = Sha256::digest(format!("{server}\0{tool}"));
        let hash = u32::from_be_bytes([digest[0], digest[1], digest[2], digest[3]]);
        let suffix = format!("_{hash:08x}");
        name.truncate(MAX_NAME_LEN - HASH_SUFFIX_LEN);
        name.push_str(&suffix);
    }
    name
}

/// What the exposed names of all tools of `server` start with.
pub fn exposed_prefix(server: &str) -> String {
    let mut prefix = full_prefix(server);
    prefix.truncate(MAX_NAME_LEN - HASH_SUFFIX_LEN);
    prefix
}

fn full_prefix(server: &str) -> String {
    format!("mcp__{}__", sanitized(server))
}

fn sanitized(part: &str) -> String {
    let allowed = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-');
    part.replace(|c| !allowed(c), "_")
}

/// The tool with a bounded description and a schema providers accept, or
/// `None` when its schema does not describe an object.
pub fn presentable(mut tool: McpToolInfo) -> Option<McpToolInfo> {
    let schema = tool.input_schema.as_object_mut()?;
    // Both keys are optional in JSON Schema, but some providers insist on them.
    let kind = schema.entry("type").or_insert_with(|| json!("object"));
    if *kind != "object" {
        return None;
    }
    schema.entry("properties").or_insert_with(|| json!({}));

    if let Some(description) = &mut tool.description {
        if let Some((end, _)) = description.char_indices().nth(MAX_DESCRIPTION_CHARS) {
            description.truncate(end);
            description.push('…');
        }
    }
    Some(tool)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exposed_names_fit_every_provider() {
        let long = "x".repeat(80);
        // (server, tool, exposed name; None = shortened)
        let cases = [
            ("docs", "search", Some("mcp__docs__search")),
            ("my docs", "files.read", Some("mcp__my_docs__files_read")),
            ("docs", "größe", Some("mcp__docs__gr__e")),
            ("docs", long.as_str(), None),
            (long.as_str(), "search", None),
        ];
        for (server, tool, expected) in cases {
            let name = exposed_name(server, tool);
            match expected {
                Some(expected) => assert_eq!(name, expected),
                None => assert_eq!(name.len(), MAX_NAME_LEN, "{name}"),
            }
            assert_eq!(sanitized(&name), name);
            assert!(name.starts_with(&exposed_prefix(server)), "{name}");
        }
    }

    #[test]
    fn shortened_names_stay_distinct_and_stable() {
        let long = "x".repeat(80);
        let first = exposed_name("docs", &format!("{long}1"));

        assert_ne!(first, exposed_name("docs", &format!("{long}2")));
        assert_eq!(first, exposed_name("docs", &format!("{long}1")));
    }

    #[test]
    fn only_object_schemas_are_presentable() {
        let full = json!({ "type": "object", "properties": { "q": {} }, "required": ["q"] });
        // (input schema, schema sent to the provider)
        let cases = [
            (
                json!({}),
                Some(json!({ "type": "object", "properties": {} })),
            ),
            (full.clone(), Some(full)),
            (json!({ "type": "string" }), None),
            (json!(null), None),
            (json!([]), None),
            (json!("object"), None),
        ];
        for (schema, expected) in cases {
            let tool = json!({ "name": "t", "inputSchema": schema });
            let tool = presentable(serde_json::from_value(tool).unwrap());
            assert_eq!(tool.map(|tool| tool.input_schema), expected, "{schema}");
        }
    }

    #[test]
    fn long_descriptions_are_cut_at_a_character_boundary() {
        let tool = json!({ "name": "t", "description": "ü".repeat(MAX_DESCRIPTION_CHARS + 1) });
        let tool = presentable(serde_json::from_value(tool).unwrap()).unwrap();

        let description = tool.description.unwrap();
        assert_eq!(description.chars().count(), MAX_DESCRIPTION_CHARS + 1);
        assert!(description.ends_with("ü…"));
    }
}
