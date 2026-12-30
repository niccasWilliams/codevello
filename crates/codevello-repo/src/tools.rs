//! Tools a repository can be set up with: where each keeps its settings, and what they say.

use codevello_gitlab::view::shown;
use codevello_gitlab::yaml::{self, FileId, Node, Value};
use std::collections::BTreeMap;
use std::sync::Arc;
use toml::de::{DeTable, DeValue};
use toml::Spanned;

const MAX_SETTINGS: usize = 300;
const MAX_VALUE: usize = 200;

pub(crate) struct Tool {
    pub key: &'static str,
    pub name: &'static str,
    /// Where its settings may be; a name that ends with `*` is a beginning.
    files: &'static [&'static str],
    /// The table in `pyproject.toml`.
    table: Option<&'static str>,
    /// The field in `package.json`.
    field: Option<&'static str>,
    pub why: &'static str,
}

const SAME: &str = "Code looks and behaves the same everywhere.";
const VERSION: &str = "Everybody and every job works with the same version.";
const UPDATES: &str = "Updates come as merge requests instead of being forgotten.";
const COMMAND: &str = "The same commands work in every repository.";

const fn tool(
    key: &'static str,
    name: &'static str,
    files: &'static [&'static str],
    why: &'static str,
) -> Tool {
    Tool {
        key,
        name,
        files,
        table: None,
        field: None,
        why,
    }
}

pub(crate) const TOOLS: &[Tool] = &[
    tool("editorconfig", "EditorConfig", &[".editorconfig"], SAME),
    Tool {
        table: Some("ruff"),
        ..tool("ruff", "Ruff", &["ruff.toml", ".ruff.toml"], SAME)
    },
    Tool {
        table: Some("black"),
        ..tool("black", "Black", &[], SAME)
    },
    Tool {
        table: Some("mypy"),
        ..tool("mypy", "mypy", &["mypy.ini", ".mypy.ini"], SAME)
    },
    Tool {
        table: Some("pyright"),
        ..tool("pyright", "Pyright", &["pyrightconfig.json"], SAME)
    },
    Tool {
        table: Some("pytest"),
        ..tool("pytest", "pytest", &["pytest.toml", "pytest.ini"], SAME)
    },
    Tool {
        field: Some("eslintConfig"),
        ..tool("eslint", "ESLint", &["eslint.config.*", ".eslintrc*"], SAME)
    },
    Tool {
        field: Some("prettier"),
        ..tool(
            "prettier",
            "Prettier",
            &[".prettierrc*", "prettier.config.*"],
            SAME,
        )
    },
    tool("biome", "Biome", &["biome.json", "biome.jsonc"], SAME),
    tool("typescript", "TypeScript", &["tsconfig.json"], SAME),
    tool("golangci-lint", "golangci-lint", &[".golangci.*"], SAME),
    tool(
        "rustfmt",
        "rustfmt",
        &["rustfmt.toml", ".rustfmt.toml"],
        SAME,
    ),
    tool("clippy", "Clippy", &["clippy.toml", ".clippy.toml"], SAME),
    tool("tflint", "TFLint", &[".tflint.hcl"], SAME),
    tool(
        "terraform-docs",
        "terraform-docs",
        &[".terraform-docs.yml"],
        SAME,
    ),
    tool("yamllint", "yamllint", &[".yamllint", ".yamllint.*"], SAME),
    tool("hadolint", "Hadolint", &[".hadolint.y*"], SAME),
    tool("markdownlint", "markdownlint", &[".markdownlint*"], SAME),
    tool(
        "commitlint",
        "commitlint",
        &["commitlint.config.*", ".commitlintrc*"],
        SAME,
    ),
    tool(
        "pre-commit",
        "pre-commit",
        &[".pre-commit-config.yaml"],
        "Mistakes are found before they are committed.",
    ),
    tool(
        "renovate",
        "Renovate",
        &["renovate.json*", ".renovaterc*"],
        UPDATES,
    ),
    Tool {
        field: Some("release"),
        ..tool(
            "semantic-release",
            "semantic-release",
            &[".releaserc*", "release.config.*"],
            "Versions are counted the same way everywhere.",
        )
    },
    tool("make", "Make", &["Makefile"], COMMAND),
    tool("just", "just", &["justfile", "Justfile"], COMMAND),
    tool("task", "Task", &["Taskfile.y*"], COMMAND),
    tool(
        "python-version",
        "The Python version",
        &[".python-version"],
        VERSION,
    ),
    tool(
        "node-version",
        "The Node.js version",
        &[".nvmrc", ".node-version"],
        VERSION,
    ),
    tool(
        "terraform-version",
        "The Terraform version",
        &[".terraform-version"],
        VERSION,
    ),
];

/// The settings by their dotted name, as they may be shown, each with its line.
pub(crate) type Settings = BTreeMap<String, (String, usize)>;

impl Tool {
    /// The one of `names`, the files at the top of a repository, that is about this tool.
    pub fn file<'a>(&self, names: &'a [String]) -> Option<&'a String> {
        let fits = |name: &String, known: &str| match known.strip_suffix('*') {
            Some(start) => name.starts_with(start),
            None => name == known,
        };
        let mut known = self.files.iter();
        known.find_map(|known| names.iter().find(|name| fits(name, known)))
    }

    /// What `pyproject.toml` says about the tool.
    pub fn in_pyproject(&self, text: &str) -> Option<Settings> {
        let document = DeTable::parse(text).ok()?;
        let tools = document.get_ref().get("tool")?.get_ref().as_table()?;
        let table = tools.get(self.table?)?;
        let mut settings = Settings::new();
        flat_toml(text, String::new(), table, &mut settings);
        Some(settings)
    }

    /// What `package.json` says about it.
    pub fn in_package(&self, text: &str) -> Option<Settings> {
        let parsed = yaml::parse(text, FileId::default());
        let node = parsed.documents.first()?.get(self.field?)?;
        let mut settings = Settings::new();
        flat_yaml(text, String::new(), node, &mut settings);
        Some(settings)
    }
}

fn line_of(text: &str, at: usize) -> usize {
    let before = text.get(..at).unwrap_or(text);
    before.matches('\n').count() + 1
}

fn add(settings: &mut Settings, name: String, value: &str, line: usize) {
    if settings.len() < MAX_SETTINGS {
        let value: String = value.chars().take(MAX_VALUE).collect();
        let value = shown(&name, &value);
        settings.insert(name, (value, line));
    }
}

fn below(prefix: &str, key: &str) -> String {
    if prefix.is_empty() {
        key.to_owned()
    } else {
        format!("{prefix}.{key}")
    }
}

/// Entries of a list in an order of their own: `[a, b]` and `[b, a]` mean the same to these tools.
fn joined(mut items: Vec<String>) -> String {
    items.sort();
    items.join(", ")
}

pub(crate) fn flat_toml(
    text: &str,
    name: String,
    value: &Spanned<DeValue>,
    settings: &mut Settings,
) {
    let line = line_of(text, value.span().start);
    let plain = |value: &DeValue| match value {
        DeValue::String(text) => Some(text.to_string()),
        DeValue::Integer(number) => Some(number.to_string()),
        DeValue::Float(number) => Some(number.to_string()),
        DeValue::Boolean(is) => Some(is.to_string()),
        DeValue::Datetime(time) => Some(time.to_string()),
        _ => None,
    };
    match value.get_ref() {
        DeValue::Table(table) => {
            for (key, value) in table {
                flat_toml(text, below(&name, key.get_ref()), value, settings);
            }
        }
        DeValue::Array(items) => {
            let words = items.iter().filter_map(|item| plain(item.get_ref()));
            add(settings, name, &joined(words.collect()), line);
        }
        value => {
            if let Some(word) = plain(value) {
                add(settings, name, &word, line);
            }
        }
    }
}

fn flat_yaml(text: &str, name: String, node: &Arc<Node>, settings: &mut Settings) {
    let line = line_of(text, node.span.start);
    match &node.value {
        Value::Map(map) => {
            for entry in map {
                flat_yaml(text, below(&name, &entry.key), &entry.value, settings);
            }
        }
        Value::Seq(items) => {
            let mut words = Vec::new();
            for (at, item) in items.iter().enumerate() {
                match item.text() {
                    Some(word) => words.push(word.to_owned()),
                    None => flat_yaml(text, format!("{name}[{at}]"), item, settings),
                }
            }
            if !words.is_empty() {
                add(settings, name, &joined(words), line);
            }
        }
        Value::Scalar(scalar) => add(settings, name, &scalar.text, line),
        Value::Null => {}
    }
}

/// `[section]` and `key = value`, as `.editorconfig` and Python's own files have it.
fn flat_ini(text: &str) -> Settings {
    let mut settings = Settings::new();
    let mut section = String::new();
    for (number, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.starts_with(['#', ';']) {
            continue;
        }
        if let Some(name) = line
            .strip_prefix('[')
            .and_then(|line| line.strip_suffix(']'))
        {
            name.clone_into(&mut section);
        } else if let Some((key, value)) = line.split_once('=') {
            let name = below(&section, key.trim());
            add(&mut settings, name, value.trim(), number + 1);
        }
    }
    settings
}

/// What the file at `path` sets. `None` where it is a program or in no form that is known here:
/// then only that it is there can be compared.
pub(crate) fn settings(path: &str, text: &str) -> Option<Settings> {
    let name = path.rsplit('/').next().unwrap_or(path);
    let end = name.rsplit_once('.').map_or("", |(_, end)| end);
    match end {
        "toml" => {
            let document = DeTable::parse(text).ok()?;
            let mut settings = Settings::new();
            for (key, value) in document.get_ref() {
                flat_toml(text, key.get_ref().to_string(), value, &mut settings);
            }
            Some(settings)
        }
        "ini" | "editorconfig" => Some(flat_ini(text)),
        "python-version" | "nvmrc" | "node-version" | "terraform-version" => {
            let mut settings = Settings::new();
            let version = text.lines().map(str::trim).find(|line| !line.is_empty())?;
            add(&mut settings, "version".to_owned(), version, 1);
            Some(settings)
        }
        "json" | "yaml" | "yml" | "prettierrc" | "eslintrc" | "releaserc" | "renovaterc"
        | "yamllint" | "commitlintrc" => {
            let parsed = yaml::parse(text, FileId::default());
            // JSON with comments is none, and half of what it says would be misleading.
            let is_json = end == "json" || text.trim_start().starts_with('{');
            let is_broken = is_json && serde_json::from_str::<serde_json::Value>(text).is_err();
            if is_broken || !parsed.issues.is_empty() {
                return None;
            }
            let mut settings = Settings::new();
            flat_yaml(
                text,
                String::new(),
                parsed.documents.first()?,
                &mut settings,
            );
            Some(settings)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_mean_the_same_however_they_are_written() {
        let one = settings(
            "ruff.toml",
            "line-length = 120\n[lint]\nselect = [\"E\", \"F\"]\n",
        );
        let two = settings(
            "ruff.toml",
            "# ours\nlint.select = ['F', 'E']\nline-length=120\n",
        );
        let words = |settings: Option<Settings>| {
            let settings = settings.unwrap().into_iter();
            settings
                .map(|(name, (value, _))| (name, value))
                .collect::<Vec<_>>()
        };
        let one = words(one);
        assert_eq!(one, words(two));
        assert_eq!(one[1], ("lint.select".to_owned(), "E, F".to_owned()));
        let table = "[project]\nname = 'x'\n[tool.ruff]\nline-length = 120\n";
        let ruff = TOOLS.iter().find(|tool| tool.key == "ruff").unwrap();
        assert_eq!(
            ruff.in_pyproject(table).unwrap()["line-length"],
            ("120".to_owned(), 4)
        );
        let ini = settings(".editorconfig", "root = true\n[*]\nindent_size = 4\n").unwrap();
        assert_eq!(ini["*.indent_size"], ("4".to_owned(), 3));
        assert_eq!(settings("eslint.config.js", "export default []"), None);
        assert_eq!(settings("tsconfig.json", "{ // strict\n \"a\": 1 }"), None);
    }

    #[test]
    fn a_credential_in_the_settings_is_not_read_out() {
        let text = "{\"hostRules\": [{\"token\": \"abc123\"}], \"extends\": [\"config:base\"]}";
        let settings = settings("renovate.json", text).unwrap();
        assert!(!format!("{settings:?}").contains("abc123"), "{settings:?}");
        assert_eq!(settings["extends"].0, "config:base");
    }
}
