//! Says in words when a job runs. Where the rules are more than these words can say, it says
//! that instead of something that is only nearly right.

use codevello_gitlab::yaml::Node;
use std::sync::Arc;

const UNSURE: &str = "depends on rules";
const MAX_PHRASES: usize = 8;

/// `job` is put together already, with `!reference` replaced.
pub(crate) fn when(job: &Node) -> Vec<String> {
    let own = job
        .get("when")
        .and_then(|node| node.text())
        .unwrap_or("on_success");
    let mut phrases = if let Some(rules) = job.get("rules").filter(|node| !node.is_null()) {
        from_rules(rules, own)
    } else {
        let mut phrases = from_only(job);
        let how = how(own);
        if own == "never" {
            phrases = vec!["never".to_owned()];
        } else if !how.is_empty() {
            phrases = phrases
                .iter()
                .map(|phrase| format!("{phrase}, {how}"))
                .collect();
        }
        phrases
    };
    let mut seen = std::collections::HashSet::new();
    phrases.retain(|phrase| seen.insert(phrase.clone()));
    if phrases.len() > MAX_PHRASES {
        phrases.truncate(MAX_PHRASES - 1);
        phrases.push(UNSURE.to_owned());
    }
    phrases
}

fn how(when: &str) -> &'static str {
    match when {
        "manual" => "by hand",
        "delayed" => "after a delay",
        "on_failure" => "if a job before it failed",
        "always" => "even if a job before it failed",
        _ => "",
    }
}

fn from_rules(rules: &Arc<Node>, own: &str) -> Vec<String> {
    let mut phrases = Vec::new();
    let mut has_condition = false;
    let mut is_never = true;
    for rule in rules.items() {
        let when = rule.get("when").and_then(|node| node.text()).unwrap_or(own);
        let mut conditions = match rule.get("if") {
            None => vec![String::new()],
            Some(node) => match node.text().and_then(condition) {
                Some(found) => found,
                None => vec![UNSURE.to_owned()],
            },
        };
        let mut extra = Vec::new();
        if rule.get("changes").is_some() {
            extra.push("if certain files changed");
        }
        if rule.get("exists").is_some() {
            extra.push("if certain files exist");
        }
        if rule.map().is_none() {
            // A `!reference` that led nowhere.
            conditions = vec![UNSURE.to_owned()];
        }
        let is_always = rule.get("if").is_none() && extra.is_empty() && rule.map().is_some();
        if when == "never" {
            if is_always {
                break;
            }
            has_condition = true;
            for condition in conditions {
                let words = [vec![condition.as_str()], extra.clone()].concat();
                let words = join(&words);
                phrases.push(if words.contains(UNSURE) {
                    UNSURE.to_owned()
                } else {
                    format!("not {words}")
                });
            }
            continue;
        }
        is_never = false;
        for condition in conditions {
            let mut words = [vec![condition.as_str()], extra.clone()].concat();
            if is_always && has_condition {
                words = vec!["otherwise"];
            }
            words.push(how(when));
            let words = join(&words);
            phrases.push(if words.is_empty() {
                "in every pipeline".to_owned()
            } else {
                words
            });
        }
        has_condition = true;
        if is_always {
            // The first rule that fits decides, so nothing behind this one counts.
            break;
        }
    }
    if is_never && !phrases.iter().any(|phrase| phrase == UNSURE) {
        return vec!["never".to_owned()];
    }
    phrases
}

fn join(words: &[&str]) -> String {
    let words: Vec<_> = words
        .iter()
        .copied()
        .filter(|word| !word.is_empty())
        .collect();
    words.join(", ")
}

/// The cases a condition names, or `None` if there is something in it these words do not cover.
fn condition(text: &str) -> Option<Vec<String>> {
    if text.contains(['(', ')']) && !text.contains('/') {
        return None;
    }
    let cases = split(text, "||").into_iter().map(|case| {
        let parts = split(case, "&&").into_iter().map(comparison);
        let parts: Option<Vec<String>> = parts.collect();
        let mut parts = parts?;
        parts.dedup();
        Some(parts.join(" and "))
    });
    cases.collect()
}

/// Splits at `sign` outside of quotes and patterns.
fn split<'a>(text: &'a str, sign: &str) -> Vec<&'a str> {
    let mut parts = Vec::new();
    let (mut from, mut at) = (0, 0);
    let mut within: Option<u8> = None;
    let bytes = text.as_bytes();
    while at < bytes.len() {
        let byte = bytes[at];
        match within {
            Some(b'/') if byte == b'\\' => at += 1,
            Some(end) if byte == end => within = None,
            None if b"\"'/".contains(&byte) => within = Some(byte),
            None if bytes[at..].starts_with(sign.as_bytes()) => {
                parts.push(text[from..at].trim());
                at += sign.len();
                from = at;
                continue;
            }
            Some(_) | None => {}
        }
        at += 1;
    }
    parts.push(text[from..].trim());
    parts
}

fn comparison(text: &str) -> Option<String> {
    let variable = |text: &str| {
        let name = text.strip_prefix('$')?;
        let name = name
            .strip_prefix('{')
            .and_then(|name| name.strip_suffix('}'))
            .unwrap_or(name);
        let is_name = name
            .bytes()
            .all(|byte| byte == b'_' || byte.is_ascii_alphanumeric());
        (is_name && !name.is_empty()).then(|| name.to_owned())
    };
    if let Some(name) = variable(text) {
        return Some(match name.as_str() {
            "CI_COMMIT_TAG" => "on tags".to_owned(),
            "CI_COMMIT_BRANCH" => "on branches".to_owned(),
            "CI_MERGE_REQUEST_IID" | "CI_MERGE_REQUEST_ID" => "in merge requests".to_owned(),
            _ => return None,
        });
    }
    let (left, sign, right) = ["==", "=~"].iter().find_map(|sign| {
        let (left, right) = text.split_once(sign)?;
        Some((left.trim(), *sign, right.trim()))
    })?;
    let name = variable(left)?;
    if sign == "=~" {
        let is_pattern = right.len() > 2 && right.starts_with('/') && !right.contains(['`', '\n']);
        return match name.as_str() {
            _ if !is_pattern => None,
            "CI_COMMIT_TAG" => Some(format!("on tags like `{right}`")),
            "CI_COMMIT_BRANCH" => Some(format!("on branches like `{right}`")),
            _ => None,
        };
    }
    if name == "CI_COMMIT_BRANCH" && variable(right).as_deref() == Some("CI_DEFAULT_BRANCH") {
        return Some("on the default branch".to_owned());
    }
    let quoted = |quote| right.strip_prefix(quote)?.strip_suffix(quote);
    let value = quoted('"').or_else(|| quoted('\''))?;
    if value.contains(['"', '\'', '$']) || value.is_empty() {
        return None;
    }
    Some(match (name.as_str(), value) {
        ("CI_COMMIT_BRANCH", branch) => format!("on {branch}"),
        ("CI_COMMIT_TAG", tag) => format!("on the tag {tag}"),
        ("CI_COMMIT_REF_NAME", name) => format!("on the branch or tag {name}"),
        ("CI_COMMIT_REF_PROTECTED", "true") => "on protected branches and tags".to_owned(),
        ("CI_MERGE_REQUEST_TARGET_BRANCH_NAME", branch) => {
            format!("in merge requests into {branch}")
        }
        ("CI_PIPELINE_SOURCE", source) => source_words(source)?.to_owned(),
        _ => return None,
    })
}

fn source_words(source: &str) -> Option<&'static str> {
    Some(match source {
        "merge_request_event" | "merge_requests" => "in merge requests",
        "schedule" | "schedules" => "on a schedule",
        "web" => "in pipelines started by hand",
        "push" | "pushes" => "on pushes",
        "trigger" | "triggers" => "in pipelines started by a trigger",
        "pipeline" | "pipelines" => "in pipelines started by another project",
        "parent_pipeline" => "in child pipelines",
        "api" => "in pipelines started over the API",
        _ => return None,
    })
}

/// What `only` and `except` say, or what holds without either.
fn from_only(job: &Node) -> Vec<String> {
    let only = job.get("only").filter(|node| !node.is_null());
    let except = job.get("except").filter(|node| !node.is_null());
    let mut phrases = match only {
        Some(node) => references(node),
        None => vec!["on branches and tags".to_owned()],
    };
    if let Some(node) = except {
        phrases.extend(references(node).into_iter().map(|phrase| {
            if phrase == UNSURE {
                phrase
            } else {
                format!("not {phrase}")
            }
        }));
    }
    phrases
}

fn references(node: &Arc<Node>) -> Vec<String> {
    let mut phrases = Vec::new();
    let names = if let Some(map) = node.map() {
        // Further conditions narrow down what `refs` names.
        if map.iter().any(|entry| entry.key != "refs") {
            phrases.push(UNSURE.to_owned());
        }
        map.get("refs")
    } else {
        Some(node)
    };
    for name in names.map(Node::items).unwrap_or_default() {
        let phrase = match name.text() {
            Some("branches") => "on branches".to_owned(),
            Some("tags") => "on tags".to_owned(),
            Some(name) if source_words(name).is_some() => {
                source_words(name).unwrap_or_default().to_owned()
            }
            Some(name) if name.starts_with('/') => format!("on branches and tags like `{name}`"),
            Some(name) if !name.contains(['$', '@', '`']) => format!("on {name}"),
            _ => UNSURE.to_owned(),
        };
        phrases.push(phrase);
    }
    phrases
}

#[cfg(test)]
mod tests {
    use super::*;
    use codevello_gitlab::yaml::{parse, FileId};

    fn words(job: &str) -> Vec<String> {
        when(&parse(job, FileId::default()).documents[0])
    }

    #[test]
    fn rules_become_words() {
        for (job, expected) in [
            ("script: x", vec!["on branches and tags"]),
            ("when: manual", vec!["on branches and tags, by hand"]),
            ("rules:\n  - if: $CI_COMMIT_BRANCH == \"main\"", vec!["on main"]),
            (
                "rules:\n  - if: $CI_COMMIT_BRANCH == $CI_DEFAULT_BRANCH\n    when: manual\n  - if: $CI_COMMIT_TAG",
                vec!["on the default branch, by hand", "on tags"],
            ),
            (
                "rules:\n  - if: '$CI_PIPELINE_SOURCE == \"schedule\"'\n    when: never\n  - when: on_success",
                vec!["not on a schedule", "otherwise"],
            ),
            (
                "rules:\n  - if: '$CI_COMMIT_TAG =~ /^v(\\d+)|x$/ && $CI_COMMIT_REF_PROTECTED == \"true\"'",
                vec!["on tags like `/^v(\\d+)|x$/` and on protected branches and tags"],
            ),
            ("rules:\n  - changes: [a]", vec!["if certain files changed"]),
            ("rules:\n  - when: never", vec!["never"]),
            ("rules: []", vec!["never"]),
            ("rules:\n  - when: always", vec!["even if a job before it failed"]),
            ("only: [main, tags]", vec!["on main", "on tags"]),
            ("only:\n  refs: [main]\n  changes: [x]", vec!["depends on rules", "on main"]),
            ("except: [schedules]", vec!["on branches and tags", "not on a schedule"]),
        ] {
            assert_eq!(words(job), expected, "{job}");
        }
    }

    #[test]
    fn what_is_not_understood_is_said_to_depend() {
        for rule in [
            "$DEPLOY == \"yes\"",
            "$CI_COMMIT_BRANCH != \"main\"",
            "$CI_COMMIT_TAG == null",
            "($CI_COMMIT_TAG || $CI_COMMIT_BRANCH) && $CI_COMMIT_BRANCH",
            "$CI_COMMIT_BRANCH == \"main\" && $X",
            "$CI_COMMIT_BRANCH == \"$OTHER\"",
        ] {
            let job = format!("rules:\n  - if: '{rule}'");
            assert_eq!(words(&job), ["depends on rules"], "{rule}");
        }
        assert_eq!(
            words("rules:\n  - !reference [.x, rules]"),
            ["depends on rules"]
        );
    }
}
