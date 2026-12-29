//! Tools that publish, deploy or change something on other machines.

use super::databases;
use super::line::{Known, Word};
use super::options::{base_name, commands, is_flag, read, rehearses, texts, Shape};
use super::{stop, Outcome, State};

/// A tool for something elsewhere, with what it may do unasked: look at things, and build and
/// try them here. `a b` allows only `b` behind `a`; `a *-b` any second word with that ending.
struct Tool {
    names: &'static [&'static str],
    looks: &'static [&'static str],
}

#[rustfmt::skip]
const TOOLS: &[Tool] = &[
    Tool { names: &["gh", "hub", "glab"], looks: &[
        "browse", "completion", "help", "search", "status", "version", "auth status", "auth login", "* checkout",
        "* checks", "* clone", "* diff", "* download", "* get", "* issues", "* lint", "* list", "* ls", "* status",
        "* trace", "* view", "* watch", "* verify", "* *-list", "* *-view", "ci ci-lint", "clone", "checkout",
    ] },
    Tool { names: &["terraform", "tofu"], looks: &[
        "console", "fmt", "get", "graph", "init", "metadata", "modules", "output", "plan", "providers", "show",
        "validate", "version", "state list", "state show", "state pull", "workspace list", "workspace show",
        "workspace select", "workspace new",
    ] },
    Tool { names: &["terragrunt"], looks: &[
        "graph", "graph-dependencies", "hclfmt", "hclvalidate", "init", "output", "output-all", "plan", "plan-all",
        "providers", "render", "render-json", "show", "validate", "validate-all", "validate-inputs", "version",
        "run-all plan", "run-all validate", "run-all output", "run-all init", "run-all show", "run plan",
        "run validate", "run output", "run init", "run show", "hcl fmt", "hcl format", "hcl validate", "find", "list",
        "dag graph", "state list", "state show",
    ] },
    Tool { names: &["kubectl", "oc", "k3s", "kubectx", "kubens"], looks: &[
        "api-resources", "api-versions", "cluster-info", "completion", "describe", "diff", "events", "explain",
        "get", "help", "kustomize", "logs", "options", "port-forward", "top", "version", "wait", "whoami",
        "auth can-i", "auth whoami", "config view", "config current-context", "config get-contexts",
        "config get-clusters", "rollout status", "rollout history", "plugin list",
    ] },
    Tool { names: &["helm", "helmfile"], looks: &[
        "build", "completion", "create", "dep", "dependency", "deps", "diff", "env", "get", "help", "history", "lint",
        "list", "ls", "package", "pull", "repo", "search", "show", "status", "template", "test", "verify", "version",
    ] },
    Tool { names: &["vercel", "now"], looks: &[
        "build", "dev", "env ls", "help", "inspect", "list", "login", "logs", "ls", "whoami", "domains ls",
        "project ls", "teams ls",
    ] },
    Tool { names: &["netlify"], looks: &[
        "build", "dev", "help", "login", "logs", "open", "serve", "status", "env:list", "sites:list",
        "functions:list", "functions:serve", "functions:create",
    ] },
    Tool { names: &["railway"], looks: &["docs", "help", "list", "login", "logs", "open", "status", "whoami"] },
    Tool { names: &["fly", "flyctl"], looks: &[
        "checks", "dashboard", "doctor", "help", "history", "info", "logs", "status", "version", "auth login",
        "auth whoami", "* list", "* ls", "* show", "* status", "config show", "config validate", "platform *",
    ] },
    Tool { names: &["heroku"], looks: &[
        "apps", "help", "local", "login", "logs", "ps", "releases", "status", "version", "config:get", "auth:whoami",
        "apps:info", "releases:info", "pg:info", "addons",
    ] },
    Tool { names: &["wrangler"], looks: &[
        "check", "dev", "docs", "help", "init", "login", "tail", "types", "whoami", "pages dev", "* list", "* info",
        "deployments status", "deployments view", "versions view", "d1 migrations",
    ] },
    Tool { names: &["firebase"], looks: &[
        "emulators:exec", "emulators:start", "help", "init", "login", "login:list", "projects:list", "apps:list",
        "serve", "functions:shell", "functions:log", "use",
    ] },
    Tool { names: &["supabase"], looks: &[
        "completion", "gen", "help", "init", "login", "services", "start", "status", "stop", "db diff", "db lint",
        "db start", "db dump", "functions list", "functions new", "functions serve", "migration list",
        "migration new", "projects list", "test",
    ] },
    Tool { names: &["serverless", "sls"], looks: &["help", "info", "logs", "offline", "package", "print"] },
    Tool { names: &["cdk", "cdktf"], looks: &[
        "context", "diff", "docs", "doctor", "get", "init", "list", "ls", "metadata", "notices", "output", "provider",
        "synth", "synthesize", "version",
    ] },
    Tool { names: &["sam"], looks: &["build", "docs", "init", "list", "local", "logs", "validate"] },
    Tool { names: &["pulumi"], looks: &[
        "about", "config get", "help", "logs", "new", "preview", "stack ls", "stack output", "stack select", "version",
        "whoami", "login",
    ] },
    Tool { names: &["sst"], looks: &["diff", "version", "init", "types"] },
    Tool { names: &["azd"], looks: &[
        "auth", "config", "env list", "env get-values", "env get-value", "env new", "env select", "init", "monitor",
        "package", "restore", "show", "template", "version",
    ] },
    Tool { names: &["eksctl"], looks: &["completion", "get", "info", "version", "utils describe-stacks"] },
    Tool { names: &["packer"], looks: &["console", "fmt", "init", "inspect", "plugins", "validate", "version"] },
    Tool { names: &["nomad"], looks: &[
        "plan", "status", "ui", "validate", "version", "alloc logs", "alloc status", "job history", "job inspect",
        "job plan", "job status", "job validate", "node status", "server members",
    ] },
    Tool { names: &["vault"], looks: &[
        "list", "login", "path-help", "read", "status", "version", "kv get", "kv list", "token lookup",
    ] },
    Tool { names: &["consul"], looks: &[
        "catalog", "info", "members", "monitor", "validate", "version", "kv get", "kv export",
    ] },
    Tool { names: &["argocd", "doctl", "hcloud"], looks: &["login", "context", "version", "help"] },
    Tool { names: &["flux"], looks: &["check", "diff", "events", "get", "logs", "stats", "trace", "tree", "version"] },
    Tool { names: &["skaffold"], looks: &["config", "diagnose", "init", "render", "schema", "version"] },
    Tool { names: &["kamal", "cap", "eb", "cf", "copilot", "amplify", "render", "eas", "dokku", "surge"], looks: &[
        "config", "details", "docs", "help", "list", "logs", "status", "version", "whoami", "apps", "init",
    ] },
    Tool { names: &["ko"], looks: &["deps", "help", "login", "version"] },
    Tool { names: &["ansible", "ansible-playbook", "capistrano", "bumpp", "electron-publish", "fastlane", "gh-pages",
        "jreleaser", "np", "release-it", "semantic-release", "twine", "goreleaser", "changeset", "lerna", "aws",
        "gcloud", "az", "gsutil"], looks: &[] },
];

/// Options in front of the command of such a tool that take a value.
#[rustfmt::skip]
const FRONT: Shape = Shape {
    letters: "nsRcaCtpe",
    longs: &[
        "--app", "--as", "--as-group", "--ca-bundle", "--cli-read-timeout", "--cluster", "--config", "--context",
        "--cwd", "--endpoint-url", "--env", "--environment", "--file", "--hostname", "--kube-context", "--kubeconfig",
        "--log-level", "--name", "--namespace", "--output", "--profile", "--project", "--project-ref", "--query",
        "--region", "--repo", "--scope", "--server", "--stack", "--subscription", "--token", "--user", "--workdir",
        "--account", "--format", "--verbosity", "--stage", "--group", "--resource-group", "--address",
    ],
};
const FRONT_ALONE: &[&str] = &["--no-cli-pager", "--non-interactive", "--all", "--no-pager"];

/// Words of the large cloud tools that only look, also as the first part of a word.
#[rustfmt::skip]
const CLOUD_LOOKS: &[&str] = &[
    "describe", "download", "estimate", "exists", "filter", "get", "head", "help", "info", "list", "lookup", "ls", "logs",
    "query", "read", "scan", "search", "select", "show", "simulate", "tail", "validate", "version", "wait", "what-if",
];
/// Commands of theirs with which somebody only says who they are and what they work on.
#[rustfmt::skip]
const CLOUD_LOGINS: &[&str] = &[
    "account set", "auth application-default login", "auth list", "auth login", "auth logout", "aks get-credentials",
    "acr login", "config get-value", "config list", "config set", "configure", "container clusters get-credentials",
    "eks update-kubeconfig", "login", "logout", "sso login", "sso logout", "sts assume-role",
    "auth configure-docker", "context", "bicep build", "bicep lint",
];
/// What the things are called that those tools work on. One of these is no command.
#[rustfmt::skip]
const CLOUD_NOUNS: &[&str] = &[
    "accounts", "alpha", "app", "apps", "artifacts", "backends", "beta", "billing", "bq", "builds", "buckets",
    "certificate", "cluster", "clusters", "compute", "config", "configurations", "container", "containers", "databases",
    "deployments", "disks", "dns", "docker", "domain", "domains", "droplet", "endpoints", "eventarc", "firewall",
    "firewall-rules", "floating-ip", "folders", "forwarding-rules", "functions", "gke", "iam", "image", "images",
    "instance-groups", "instance-templates", "instances", "jobs", "k8s", "keyrings", "keys", "kms", "kubernetes",
    "load-balancer", "location", "locations", "logging", "machine-types", "managed", "managed-zones", "metrics",
    "monitoring", "network", "networks", "node-pool", "node-pools", "objects", "operations", "organizations",
    "packages", "placement-group", "policies", "proj", "projects", "pubsub", "queues", "quotas", "record-sets",
    "records", "redis", "regions", "registries", "registry", "releases", "repo", "repositories", "revisions",
    "roles", "routers", "run", "scheduler", "secrets", "server", "server-type", "service-accounts", "services",
    "snapshot", "snapshots", "spanner", "sql", "ssh-key", "storage", "subnets", "subscriptions", "tags", "tasks",
    "topics", "triggers", "users", "versions", "volume", "workflows", "zones",
];

/// Words in the name of a script or a build target.
#[rustfmt::skip]
const TELLING: &[&str] = &[
    "deploy", "deploys", "destroy", "publish", "push", "release", "ship", "undeploy", "unpublish",
];
/// Words that say, in front, that a script only looks whether something is right.
#[rustfmt::skip]
const CHECKS: &[&str] = &["check", "is", "jest", "lint", "spec", "test", "tests", "validate", "verify", "vitest"];

/// The words of a name in small letters: `publishToMavenLocal`, `tf-apply`, `db:reset`.
fn words_of(name: &str) -> Vec<String> {
    let mut words = vec![String::new()];
    let mut lower = false;
    for c in name.chars() {
        let cuts = !c.is_ascii_alphanumeric() || (c.is_ascii_uppercase() && lower);
        if cuts && words.last().is_some_and(|word| !word.is_empty()) {
            words.push(String::new());
        }
        lower = c.is_ascii_lowercase();
        if let Some(word) = words.last_mut().filter(|_| c.is_ascii_alphanumeric()) {
            word.push(c.to_ascii_lowercase());
        }
    }
    words.retain(|word| !word.is_empty());
    words
}

/// Whether the name of a script says that it only checks something.
pub(super) fn is_check(name: &str) -> bool {
    let words = words_of(name);
    let checks = words
        .first()
        .is_some_and(|word| CHECKS.contains(&word.as_str()));
    let tries = words.first().is_some_and(|word| word.starts_with("test"));
    // `test-deploy` may well be a deployment.
    checks
        && !(tries
            && words
                .iter()
                .any(|w| matches!(w.as_str(), "deploy" | "destroy")))
}

/// Whether a word is one that says it, and nothing else.
pub(super) fn is_telling(word: &str) -> bool {
    word == "apply" || TELLING.contains(&word)
}

/// Stops if the name of a script or target says that it publishes, deploys or empties a database.
pub(super) fn telling(name: &str) -> Outcome {
    let base = base_name(name);
    let base = match base.rsplit_once('.') {
        Some((stem, ending))
            if !stem.is_empty()
                && [
                    "bash", "bat", "cjs", "cmd", "fish", "go", "js", "jsx", "kts", "lua", "mjs",
                    "mts", "php", "pl", "ps1", "py", "rb", "rs", "sh", "ts", "tsx", "zsh", "yml",
                    "yaml", "json",
                ]
                .contains(&ending) =>
        {
            stem
        }
        _ => base,
    };
    if is_check(base) {
        return Ok(());
    }
    let words = words_of(base);
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    if databases::name_loses(&words) {
        return stop(format!("`{base}` sounds like emptying a database"));
    }
    if words.concat() == "uploadarchives" {
        return stop("`uploadArchives` publishes");
    }
    // `publishToMavenLocal` stays on this machine, and `release:notes` is a text.
    let local = words.ends_with(&["maven", "local"]);
    let writes = words
        .iter()
        .any(|word| matches!(*word, "notes" | "changelog" | "candidate"));
    let builds = matches!(
        words.first(),
        Some(&("build" | "bundle" | "compile" | "assemble" | "package"))
    );
    let says = |word: &&str| {
        TELLING.contains(word) && !(*word == "release" && (writes || builds || is_camel(base)))
    };
    let infrastructure = [
        "infra",
        "k8s",
        "kube",
        "plan",
        "prod",
        "production",
        "staging",
        "stack",
        "terraform",
        "tf",
    ];
    let applies = words.contains(&"apply")
        && (words.len() == 1 || words.iter().any(|word| infrastructure.contains(word)));
    if !local && (applies || words.iter().any(says)) {
        return stop(format!("`{base}` sounds like publishing or deploying"));
    }
    Ok(())
}

/// `assembleRelease` builds a variant, while `release` and `docs:release` do more.
fn is_camel(name: &str) -> bool {
    let mut parts = name.split(|c: char| !c.is_alphanumeric());
    !parts.any(|part| part.eq_ignore_ascii_case("release"))
}

/// Whether `name` is judged here at all.
pub(super) fn is_known(name: &str) -> bool {
    TOOLS.iter().any(|tool| tool.names.contains(&name))
}

/// Judges a tool of this kind. `None` for any other program.
pub(super) fn judge(name: &str, arguments: &[Word]) -> Option<Outcome> {
    let tool = TOOLS.iter().find(|tool| tool.names.contains(&name))?;
    let changes = |what: &str| {
        let what = format!("{name} {what}");
        stop(format!(
            "`{}` can publish, deploy or change something elsewhere",
            what.trim_end()
        ))
    };
    let given = texts(arguments);
    match given.as_slice() {
        // Alone, these begin right away.
        [] if matches!(
            name,
            "vercel"
                | "now"
                | "surge"
                | "np"
                | "bumpp"
                | "gh-pages"
                | "release-it"
                | "semantic-release"
                | "electron-publish"
                | "fastlane"
                | "capistrano"
                | "lerna"
        ) =>
        {
            return Some(changes(""));
        }
        ["version" | "help"] if name != "lerna" => return Some(Ok(())),
        [] | ["--version" | "--help" | "-h" | "-v" | "-V" | "-version" | "-help"] => {
            return Some(Ok(()));
        }
        [.., "--help"] => return Some(Ok(())),
        _ => {}
    }
    if name == "changeset" {
        let sends = given.iter().any(|word| matches!(*word, "publish" | "tag"));
        return Some(if sends { changes(given[0]) } else { Ok(()) });
    }
    let places: Vec<usize> = commands(arguments, FRONT, FRONT_ALONE);
    let first = places.first().map_or("", |at| given[*at]);
    let allowed = match name {
        "twine" => first == "check",
        "ansible-playbook" => given
            .iter()
            .any(|text| matches!(*text, "--syntax-check" | "--list-tasks" | "--list-hosts")),
        "lerna" => !given.iter().any(|w| matches!(*w, "publish" | "version")),
        "goreleaser" => {
            matches!(
                first,
                "build" | "check" | "healthcheck" | "init" | "jsonschema"
            ) || given.contains(&"--snapshot")
        }
        "release-it" | "semantic-release" => rehearses(arguments),
        "aws" | "gcloud" | "az" | "gsutil" => cloud(name, arguments),
        _ => {
            let allowed = |at: &usize| tool_looks(tool, name, &arguments[*at..]);
            !places.is_empty() && places.iter().all(allowed)
        }
    };
    let allowed = allowed && !goes_further(name, &given);
    Some(if allowed { Ok(()) } else { changes(first) })
}

/// Options that make more of a command that otherwise only looks.
fn goes_further(name: &str, texts: &[&str]) -> bool {
    let has = |signs: &[&str]| {
        texts
            .iter()
            .any(|text| signs.iter().any(|sign| text.starts_with(sign)))
    };
    match name {
        "terraform" | "tofu" | "terragrunt" => has(&[
            "-migrate-state",
            "-force-copy",
            "--migrate-state",
            "--force-copy",
        ]),
        "gh" | "glab" | "hub" => false,
        "kubectl" | "oc" => has(&["--raw"]) && has(&["-X", "--method"]),
        _ => has(&["--prod"]),
    }
}

fn tool_looks(tool: &Tool, name: &str, words: &[Word]) -> bool {
    let Some((first, rest)) = words.split_first() else {
        return false;
    };
    if !first.is_exact() {
        return false;
    }
    let text = first.text.as_str();
    let given = texts(rest);
    if matches!(name, "gh" | "glab" | "hub") && text == "api" {
        return reads_api(&given);
    }
    let rehearses = match name {
        "kubectl" | "oc" => given
            .iter()
            .any(|text| matches!(*text, "--dry-run=client" | "--dry-run=server")),
        "helm" => given.contains(&"--dry-run"),
        "wrangler" => {
            // The database on this machine; what it is told to do is looked at elsewhere.
            text == "d1"
                && given.contains(&"--local")
                && given
                    .windows(2)
                    .all(|two| two[0] != "--command" || databases::loses(two[1]).is_none())
        }
        "ko" => given
            .iter()
            .any(|text| matches!(*text, "--local" | "-L" | "--push=false")),
        _ => false,
    };
    if rehearses {
        return true;
    }
    if tool.looks.contains(&text) {
        return true;
    }
    if matches!(name, "argocd" | "doctl" | "hcloud") {
        return nouns_then_look(words);
    }
    let groups = tool.looks.iter().filter_map(|look| look.split_once(' '));
    let seconds: Vec<&str> = groups
        .filter(|(group, _)| *group == "*" || *group == text)
        .map(|(_, second)| second)
        .collect();
    let places = commands(rest, FRONT, FRONT_ALONE);
    !places.is_empty()
        && places.iter().all(|at| {
            let second = &rest[*at];
            second.is_exact()
                && seconds.iter().any(|known| match known.strip_prefix('*') {
                    Some(ending) => second.text.ends_with(ending),
                    None => *known == second.text,
                })
        })
}

fn reads_api(texts: &[&str]) -> bool {
    let sends = [
        "-X",
        "--method",
        "-f",
        "-F",
        "--field",
        "--raw-field",
        "--input",
        "--form",
    ];
    let methods = texts
        .iter()
        .filter(|text| text.starts_with("-X") || text.starts_with("--method"));
    if methods.count() == 1
        && texts
            .windows(2)
            .any(|two| matches!(two, ["-X" | "--method", "GET"]))
    {
        return true;
    }
    !texts
        .iter()
        .any(|text| sends.iter().any(|option| text.starts_with(option)))
}

fn looks_word(word: &str) -> bool {
    CLOUD_LOOKS.iter().any(|look| {
        word.strip_prefix(look)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
    })
}

/// `gcloud compute instances list x`: names of things, then the word that decides.
fn nouns_then_look(words: &[Word]) -> bool {
    let deciding = words
        .iter()
        .take_while(|word| word.is_exact() && !is_flag(word))
        .find(|word| !CLOUD_NOUNS.contains(&word.text.as_str()));
    deciding.is_some_and(|word| looks_word(&word.text))
}

fn cloud(name: &str, arguments: &[Word]) -> bool {
    commands(arguments, FRONT, FRONT_ALONE).iter().all(|at| {
        let words = &arguments[*at..];
        let lead: Vec<&str> = words
            .iter()
            .take_while(|word| word.is_exact() && !is_flag(word))
            .map(|word| word.text.as_str())
            .collect();
        let line = lead.join(" ");
        let logs_in = CLOUD_LOGINS
            .iter()
            .any(|known| line == *known || line.starts_with(&format!("{known} ")));
        if logs_in || lead.first() == Some(&"help") {
            return true;
        }
        match (name, lead.as_slice()) {
            ("aws", [_, verb, ..]) => looks_word(verb) || *verb == "batch-get-item",
            ("gsutil", [verb, ..]) => matches!(
                *verb,
                "ls" | "cat" | "stat" | "du" | "hash" | "version" | "help"
            ),
            // Everything in front of the first option is the name of the command.
            ("az", [.., last]) => looks_word(last) || lead.first() == Some(&"version"),
            ("gcloud", _) => nouns_then_look(words),
            _ => false,
        }
    })
}

impl State<'_> {
    /// `aws s3 cp s3://… file`. Says whether the command is one that only brings files here.
    pub(super) fn downloads(&self, arguments: &[Word]) -> Result<bool, super::Halt> {
        let shape = Shape {
            letters: "",
            longs: &[
                "--ca-bundle",
                "--endpoint-url",
                "--exclude",
                "--include",
                "--output",
                "--profile",
                "--query",
                "--region",
            ],
        };
        let given = read(arguments, shape);
        let [group, verb, from, to] = given.operands.as_slice() else {
            return Ok(false);
        };
        let brings = group.text == "s3"
            && matches!(verb.text.as_str(), "cp" | "sync")
            && from.text.starts_with("s3://")
            && !to.text.starts_with("s3://")
            && to.known != Known::No;
        if !brings {
            return Ok(false);
        }
        if given.has(&["--delete"]) {
            self.stays(to, "aws s3 sync --delete", true)?;
        }
        self.puts(to, "aws s3")?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_tell_what_a_script_does() {
        let telling_names = [
            "deploy",
            "deploy:web",
            "web-deploy.sh",
            "scripts/deploy.ts",
            "release",
            "docs:release",
            "publishPlugins",
            "tf-apply",
            "apply",
            "test-deploy",
            "db:reset",
            "reset-database.sh",
            "uploadArchives",
            "scripts.deploy",
        ];
        for name in telling_names {
            assert!(telling(name).is_err(), "{name}");
        }
        let others = [
            "build",
            "test:push",
            "check-release.js",
            "publishToMavenLocal",
            "release:notes",
            "assembleRelease",
            "deploy/render.py",
            "build:release",
            "apply-patches",
            "verify-deploy",
            "display",
            "reset-cache",
            "migrate",
        ];
        for name in others {
            assert!(telling(name).is_ok(), "{name}");
        }
    }
}
