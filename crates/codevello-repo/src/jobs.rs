//! What a job is for, seen in what it runs and not in what it is called.

use codevello_gitlab::yaml::Node;
use regex::Regex;
use std::sync::{Arc, LazyLock};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum Purpose {
    Tests,
    Security,
    Lint,
    Types,
    Format,
    Validation,
    Release,
    Publish,
    Image,
    Deploy,
}

pub(crate) struct About {
    pub key: &'static str,
    /// `runs tests`, for a job.
    pub does: &'static str,
    /// What a repository has from it.
    pub why: &'static str,
}

impl Purpose {
    pub fn is_check(self) -> bool {
        self <= Self::Validation
    }

    pub fn about(self) -> About {
        let (key, does, why) = match self {
            Self::Tests => (
                "tests",
                "runs tests",
                "What breaks something is noticed before it is merged.",
            ),
            Self::Security => (
                "security",
                "looks for known weaknesses",
                "A dependency or a line with a known hole is found before it is delivered.",
            ),
            Self::Lint => (
                "lint",
                "looks for mistakes in the code",
                "Common mistakes are found without anybody reading for them.",
            ),
            Self::Types => (
                "types",
                "checks types",
                "Wrong calls are found without running the code.",
            ),
            Self::Format => (
                "format",
                "checks the formatting",
                "Nobody has to talk about formatting in a review.",
            ),
            Self::Validation => (
                "validation",
                "validates the configuration",
                "A broken configuration is found before it is used.",
            ),
            Self::Release => (
                "release",
                "makes a release",
                "Everybody sees what a version contains.",
            ),
            Self::Publish => (
                "publish",
                "publishes a version",
                "A version comes out the same way every time, and not from a laptop.",
            ),
            Self::Image => (
                "image",
                "builds an image",
                "The image is built the same way every time.",
            ),
            Self::Deploy => (
                "deploy",
                "deploys",
                "It is delivered the same way every time.",
            ),
        };
        About { key, does, why }
    }
}

/// Programs with one purpose. The first word of a line is not enough: they stand behind `uv run`,
/// `npx` or a path.
fn by_program(line: &str) -> Vec<Purpose> {
    static PROGRAMS: LazyLock<Vec<(Purpose, Regex)>> = LazyLock::new(|| {
        let all = [
            (
                Purpose::Tests,
                r"pytest|unittest|jest|vitest|phpunit|rspec|tox|(?:go|cargo|dotnet|terraform|tofu|npm|pnpm|yarn|bun)(?: run)? test|node --test|(?:mvnw?|gradlew?)\b[^\n;&|]* (?:test|verify|check)",
            ),
            (
                Purpose::Security,
                r"trivy|gitleaks|semgrep|bandit|pip-audit|(?:npm|pnpm|yarn|cargo) audit|cargo deny|snyk|grype|checkov|tfsec|govulncheck|osv-scanner",
            ),
            (
                Purpose::Format,
                r"(?:ruff|cargo|terraform|tofu|dotnet) (?:format|fmt)|black|prettier|gofmt|clang-format",
            ),
            (
                Purpose::Lint,
                r"ruff check|ruff \.|flake8|pylint|eslint|golangci-lint|cargo clippy|shellcheck|hadolint|yamllint|tflint|biome|helm lint|ansible-lint|markdownlint|stylelint",
            ),
            (Purpose::Types, r"mypy|pyright|vue-tsc|tsc"),
            (
                Purpose::Validation,
                r"(?:terraform|tofu) validate|kubeconform|kubeval",
            ),
            (
                Purpose::Release,
                r"release-cli|glab release|semantic-release",
            ),
            (
                Purpose::Publish,
                r"(?:npm|pnpm|yarn npm|yarn|uv|poetry|flit|hatch|pdm|cargo|lerna) publish|twine upload|nuget push|gem push|docker push",
            ),
            (
                Purpose::Image,
                r"(?:docker|podman)(?: buildx)? build|buildah|kaniko",
            ),
            (
                Purpose::Deploy,
                r"helm upgrade|kubectl apply|(?:terraform|tofu) apply|ansible-playbook",
            ),
        ];
        let compiled = all.into_iter().map(|(purpose, words)| {
            let pattern = format!(r"(?:^|[\s/;&|(])(?:{words})(?:$|[\s;&|)@:])");
            (purpose, Regex::new(&pattern).expect("the pattern is valid"))
        });
        compiled.collect()
    });
    let fitting = PROGRAMS.iter().filter(|(_, regex)| regex.is_match(line));
    fitting.map(|(purpose, _)| *purpose).collect()
}

/// A word in the name of a job, or of what `make`, `npm run` and the like are asked for.
fn by_word(name: &str) -> Vec<Purpose> {
    let words = name.split(|c: char| !c.is_ascii_alphanumeric());
    let found = words.filter_map(|word| {
        Some(match word.to_ascii_lowercase().as_str() {
            "test" | "tests" | "pytest" | "unit" | "unittest" | "unittests" => Purpose::Tests,
            "security" | "sast" | "audit" | "scan" | "secrets" => Purpose::Security,
            "lint" | "linter" | "linting" => Purpose::Lint,
            "types" | "typecheck" | "typing" | "mypy" => Purpose::Types,
            "format" | "formatting" | "fmt" => Purpose::Format,
            "validate" => Purpose::Validation,
            "release" => Purpose::Release,
            "publish" => Purpose::Publish,
            "deploy" => Purpose::Deploy,
            _ => return None,
        })
    });
    found.collect()
}

/// What a job is for, and whether what it runs shows it. Without, only its name says so.
pub(crate) fn purposes(name: &str, job: &Arc<Node>) -> Vec<(Purpose, bool)> {
    static RUNNER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?:^|[\s;&|])(?:make|just|task|nox -s|(?:npm|pnpm|yarn|bun) run)\s+([\w:.\-]+)",
        )
        .expect("the pattern is valid")
    });
    let mut found: Vec<(Purpose, bool)> = Vec::new();
    let mut add = |purposes: Vec<Purpose>, is_seen: bool| {
        for purpose in purposes {
            match found.iter_mut().find(|(known, _)| *known == purpose) {
                Some(known) => known.1 |= is_seen,
                None => found.push((purpose, is_seen)),
            }
        }
    };
    let lines = job.get("script").map(Node::items).unwrap_or_default();
    for line in lines.iter().filter_map(|line| line.text()) {
        add(by_program(line), true);
        for asked in RUNNER.captures_iter(line) {
            add(by_word(&asked[1]), false);
        }
    }
    if job.get("release").is_some_and(|node| !node.is_null()) {
        add(vec![Purpose::Release], true);
    }
    let environment = job.get("environment").filter(|node| !node.is_null());
    let ends = environment.and_then(|node| node.get("action")?.text());
    if environment.is_some() && !matches!(ends, Some("stop" | "prepare" | "verify" | "access")) {
        add(vec![Purpose::Deploy], true);
    }
    if found.is_empty() {
        for purpose in by_word(name) {
            if !found.contains(&(purpose, false)) {
                found.push((purpose, false));
            }
        }
    }
    found
}

/// Whether the pipeline goes on when the job fails, or waits for nobody to start it.
pub(crate) fn holds_nothing_up(job: &Arc<Node>) -> bool {
    let word = |key: &str| job.get(key).and_then(|node| node.text());
    word("allow_failure") == Some("true")
        || word("when") == Some("manual") && word("allow_failure") != Some("false")
}

#[cfg(test)]
mod tests {
    use super::*;
    use codevello_gitlab::yaml::{parse, FileId};

    fn of(name: &str, job: &str) -> Vec<(Purpose, bool)> {
        let parsed = parse(job, FileId::default());
        purposes(name, &parsed.documents[0])
    }

    #[test]
    fn a_job_is_what_it_runs() {
        for (name, script, expected) in [
            (
                "quality",
                "uv run ruff check src",
                vec![(Purpose::Lint, true)],
            ),
            ("a", "ruff format --check .", vec![(Purpose::Format, true)]),
            ("deploy", "pytest -q", vec![(Purpose::Tests, true)]),
            ("b", "npm run lint", vec![(Purpose::Lint, false)]),
            ("c", "make test", vec![(Purpose::Tests, false)]),
            ("unit-tests", "./run.sh", vec![(Purpose::Tests, false)]),
            ("d", "echo latest contest", vec![]),
            (
                "e",
                "./node_modules/.bin/tsc --noEmit",
                vec![(Purpose::Types, true)],
            ),
        ] {
            assert_eq!(
                of(name, &format!("script: ['{script}']")),
                expected,
                "{script}"
            );
        }
        assert_eq!(
            of("up", "{script: [./up], environment: production}"),
            [(Purpose::Deploy, true)]
        );
        assert_eq!(
            of(
                "down",
                "{script: [x], environment: {name: a, action: stop}}"
            ),
            []
        );
    }
}
