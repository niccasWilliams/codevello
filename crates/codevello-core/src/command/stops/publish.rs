//! Tools that publish, deploy or change something on other machines.

use super::line::{Known, Word};
use super::{stop, Outcome};

/// What such tools may do unasked: look at things, and build and try them here.
#[rustfmt::skip]
const LOOKS: &[(&[&str], &[&str])] = &[
    (&["gh", "hub", "glab"], &[
        "auth", "browse", "completion", "help", "search", "status", "version", "--version", "--help",
    ]),
    (&["terraform", "tofu", "terragrunt"], &[
        "console", "fmt", "get", "graph", "hclfmt", "init", "metadata", "modules", "output", "plan",
        "providers", "show", "test", "validate", "version", "-version", "--version", "-help", "--help",
    ]),
    (&["kubectl", "oc", "k3s", "kubectx", "kubens"], &[
        "api-resources", "api-versions", "cluster-info", "describe", "diff", "events", "explain", "get",
        "kustomize", "logs", "options", "port-forward", "top", "version", "wait", "--help", "help",
    ]),
    (&["helm", "helmfile"], &[
        "completion", "create", "dep", "dependency", "diff", "env", "get", "help", "history", "lint", "list",
        "ls", "package", "pull", "repo", "search", "show", "status", "template", "test", "verify", "version",
        "--help",
    ]),
    (&["vercel", "netlify", "railway", "fly", "flyctl", "heroku", "wrangler", "firebase", "supabase", "serverless",
       "sls", "cdk", "sam", "amplify", "pulumi", "eb", "render", "kamal", "cap", "doctl", "hcloud", "cf", "eas",
       "now", "surge", "dokku", "copilot", "argocd", "flux", "skaffold"], &[
        "build", "check", "config:get", "describe", "dev", "diff", "docs", "doctor", "emulators:exec",
        "emulators:start", "get", "help", "info", "inspect", "lint", "list", "local", "log", "logs", "ls",
        "package", "plan", "preview", "ps", "release:list", "start", "status", "synth", "tail", "test",
        "types", "validate", "version", "whoami", "--version", "--help",
    ]),
];
/// Commands of `gh` and `glab` that work on something and are told how in a second word.
const FORGE_LOOKS: &[&str] = &[
    "checkout",
    "checks",
    "clone",
    "diff",
    "download",
    "get",
    "issues",
    "lint",
    "list",
    "ls",
    "status",
    "trace",
    "view",
    "watch",
    "ci-lint",
    "ready-status",
];
/// Words of the large cloud tools that only look.
const CLOUD_LOOKS: &[&str] = &[
    "describe",
    "filter-log-events",
    "get",
    "help",
    "info",
    "list",
    "ls",
    "logs",
    "read",
    "show",
    "tail",
    "version",
    "wait",
    "--version",
    "get-caller-identity",
];
/// Tools with no use but publishing or deploying.
const ONLY_PUBLISH: &[&str] = &[
    "ansible",
    "ansible-playbook",
    "bumpp",
    "capistrano",
    "electron-publish",
    "fastlane",
    "gh-pages",
    "jreleaser",
    "np",
    "release-it",
    "semantic-release",
    "twine",
];
/// Words in the name of a script or a build target.
const TELLING: &[&str] = &[
    "deploy",
    "deploys",
    "destroy",
    "publish",
    "push",
    "release",
    "ship",
    "undeploy",
    "unpublish",
];

/// Whether the name of a script or target says that it publishes or deploys.
pub(super) fn telling(name: &str) -> Outcome {
    let mut words = String::new();
    let mut lower = false;
    for c in name.chars() {
        if !c.is_ascii_alphanumeric() || (c.is_ascii_uppercase() && lower) {
            words.push(' ');
        }
        lower = c.is_ascii_lowercase();
        if c.is_ascii_alphanumeric() {
            words.push(c.to_ascii_lowercase());
        }
    }
    // `assembleRelease` builds a variant, `release` and `docs:release` do more.
    if name == "uploadArchives" {
        return stop("`uploadArchives` publishes");
    }
    let builds = |word: &str| {
        word == "release"
            && !name
                .to_lowercase()
                .split(|c: char| !c.is_alphanumeric())
                .any(|part| part == word)
    };
    if words
        .split(' ')
        .any(|word| TELLING.contains(&word) && !builds(word))
    {
        return stop(format!("`{name}` sounds like publishing or deploying"));
    }
    Ok(())
}

/// Whether `name` is judged here at all.
pub(super) fn is_known(name: &str) -> bool {
    ONLY_PUBLISH.contains(&name)
        || matches!(
            name,
            "aws" | "gcloud" | "az" | "gsutil" | "lerna" | "goreleaser" | "changeset"
        )
        || LOOKS.iter().any(|(names, _)| names.contains(&name))
}

/// Judges a tool of this kind. `None` for any other program.
pub(super) fn judge(name: &str, arguments: &[Word]) -> Option<Outcome> {
    if !is_known(name) {
        return None;
    }
    let changes = |what: &str| {
        let what = format!("{name} {what}");
        stop(format!(
            "`{}` can publish, deploy or change something elsewhere",
            what.trim_end()
        ))
    };
    if arguments
        .iter()
        .any(|word| word.known != Known::Exactly && !word.quoted)
    {
        return Some(changes(""));
    }
    let texts: Vec<&str> = arguments.iter().map(|word| word.text.as_str()).collect();
    if let [] | ["--version" | "--help" | "-h" | "-v"] = texts.as_slice() {
        // `vercel` alone deploys.
        let bare = texts.is_empty() && matches!(name, "vercel" | "now" | "surge" | "np");
        return Some(
            if bare || ONLY_PUBLISH.contains(&name) && texts.is_empty() {
                changes("")
            } else {
                Ok(())
            },
        );
    }
    // `kubectl -n x get pods`: the name of a namespace is no command.
    let named = |at: usize| {
        let before = at.checked_sub(1).map_or("", |at| texts[at]);
        matches!(name, "kubectl" | "oc" | "helm")
            && matches!(
                before,
                "-n" | "--namespace" | "--context" | "--kube-context" | "--kubeconfig"
            )
    };
    let words: Vec<&str> = (0..texts.len())
        .filter(|at| !texts[*at].starts_with('-') && !named(*at))
        .map(|at| texts[at])
        .collect();
    let first = words.first().copied().unwrap_or(texts[0]);
    let second = words.get(1).copied().unwrap_or_default();
    let allowed = match name {
        "twine" => first == "check",
        "ansible-playbook" => texts
            .iter()
            .any(|text| matches!(*text, "--syntax-check" | "--list-tasks" | "--list-hosts")),
        "lerna" => !words.iter().any(|w| matches!(*w, "publish" | "version")),
        "changeset" => !words.iter().any(|w| matches!(*w, "publish" | "tag")),
        "goreleaser" => first != "release" || texts.contains(&"--snapshot"),
        "gh" | "hub" | "glab" => forge(first, second, &texts),
        "aws" | "gcloud" | "az" | "gsutil" => {
            words.iter().any(|word| {
                let read = |look: &&str| word == look || word.starts_with(&format!("{look}-"));
                CLOUD_LOOKS.iter().any(read)
            }) && !changing(&words)
        }
        _ if ONLY_PUBLISH.contains(&name) || texts.contains(&"--prod") => false,
        _ => {
            let looks = LOOKS.iter().find(|(names, _)| names.contains(&name));
            let looks = looks.map_or(&[][..], |(_, looks)| looks);
            let grouped = match (name, first) {
                ("kubectl" | "oc", "config") => {
                    matches!(second, "view" | "current-context" | "get-contexts")
                }
                ("kubectl" | "oc", "auth") => second == "can-i",
                ("kubectl" | "oc", _)
                    if texts
                        .iter()
                        .any(|text| matches!(*text, "--dry-run=client" | "--dry-run=server")) =>
                {
                    true
                }
                ("terraform" | "tofu" | "terragrunt", "state" | "workspace") => {
                    matches!(second, "list" | "show" | "select" | "new" | "pull")
                }
                _ => false,
            };
            // The command comes first; in front of it can only be the value of an option.
            grouped || (looks.contains(&first) && (!changing(&words) || looks_first(&texts, first)))
        }
    };
    Some(if allowed { Ok(()) } else { changes(first) })
}

/// Whether the command stands in front of every option, so that nothing else can be it.
fn looks_first(texts: &[&str], first: &str) -> bool {
    texts.first() == Some(&first)
}

fn changing(words: &[&str]) -> bool {
    let verbs = [
        "add",
        "apply",
        "attach",
        "cancel",
        "copy",
        "cp",
        "create",
        "delete",
        "deploy",
        "destroy",
        "import",
        "invoke",
        "modify",
        "mv",
        "publish",
        "put",
        "rb",
        "reboot",
        "remove",
        "restart",
        "rm",
        "run",
        "scale",
        "set",
        "start",
        "stop",
        "sync",
        "terminate",
        "up",
        "update",
        "upgrade",
        "upload",
    ];
    words.iter().any(|word| {
        let verb = word.split('-').next().unwrap_or(word);
        verbs.contains(&verb)
    })
}

/// `gh pr view` looks, `gh pr merge` does not; `gh api` depends on its options.
fn forge(first: &str, second: &str, texts: &[&str]) -> bool {
    if first == "api" {
        let sends = |text: &&str| {
            [
                "-X",
                "--method",
                "-f",
                "-F",
                "--field",
                "--raw-field",
                "--input",
                "--form",
            ]
            .iter()
            .any(|option| text.starts_with(option))
        };
        return !texts.iter().any(sends);
    }
    if first == "auth" {
        return matches!(second, "status" | "login" | "");
    }
    let looks = LOOKS[0].1;
    // An option in front could make a value look like the command.
    texts.first() == Some(&first) && (looks.contains(&first) || FORGE_LOOKS.contains(&second))
}
