//! Parts of a request repeated as HTTP headers, so that gateways can route it unread.
//!
//! See "Request Metadata" of the Streamable HTTP transport in the MCP specification 2026-07-28.

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde_json::Value;

const ANNOTATION: &str = "x-mcp-header";
const PARAM_PREFIX: &str = "mcp-param-";
const ENCODED: (&str, &str) = ("=?base64?", "?=");

/// An argument the server wants repeated, by its place in the arguments.
#[derive(Debug, PartialEq, Eq)]
struct Mirrored {
    header: String,
    path: Vec<String>,
}

/// Why a tool with this input schema must not be offered, if so.
pub fn defect(schema: &Value) -> Option<&'static str> {
    mirrored(schema).err()
}

/// The headers for calling a tool with this input schema. Arguments that are missing or null
/// have none.
pub fn for_arguments(schema: &Value, arguments: &Value) -> Vec<(String, String)> {
    let header = |parameter: Mirrored| {
        let mut value = arguments;
        for key in &parameter.path {
            value = value.get(key)?;
        }
        let text = match value {
            Value::String(text) => text.clone(),
            Value::Bool(_) | Value::Number(_) => value.to_string(),
            _ => return None,
        };
        Some((parameter.header, encoded(&text)))
    };
    let parameters = mirrored(schema).unwrap_or_default();
    parameters.into_iter().filter_map(header).collect()
}

/// `value` as it is if a header can carry it unchanged, otherwise in Base64.
pub fn encoded(value: &str) -> String {
    let (prefix, suffix) = ENCODED;
    let printable = value
        .bytes()
        .all(|byte| matches!(byte, b' '..=b'~' | b'\t'));
    let looks_encoded = value.starts_with(prefix) && value.ends_with(suffix);
    if printable && !looks_encoded && value.trim() == value {
        return value.to_owned();
    }
    format!("{prefix}{}{suffix}", STANDARD.encode(value))
}

fn mirrored(schema: &Value) -> Result<Vec<Mirrored>, &'static str> {
    let mut found = Vec::new();
    collect(schema, &mut Vec::new(), &mut found)?;
    if annotations(schema) != found.len() {
        return Err("it has a header annotation outside of plain properties");
    }
    Ok(found)
}

/// Follows `properties` only: anywhere else it depends on the arguments whether an annotation
/// applies.
fn collect(
    schema: &Value,
    path: &mut Vec<String>,
    found: &mut Vec<Mirrored>,
) -> Result<(), &'static str> {
    let Some(properties) = schema.get("properties").and_then(Value::as_object) else {
        return Ok(());
    };
    for (name, property) in properties {
        path.push(name.clone());
        if let Some(annotation) = property.get(ANNOTATION) {
            let header = annotation.as_str().filter(|name| is_token(name));
            let header = header.ok_or("it has a header annotation that is no header name")?;
            let header = format!("{PARAM_PREFIX}{}", header.to_ascii_lowercase());
            let kind = property.get("type").and_then(Value::as_str);
            if !matches!(kind, Some("string" | "integer" | "boolean")) {
                return Err("it has a header annotation on a value headers cannot carry");
            }
            if found.iter().any(|other| other.header == header) {
                return Err("it uses a header for two parameters");
            }
            let path = path.clone();
            found.push(Mirrored { header, path });
        }
        collect(property, path, found)?;
        path.pop();
    }
    Ok(())
}

/// Annotations anywhere in `schema`. A property may itself be called like the annotation.
fn annotations(schema: &Value) -> usize {
    match schema {
        Value::Object(keywords) => {
            let below = keywords
                .iter()
                .map(|(keyword, value)| match keyword.as_str() {
                    "properties" => value
                        .as_object()
                        .map_or(0, |properties| properties.values().map(annotations).sum()),
                    // Values, not schemas.
                    "default" | "const" | "enum" | "examples" => 0,
                    ANNOTATION => 1,
                    _ => annotations(value),
                });
            below.sum()
        }
        Value::Array(schemas) => schemas.iter().map(annotations).sum(),
        _ => 0,
    }
}

/// A `token` of RFC 9110, section 5.6.2.
fn is_token(name: &str) -> bool {
    let allowed = |byte: u8| byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte);
    !name.is_empty() && name.bytes().all(allowed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn values_are_encoded_as_the_specification_shows() {
        let cases = [
            ("us-west1", "us-west1"),
            ("", ""),
            ("two words", "two words"),
            ("Hello, 世界", "=?base64?SGVsbG8sIOS4lueVjA==?="),
            (" padded ", "=?base64?IHBhZGRlZCA=?="),
            ("line1\nline2", "=?base64?bGluZTEKbGluZTI=?="),
            ("=?base64?literal?=", "=?base64?PT9iYXNlNjQ/bGl0ZXJhbD89?="),
        ];
        for (value, expected) in cases {
            assert_eq!(encoded(value), expected, "{value}");
        }
    }

    #[test]
    fn annotated_arguments_become_headers() {
        let schema = json!({ "type": "object", "properties": {
            "region": { "type": "string", "x-mcp-header": "Region" },
            "limit": { "type": "integer", "x-mcp-header": "Limit" },
            "target": { "type": "object", "properties": {
                "dry": { "type": "boolean", "x-mcp-header": "Dry-Run" },
            }},
            "note": { "type": "string", "x-mcp-header": "Note" },
            "query": { "type": "string" },
        }});
        let arguments = json!({
            "region": "eu\r\nx-evil: 1", "limit": 7, "target": { "dry": true }, "note": null,
            "query": "secret",
        });
        let mut headers = for_arguments(&schema, &arguments);
        headers.sort();
        let expected = [
            ("mcp-param-dry-run", "true"),
            ("mcp-param-limit", "7"),
            ("mcp-param-region", "=?base64?ZXUNCngtZXZpbDogMQ==?="),
        ];
        let expected = expected.map(|(name, value)| (name.to_owned(), value.to_owned()));
        assert_eq!(headers, expected);
        assert_eq!(for_arguments(&schema, &json!({})), []);
    }

    #[test]
    fn unusable_annotations_are_found_wherever_they_are() {
        let property = |schema: Value| json!({ "properties": { "a": schema } });
        // (schema, usable)
        let cases = [
            (json!({}), true),
            (
                property(json!({ "type": "string", "x-mcp-header": "A" })),
                true,
            ),
            (
                json!({ "properties": { "x-mcp-header": { "type": "string" } } }),
                true,
            ),
            (property(json!({ "default": { "x-mcp-header": 1 } })), true),
            (
                property(json!({ "type": "string", "x-mcp-header": "" })),
                false,
            ),
            (
                property(json!({ "type": "string", "x-mcp-header": "a b" })),
                false,
            ),
            (
                property(json!({ "type": "string", "x-mcp-header": 1 })),
                false,
            ),
            (
                property(json!({ "type": "number", "x-mcp-header": "A" })),
                false,
            ),
            (property(json!({ "x-mcp-header": "A" })), false),
            (json!({ "x-mcp-header": "A" }), false),
            (
                property(json!({ "items": { "type": "string", "x-mcp-header": "A" } })),
                false,
            ),
            (
                json!({ "anyOf": [property(json!({ "type": "string", "x-mcp-header": "A" }))] }),
                false,
            ),
            (
                json!({ "properties": {
                    "a": { "type": "string", "x-mcp-header": "Same" },
                    "b": { "type": "string", "x-mcp-header": "same" },
                }}),
                false,
            ),
        ];
        for (schema, usable) in cases {
            assert_eq!(defect(&schema).is_none(), usable, "{schema}");
        }
    }
}
