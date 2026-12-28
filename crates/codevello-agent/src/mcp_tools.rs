//! How the tools of the MCP servers are offered to the model.
//!
//! Every definition goes out with every request and takes room from the conversation, so many
//! tools are replaced by two: one that searches them and one that calls what was found.

use crate::usage::{definition_tokens, tools_part, ContextPart, ContextPartKind};
use codevello_llm::{ToolCall, ToolDefinition};
use codevello_mcp::NamespacedMcpTool;
use serde_json::{json, Value};
use std::borrow::Cow;

/// Starts the name of every tool of a server.
pub(crate) const MCP_PREFIX: &str = "mcp__";
/// A single underscore, so that no server can offer a tool of this name.
pub(crate) const SEARCH_TOOL: &str = "mcp_search_tools";
const CALL_TOOL: &str = "mcp_call_tool";

/// Providers accept few more than a hundred tools in a request.
const MAX_LISTED_TOOLS: usize = 100;
/// The share of the context window that definitions may take, in percent.
const MAX_LISTED_PERCENT: usize = 5;
const CHARS_PER_TOKEN: usize = 4;
/// Stands in for a connection that does not name its context window.
const DEFAULT_CONTEXT_WINDOW: usize = 128_000;
const MAX_MATCHES: usize = 5;

/// About how many tokens the definition of a tool takes in every request that lists it.
pub fn tool_tokens(tool: &NamespacedMcpTool) -> usize {
    definition_tokens(&definition(tool))
}

/// Whether `tools` take so much room that the model searches them instead of seeing them all.
pub fn tools_are_searched(tools: &[&NamespacedMcpTool], context_window: usize) -> bool {
    let offered = definitions(tools, context_window);
    offered.first().is_some_and(|tool| tool.name == SEARCH_TOOL)
}

/// The room `tools` take: by server, or in one part for the search that stands in for them.
pub(crate) fn parts(tools: &[&NamespacedMcpTool], context_window: usize) -> Vec<ContextPart> {
    let offered = definitions(tools, context_window);
    if tools_are_searched(tools, context_window) {
        let label = format!("Search over {} MCP tools", tools.len());
        return vec![tools_part(ContextPartKind::McpTools, label, &offered)];
    }
    let mut servers: Vec<&str> = tools.iter().map(|tool| tool.server_name.as_str()).collect();
    servers.sort_unstable();
    servers.dedup();
    let of_server = |server: &str| {
        let own = tools.iter().filter(|tool| tool.server_name == server);
        let own: Vec<ToolDefinition> = own.map(|tool| definition(tool)).collect();
        tools_part(ContextPartKind::McpTools, server, &own)
    };
    servers.into_iter().map(of_server).collect()
}

/// What the model gets to know of `tools` with every request.
pub(crate) fn definitions(
    tools: &[&NamespacedMcpTool],
    context_window: usize,
) -> Vec<ToolDefinition> {
    let window = match context_window {
        0 => DEFAULT_CONTEXT_WINDOW,
        window => window,
    };
    let room = window.saturating_mul(CHARS_PER_TOKEN) / 100 * MAX_LISTED_PERCENT;
    let listed: Vec<ToolDefinition> = tools.iter().map(|tool| definition(tool)).collect();
    if listed.len() <= MAX_LISTED_TOOLS && listed.iter().map(size).sum::<usize>() <= room {
        return listed;
    }
    vec![
        ToolDefinition {
            name: SEARCH_TOOL.into(),
            description: format!(
                "Finds tools of the connected MCP servers by words from their names and \
                 descriptions. There are {} of them, too many to list here. Returns the best \
                 matches with their input schema; run one with `{CALL_TOOL}`.",
                tools.len()
            ),
            parameters: json!({
                "type": "object",
                "properties": {
                    "query": {
                        "type": "string",
                        "description": "A few words for what the tool should do, in English",
                    },
                    "server": { "type": "string", "description": "Search only this server" },
                },
                "required": ["query"],
            }),
        },
        ToolDefinition {
            name: CALL_TOOL.into(),
            description: format!(
                "Runs a tool found with `{SEARCH_TOOL}`. The same approvals apply as for any \
                 other tool."
            ),
            parameters: json!({
                "type": "object",
                "properties": {
                    "name": {
                        "type": "string",
                        "description": "The full name as found, starting with `mcp__`",
                    },
                    "arguments": {
                        "type": "object",
                        "description": "Arguments that match the tool's input schema",
                    },
                },
                "required": ["name", "arguments"],
            }),
        },
    ]
}

fn definition(tool: &NamespacedMcpTool) -> ToolDefinition {
    ToolDefinition {
        name: tool.namespaced_name.clone(),
        description: format!(
            "[MCP server `{}`] {}",
            tool.server_name,
            tool.info.description.as_deref().unwrap_or_default()
        ),
        parameters: tool.info.input_schema.clone(),
    }
}

fn size(definition: &ToolDefinition) -> usize {
    let schema = definition.parameters.to_string();
    definition.name.len() + definition.description.len() + schema.len()
}

/// The call a request to call a found tool stands for. From here on it is treated like a direct
/// one, so that policy, approval and audit log see the tool that really runs.
pub(crate) fn unwrapped(call: &ToolCall) -> Cow<'_, ToolCall> {
    if call.name != CALL_TOOL || call.argument_error.is_some() {
        return Cow::Borrowed(call);
    }
    let name = call.arguments["name"].as_str().unwrap_or_default();
    let arguments = match &call.arguments["arguments"] {
        Value::Null => json!({}),
        // Some models write the inner object as text.
        Value::String(text) => serde_json::from_str(text).unwrap_or_else(|_| text.as_str().into()),
        arguments => arguments.clone(),
    };
    // Only tools of servers: the name must not lead back here or to a built-in tool.
    let problem = if !name.starts_with(MCP_PREFIX) {
        Some(format!(
            "`name` has to be a tool found with `{SEARCH_TOOL}`"
        ))
    } else if !arguments.is_object() {
        Some("`arguments` has to be an object".to_owned())
    } else {
        None
    };
    let inner = match problem {
        Some(_) => call.name.clone(),
        None => name.to_owned(),
    };
    Cow::Owned(ToolCall {
        id: call.id.clone(),
        name: inner,
        arguments,
        argument_error: problem,
    })
}

/// What the model asked [`SEARCH_TOOL`] for.
pub(crate) fn query(call: &ToolCall) -> &str {
    call.arguments["query"].as_str().unwrap_or_default()
}

/// Answers a call of [`SEARCH_TOOL`]: the matches for the model and their number.
pub(crate) fn search(tools: &[&NamespacedMcpTool], call: &ToolCall) -> (String, usize) {
    let server = call.arguments["server"].as_str().filter(|s| !s.is_empty());
    let query = query(call).to_lowercase();
    let words: Vec<&str> = query
        .split(|c: char| !c.is_alphanumeric())
        // A single letter is in almost every name.
        .filter(|word| word.chars().count() > 1)
        .collect();
    let candidates = tools
        .iter()
        .filter(|tool| server.is_none_or(|server| tool.server_name.eq_ignore_ascii_case(server)));
    let mut ranked: Vec<(usize, &NamespacedMcpTool)> = candidates
        .map(|tool| (score(tool, &words), *tool))
        .filter(|(score, _)| *score > 0)
        .collect();
    // Stable, so that equal matches stay in the order of their names.
    ranked.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    ranked.truncate(MAX_MATCHES);

    if ranked.is_empty() {
        let mut servers: Vec<&str> = tools.iter().map(|tool| tool.server_name.as_str()).collect();
        servers.sort_unstable();
        servers.dedup();
        let servers = servers.join(", ");
        let answer = format!("No tool matches. Try other words. Connected servers: {servers}");
        return (answer, 0);
    }
    let matches = ranked.iter().map(|(_, tool)| {
        let found = definition(tool);
        let schema = &found.parameters;
        format!(
            "{}\n{}\nInput schema: {schema}",
            found.name, found.description
        )
    });
    (matches.collect::<Vec<_>>().join("\n\n"), ranked.len())
}

/// What the model is told of a tool that no server offers, with those it may have meant.
pub(crate) fn unknown(tools: &[&NamespacedMcpTool], name: &str) -> String {
    let wanted = name.rsplit("__").next().unwrap_or(name).to_lowercase();
    let words: Vec<&str> = wanted.split('_').filter(|word| word.len() > 1).collect();
    let mut close: Vec<(usize, &str)> = tools
        .iter()
        .map(|tool| {
            let known = tool.namespaced_name.to_lowercase();
            let hits = words.iter().filter(|word| known.contains(**word)).count();
            (hits, tool.namespaced_name.as_str())
        })
        .filter(|(hits, _)| *hits > 0)
        .collect();
    close.sort_by_key(|(hits, _)| std::cmp::Reverse(*hits));
    let close: Vec<String> = close
        .iter()
        .take(3)
        .map(|(_, name)| format!("`{name}`"))
        .collect();
    if close.is_empty() {
        return format!("There is no MCP tool `{name}`.");
    }
    format!(
        "There is no MCP tool `{name}`; did you mean {}?",
        close.join(" or ")
    )
}

/// How well a tool fits. Its name says more than its description does.
fn score(tool: &NamespacedMcpTool, words: &[&str]) -> usize {
    let name = tool.namespaced_name.to_lowercase();
    let description = tool.info.description.as_deref().unwrap_or_default();
    let description = description.to_lowercase();
    let points = |word: &&str| {
        3 * usize::from(name.contains(word)) + usize::from(description.contains(word))
    };
    words.iter().map(points).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool(server: &str, name: &str, description: &str) -> NamespacedMcpTool {
        let info = json!({ "name": name, "description": description });
        NamespacedMcpTool {
            namespaced_name: format!("{MCP_PREFIX}{server}__{name}"),
            server_name: server.into(),
            raw_tool_name: name.into(),
            read_only: true,
            connection: 1,
            info: serde_json::from_value(info).unwrap(),
        }
    }

    fn call(name: &str, arguments: Value) -> ToolCall {
        ToolCall {
            id: "1".into(),
            name: name.into(),
            arguments,
            argument_error: None,
        }
    }

    #[test]
    fn definitions_are_listed_until_they_take_too_much_room() {
        // (tools, characters of each description, context window, listed)
        let cases = [
            (3, 10, 128_000, true),
            (3, 10, 0, true),
            (100, 10, 200_000, true),
            (101, 10, 1_000_000, false),
            (50, 900, 128_000, false),
            (50, 900, 1_000_000, true),
            (3, 900, 8_000, false),
        ];
        for (count, length, window, listed) in cases {
            let tools: Vec<_> = (0..count)
                .map(|i| tool("docs", &format!("t{i}"), &"x".repeat(length)))
                .collect();
            let names = definitions(&tools.iter().collect::<Vec<_>>(), window);
            let names: Vec<&str> = names.iter().map(|tool| tool.name.as_str()).collect();
            if listed {
                assert_eq!(names.len(), count, "{count} tools, {window} tokens");
            } else {
                assert_eq!(names, [SEARCH_TOOL, CALL_TOOL]);
            }
        }
        assert!(definitions(&[], 0).is_empty());
    }

    #[test]
    fn a_search_ranks_names_first_and_can_stay_on_one_server() {
        let mut tools = vec![
            tool("tracker", "create_issue", "Opens a ticket"),
            tool("tracker", "list_people", "Everyone who can own an issue"),
            tool("wiki", "issue_page", "Shows a page"),
        ];
        tools.extend((0..9).map(|i| tool("bulk", &format!("copy{i}"), "Copies")));
        let tools: Vec<_> = tools.iter().collect();
        let found = |arguments| {
            let (text, count) = search(&tools, &call(SEARCH_TOOL, arguments));
            let lines = text.lines().filter(|line| line.starts_with(MCP_PREFIX));
            let names: Vec<String> = lines.map(str::to_owned).collect();
            assert_eq!(names.len(), count);
            (names, text)
        };

        let (names, text) = found(json!({ "query": "Create issue" }));
        let expected = [
            "mcp__tracker__create_issue",
            "mcp__wiki__issue_page",
            "mcp__tracker__list_people",
        ];
        assert_eq!(names, expected);
        assert!(text.contains("Input schema: {"));
        let (names, _) = found(json!({ "query": "issue", "server": "wiki" }));
        assert_eq!(names, ["mcp__wiki__issue_page"]);
        assert_eq!(found(json!({ "query": "copy" })).0.len(), MAX_MATCHES);
        for nothing in [json!({ "query": "zebra" }), json!({})] {
            assert!(found(nothing).1.contains("bulk, tracker, wiki"));
        }
    }

    #[test]
    fn a_wrapped_call_can_only_lead_to_a_server() {
        // (arguments, tool, accepted)
        let cases = [
            (
                json!({ "name": "mcp__a__b", "arguments": { "x": 1 } }),
                "mcp__a__b",
                true,
            ),
            (json!({ "name": "mcp__a__b" }), "mcp__a__b", true),
            (
                json!({ "name": "mcp__a__b", "arguments": "x" }),
                CALL_TOOL,
                false,
            ),
            (
                json!({ "name": "mcp__a__b", "arguments": "{\"x\":1}" }),
                "mcp__a__b",
                true,
            ),
            (
                json!({ "name": "run_shell_command", "arguments": {} }),
                CALL_TOOL,
                false,
            ),
            (
                json!({ "name": CALL_TOOL, "arguments": {} }),
                CALL_TOOL,
                false,
            ),
            (json!({}), CALL_TOOL, false),
        ];
        for (arguments, name, accepted) in cases {
            let wrapped = call(CALL_TOOL, arguments);
            let inner = unwrapped(&wrapped);
            assert_eq!(inner.name, name);
            assert_eq!(inner.argument_error.is_none(), accepted, "{inner:?}");
        }
        let direct = call("read_file", json!({ "name": "mcp__a__b" }));
        assert_eq!(unwrapped(&direct).name, "read_file");
    }

    #[test]
    fn a_tool_that_does_not_exist_is_answered_with_the_closest_ones() {
        let tools = [
            tool("tracker", "create_issue", ""),
            tool("tracker", "list_people", ""),
        ];
        let tools: Vec<_> = tools.iter().collect();
        assert_eq!(
            unknown(&tools, "mcp__jira__create_issue"),
            "There is no MCP tool `mcp__jira__create_issue`; did you mean \
             `mcp__tracker__create_issue`?"
        );
        assert_eq!(
            unknown(&tools, "mcp__x__y"),
            "There is no MCP tool `mcp__x__y`."
        );
    }
}
