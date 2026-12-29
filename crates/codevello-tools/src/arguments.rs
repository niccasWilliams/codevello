//! Accepts the arguments of a tool call as models write them.
//!
//! A slip that leaves no doubt about the meaning is put right: `"250"` for `250`, or the name
//! another agent gives the same argument. Anything else is an error that says what the tool
//! takes. No value is ever made up, and none is dropped without a word.

use serde_json::{json, Map, Value};

/// Names other agents use for an argument, which models trained on them fall back to.
const ALIASES: &[(&str, &[&str])] = &[
    (
        "path",
        &["file_path", "filePath", "filepath", "filename", "file"],
    ),
    ("subpath", &["path", "directory", "dir"]),
    ("start_line", &["offset", "line_start"]),
    ("max_lines", &["limit"]),
    ("max_results", &["limit"]),
    ("max_matches", &["limit", "max_results"]),
    ("pattern", &["regex", "query"]),
    ("old_text", &["old_string", "old_str"]),
    ("new_text", &["new_string", "new_str"]),
    ("command", &["cmd"]),
    ("background", &["run_in_background"]),
    ("ids", &["id"]),
];
/// Remarks a model adds for the reader; they change nothing about the call.
const REMARKS: &[&str] = &["description", "explanation", "reason"];

/// `arguments` as the tool with the JSON schema `parameters` expects them, or what is wrong.
pub fn tidied(parameters: &Value, arguments: &Value) -> Result<Value, String> {
    let mut given = match arguments {
        // Models send `null` instead of `{}` for tools without required arguments.
        Value::Null => Map::new(),
        Value::Object(given) => given.clone(),
        _ => return Err("the arguments have to be one JSON object".to_owned()),
    };
    let known = parameters["properties"].as_object();
    let mut tidy = Map::new();
    for (name, schema) in known.into_iter().flatten() {
        if let Some(value) = take(&mut given, name)? {
            tidy.insert(name.clone(), converted(schema, value));
        }
    }
    given.retain(|name, value| !value.is_null() && !REMARKS.contains(&name.as_str()));
    match given.keys().next() {
        Some(unknown) => Err(format!("there is no argument `{unknown}`")),
        None => Ok(tidy.into()),
    }
}

/// Takes the argument `name` out of `given`, under whichever name it was sent.
fn take(given: &mut Map<String, Value>, name: &str) -> Result<Option<Value>, String> {
    let mut value = given.remove(name).filter(|value| !value.is_null());
    let aliases = ALIASES.iter().find(|(known, _)| *known == name);
    for alias in aliases.into_iter().flat_map(|(_, aliases)| *aliases) {
        // No tool has both `path` and `subpath`, so an alias found here always means this one.
        let Some(other) = given.remove(*alias).filter(|value| !value.is_null()) else {
            continue;
        };
        if value.as_ref().is_some_and(|value| *value != other) {
            return Err(format!("`{name}` and `{alias}` are the same argument"));
        }
        value = Some(other);
    }
    Ok(value)
}

/// `value` in the type of `schema` where it stands for exactly one value of that type.
fn converted(schema: &Value, value: Value) -> Value {
    let same = match (schema["type"].as_str(), &value) {
        (Some("integer"), Value::String(text)) => text.trim().parse::<u64>().ok().map(Value::from),
        (Some("integer"), Value::Number(number)) => number.as_f64().and_then(whole),
        (Some("boolean"), Value::String(text)) => match text.trim() {
            "true" | "True" => Some(true.into()),
            "false" | "False" => Some(false.into()),
            _ => None,
        },
        (Some("array"), Value::String(text)) => {
            let list: Option<Value> = serde_json::from_str(text).ok();
            let single = || (schema["items"]["type"] == "string").then(|| json!([text]));
            list.filter(Value::is_array).or_else(single)
        }
        _ => None,
    };
    let mut value = same.unwrap_or(value);
    // A plain list of texts where each entry is an object that needs nothing but a label.
    if schema["items"]["required"] == json!(["label"]) {
        for item in value.as_array_mut().into_iter().flatten() {
            if item.is_string() {
                *item = json!({ "label": item.take() });
            }
        }
    }
    value
}

/// `3.0` as `3`; `None` for a number that is no line and no count.
fn whole(number: f64) -> Option<Value> {
    let text = format!("{number:.0}");
    let whole = text.parse::<u32>().ok()?;
    (f64::from(whole).to_bits() == number.to_bits()).then(|| whole.into())
}

/// One line that names every argument with its type.
pub fn usage(parameters: &Value) -> String {
    let required = parameters["required"].as_array();
    let is_required = |name: &str| required.is_some_and(|all| all.iter().any(|one| one == name));
    let known = parameters["properties"].as_object();
    let all = known.into_iter().flatten().map(|(name, schema)| {
        let kind = schema["type"].as_str().unwrap_or("value");
        let optional = if is_required(name) { "" } else { ", optional" };
        format!("`{name}` ({kind}{optional})")
    });
    all.collect::<Vec<_>>().join(", ")
}

#[cfg(test)]
mod tests {
    use crate::BuiltinTool;
    use serde_json::json;

    #[test]
    fn slips_with_one_possible_meaning_are_put_right() {
        // (tool, as sent, as meant)
        let cases = [
            (
                "read_file",
                json!({ "path": "a", "start_line": "20", "max_lines": 5.0 }),
                json!({ "path": "a", "start_line": 20, "max_lines": 5 }),
            ),
            (
                "read_file",
                json!({ "file_path": "a", "offset": 20, "limit": 5, "explanation": "why" }),
                json!({ "path": "a", "start_line": 20, "max_lines": 5 }),
            ),
            (
                "read_file",
                json!({ "path": "a", "file": "a", "start_line": null }),
                json!({ "path": "a" }),
            ),
            (
                "grep_search",
                json!({ "query": "x", "path": "src", "case_insensitive": "true" }),
                json!({ "pattern": "x", "subpath": "src", "case_insensitive": true }),
            ),
            (
                "edit_file",
                json!({ "file_path": "a", "old_string": "b", "new_string": "" }),
                json!({ "path": "a", "old_text": "b", "new_text": "" }),
            ),
            (
                "ask_user",
                json!({ "question": "?", "options": ["a", "b"] }),
                json!({ "question": "?", "options": [{ "label": "a" }, { "label": "b" }] }),
            ),
            (
                "ask_user",
                json!({ "question": "?", "options": "[{\"label\":\"a\"},\"b\"]" }),
                json!({ "question": "?", "options": [{ "label": "a" }, { "label": "b" }] }),
            ),
        ];
        for (tool, sent, meant) in cases {
            let sent_as = BuiltinTool::parse(tool, &sent).unwrap();
            assert_eq!(sent_as, BuiltinTool::parse(tool, &meant).unwrap(), "{sent}");
        }
    }

    #[test]
    fn anything_else_is_refused_with_what_the_tool_takes() {
        // (tool, arguments, what the message says)
        let cases = [
            ("read_file", json!({}), "missing field `path`"),
            ("read_file", json!([]), "one JSON object"),
            (
                "read_file",
                json!({ "path": "a", "end_line": 3 }),
                "no argument `end_line`",
            ),
            (
                "read_file",
                json!({ "path": "a", "start_line": "x" }),
                "expected usize",
            ),
            (
                "read_file",
                json!({ "path": "a", "start_line": 2.5 }),
                "expected usize",
            ),
            (
                "read_file",
                json!({ "path": "a", "start_line": -1 }),
                "expected usize",
            ),
            (
                "read_file",
                json!({ "path": "a", "file": "b" }),
                "the same argument",
            ),
            // Neither text nor its absence may be made up in what is written.
            (
                "write_file",
                json!({ "path": "a" }),
                "missing field `content`",
            ),
            (
                "write_file",
                json!({ "path": "a", "text": "b" }),
                "no argument `text`",
            ),
            (
                "write_file",
                json!({ "path": "a", "content": { "b": 1 } }),
                "expected a string",
            ),
            (
                "edit_file",
                json!({ "path": "a", "old_text": "b" }),
                "missing field `new_text`",
            ),
        ];
        for (tool, arguments, says) in cases {
            let error = BuiltinTool::parse(tool, &arguments)
                .unwrap_err()
                .to_string();
            assert!(error.contains(says), "{arguments}: {error}");
            assert!(error.contains("`path` (string)"), "{error}");
        }
    }
}
