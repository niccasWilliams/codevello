//! Which images a job makes and which packages it fetches, seen in the commands it runs.

use crate::packages::Ecosystem;
use codevello_gitlab::yaml::Node;
use regex::Regex;
use std::sync::{Arc, LazyLock};

/// An image a command builds or pushes, as it is written there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Made {
    /// With its tag, if one is written.
    pub image: String,
    pub is_built: bool,
    pub is_pushed: bool,
    /// The file a build reads, inside the repository. `None` if a variable decides.
    pub dockerfile: Option<String>,
}

/// The lines a job runs, those before its script among them.
pub(crate) fn script<'a>(before: Option<&'a Arc<Node>>, job: &'a Node) -> Vec<&'a str> {
    let own = job.get("script");
    let parts = before.into_iter().chain(own);
    let lines = parts.flat_map(|part| part.items());
    // A list in a list is one list to GitLab.
    let lines = lines.flat_map(|line| line.items());
    lines.filter_map(|line| line.text()).collect()
}

/// The commands of a script, each in its words: a line can hold several, and one can go over
/// several lines.
fn commands(lines: &[&str]) -> Vec<Vec<String>> {
    let text = lines.join("\n").replace("\\\r\n", " ").replace("\\\n", " ");
    let ends = |c: char| matches!(c, '\n' | ';' | '&' | '|');
    let commands = text.split(ends).map(|command| {
        let words = command.split_whitespace();
        words
            .map(|word| word.trim_matches(['"', '\'']).to_owned())
            .collect::<Vec<_>>()
    });
    commands.filter(|words| !words.is_empty()).collect()
}

/// Options of a build that take a value, which is then no folder to build in.
const WITH_VALUE: [&str; 16] = [
    "--build-arg",
    "--target",
    "--platform",
    "--cache-from",
    "--cache-to",
    "--label",
    "--network",
    "--secret",
    "--ssh",
    "--progress",
    "--output",
    "-o",
    "--builder",
    "--iidfile",
    "--add-host",
    "--build-context",
];

/// A path of a command as one inside the repository.
fn inside(path: &str) -> Option<String> {
    let mut path = path.trim_start_matches("dir://");
    for start in ["${CI_PROJECT_DIR}", "$CI_PROJECT_DIR", "."] {
        if let Some(rest) = path.strip_prefix(start) {
            if rest.is_empty() || rest.starts_with('/') {
                path = rest;
            }
        }
    }
    let path = path.trim_matches('/');
    (!path.contains('$') && !path.starts_with("..")).then(|| path.to_owned())
}

/// The value of an option written as `--name value` or `--name=value`.
fn value<'a>(words: &'a [String], at: usize, names: &[&str]) -> Option<&'a str> {
    let word = words[at].as_str();
    if names.contains(&word) {
        return words.get(at + 1).map(String::as_str);
    }
    let (name, value) = word.split_once('=')?;
    names.contains(&name).then_some(value)
}

fn build(words: &[String], tags: &[&str], files: &[&str], folders: &[&str]) -> Vec<Made> {
    let mut images = Vec::new();
    let (mut file, mut folder, mut last) = (None, None, None);
    let mut skip = false;
    for at in 0..words.len() {
        if std::mem::take(&mut skip) {
            continue;
        }
        let word = words[at].as_str();
        if let Some(image) = value(words, at, tags) {
            images.push(image);
        } else if let Some(path) = value(words, at, files) {
            file = Some(path);
        } else if let Some(path) = value(words, at, folders) {
            folder = Some(path);
        } else if !word.starts_with('-') {
            last = Some(word);
            continue;
        }
        skip = !word.contains('=')
            && (tags.contains(&word)
                || files.contains(&word)
                || folders.contains(&word)
                || WITH_VALUE.contains(&word));
    }
    let folder = folder.or(last);
    let dockerfile = match (file, folder) {
        (Some(file), _) => inside(file),
        (None, Some(folder)) => inside(folder).map(|folder| {
            if folder.is_empty() {
                "Dockerfile".to_owned()
            } else {
                format!("{folder}/Dockerfile")
            }
        }),
        (None, None) => None,
    };
    let is_pushed = words.iter().any(|word| word == "--push");
    let made = images.into_iter().filter(|image| !image.is_empty());
    made.map(|image| Made {
        image: image.to_owned(),
        is_built: true,
        is_pushed,
        dockerfile: dockerfile.clone(),
    })
    .collect()
}

/// The name of a program that builds or pushes images, if `word` calls one.
fn program(word: &str) -> Option<&str> {
    let name = word.rsplit('/').next().unwrap_or(word);
    matches!(
        name,
        "docker" | "podman" | "nerdctl" | "buildah" | "executor"
    )
    .then_some(name)
}

fn of_command(words: &[String]) -> Vec<Made> {
    let Some((at, name)) =
        (words.iter().enumerate()).find_map(|(at, word)| Some((at, program(word)?)))
    else {
        return Vec::new();
    };
    let mut rest = &words[at + 1..];
    if name == "executor" {
        let is_kaniko = words[at].contains("kaniko")
            || rest.iter().any(|word| word.starts_with("--destination"));
        if !is_kaniko {
            return Vec::new();
        }
        let mut made = build(
            rest,
            &["--destination", "-d"],
            &["--dockerfile", "-f"],
            &["--context", "-c"],
        );
        let is_kept = rest.iter().any(|word| word == "--no-push");
        for one in &mut made {
            one.is_pushed = !is_kept;
        }
        return made;
    }
    while matches!(rest.first().map(String::as_str), Some("buildx" | "image")) {
        rest = &rest[1..];
    }
    let Some((verb, rest)) = rest.split_first() else {
        return Vec::new();
    };
    match verb.as_str() {
        "build" | "bud" => build(rest, &["-t", "--tag"], &["-f", "--file"], &[]),
        "push" => {
            let image = rest.iter().find(|word| !word.starts_with('-'));
            let pushed = image.map(|image| Made {
                image: image.clone(),
                is_built: false,
                is_pushed: true,
                dockerfile: None,
            });
            pushed.into_iter().collect()
        }
        _ => Vec::new(),
    }
}

/// The images the lines of a script build or push, each once.
pub(crate) fn made(lines: &[&str]) -> Vec<Made> {
    let mut all: Vec<Made> = Vec::new();
    for one in commands(lines).iter().flat_map(|words| of_command(words)) {
        match all.iter_mut().find(|known| known.image == one.image) {
            Some(known) => {
                known.is_built |= one.is_built;
                known.is_pushed |= one.is_pushed;
                known.dockerfile = known.dockerfile.take().or(one.dockerfile);
            }
            None => all.push(one),
        }
    }
    all
}

/// What follows the registry of the project itself in the name of an image, if it starts there.
pub(crate) fn own_suffix(name: &str) -> Option<&str> {
    const OWN: [&str; 4] = [
        "${CI_REGISTRY_IMAGE}",
        "$CI_REGISTRY_IMAGE",
        "${CI_REGISTRY}/${CI_PROJECT_PATH}",
        "$CI_REGISTRY/$CI_PROJECT_PATH",
    ];
    let rest = OWN.iter().find_map(|start| name.strip_prefix(start))?;
    (rest.is_empty() || rest.starts_with('/')).then_some(rest)
}

/// The kinds of packages the lines of a script fetch.
pub(crate) fn fetched(lines: &[&str]) -> Vec<Ecosystem> {
    static FETCH: LazyLock<[(Ecosystem, Regex); 3]> = LazyLock::new(|| {
        let pattern = |words: &str, end: &str| {
            Regex::new(&format!(r"(?:^|[\s/;&|(])(?:{words}){end}")).expect("the pattern is valid")
        };
        let word = r"(?:$|[\s;&|)])";
        [
            (
                Ecosystem::Npm,
                pattern(
                    r"npm (?:ci|install|i)|pnpm (?:install|i)|yarn install|bun install",
                    word,
                ),
            ),
            // `yarn` alone installs; `yarn test` does not.
            (Ecosystem::Npm, pattern("yarn", r"\s*(?:$|[;&|)]|--)")),
            (
                Ecosystem::Python,
                pattern(
                    r"pip3? install|uv (?:sync|pip install)|poetry install|pdm (?:install|sync)|pipenv (?:install|sync)",
                    word,
                ),
            ),
        ]
    });
    let found = FETCH.iter().filter(|(_, pattern)| {
        lines
            .iter()
            .flat_map(|line| line.lines())
            .any(|line| pattern.is_match(line.trim()))
    });
    let mut kinds: Vec<Ecosystem> = found.map(|(ecosystem, _)| *ecosystem).collect();
    kinds.dedup();
    kinds
}

/// What a command does to where something runs.
#[derive(PartialEq)]
enum Reach {
    /// It shows what would change and changes nothing: a plan, a diff, a dry run.
    Looks,
    Changes,
}

fn reach(words: &[String]) -> Option<Reach> {
    let name = |word: &String| word.rsplit('/').next().unwrap_or(word).to_owned();
    let at = words.iter().position(|word| {
        let name = name(word);
        let known = [
            "terraform",
            "tofu",
            "terragrunt",
            "helm",
            "kubectl",
            "pulumi",
        ];
        known.contains(&name.as_str()) || name == "ansible-playbook"
    })?;
    let tool = name(&words[at]);
    let rest = &words[at + 1..];
    let has = |option: &str| rest.iter().any(|word| word.starts_with(option));
    if tool == "ansible-playbook" {
        let is_dry = has("--check") || has("--syntax-check") || has("--list-");
        return Some(if is_dry { Reach::Looks } else { Reach::Changes });
    }
    // What it is asked to do is the first word that is no option.
    let asked = rest.iter().find(|word| !word.starts_with('-'))?;
    let (looks, changes): (&[&str], &[&str]) = match tool.as_str() {
        "helm" => (
            &["diff", "template"],
            &["upgrade", "install", "uninstall", "rollback"],
        ),
        "kubectl" => (
            &["diff"],
            &[
                "apply", "create", "delete", "replace", "patch", "set", "rollout", "scale",
            ],
        ),
        "pulumi" => (&["preview"], &["up", "destroy", "refresh", "import"]),
        _ => (&["plan"], &["apply", "destroy", "import"]),
    };
    if looks.contains(&asked.as_str()) {
        return Some(Reach::Looks);
    }
    if !changes.contains(&asked.as_str()) {
        return None;
    }
    Some(if has("--dry-run") {
        Reach::Looks
    } else {
        Reach::Changes
    })
}

/// Whether what a job runs only shows what would change where it names an environment. Not so
/// as soon as one command changes something there, and not if no command says either: a script
/// of its own may do anything.
pub(crate) fn only_plans(lines: &[&str]) -> bool {
    let reaches: Vec<_> = (commands(lines).iter())
        .filter_map(|words| reach(words))
        .collect();
    !reaches.is_empty() && reaches.iter().all(|one| *one == Reach::Looks)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(line: &str) -> Vec<(String, bool, bool, Option<String>)> {
        let made = made(&[line]).into_iter();
        made.map(|one| (one.image, one.is_built, one.is_pushed, one.dockerfile))
            .collect()
    }

    #[test]
    fn a_build_names_its_image_and_its_file() {
        let own = |tag: &str| format!("$CI_REGISTRY_IMAGE:{tag}");
        assert_eq!(
            one("docker build --pull --build-arg A=b -t \"$CI_REGISTRY_IMAGE:$CI_COMMIT_TAG\" ."),
            [(
                own("$CI_COMMIT_TAG"),
                true,
                false,
                Some("Dockerfile".to_owned())
            )]
        );
        assert_eq!(
            one("docker buildx build --push --tag=registry.example.com/shop/web:1 -f docker/web.Dockerfile web"),
            [(
                "registry.example.com/shop/web:1".to_owned(),
                true,
                true,
                Some("docker/web.Dockerfile".to_owned())
            )]
        );
        assert_eq!(
            one("/kaniko/executor --context $CI_PROJECT_DIR/api --destination $CI_REGISTRY_IMAGE/api:1"),
            [(
                "$CI_REGISTRY_IMAGE/api:1".to_owned(),
                true,
                true,
                Some("api/Dockerfile".to_owned())
            )]
        );
        assert_eq!(
            one("buildah bud -t app:1 -f $FILE ."),
            [("app:1".to_owned(), true, false, None)]
        );
    }

    #[test]
    fn a_build_and_a_push_of_the_same_image_are_one() {
        let lines = [
            "docker build \\\n  -t $CI_REGISTRY_IMAGE:1 . && docker push $CI_REGISTRY_IMAGE:1",
            "echo docker is done; ./executor --flag",
        ];
        let made = made(&lines);
        assert_eq!(made.len(), 1);
        assert!(made[0].is_built && made[0].is_pushed);
        assert_eq!(one("docker run --rm app"), Vec::new());
        assert_eq!(one("docker tag a b"), Vec::new());
    }

    #[test]
    fn the_registry_of_the_project_is_known_by_its_variable() {
        assert_eq!(own_suffix("$CI_REGISTRY_IMAGE"), Some(""));
        assert_eq!(own_suffix("${CI_REGISTRY_IMAGE}/api"), Some("/api"));
        assert_eq!(
            own_suffix("$CI_REGISTRY/$CI_PROJECT_PATH/api"),
            Some("/api")
        );
        assert_eq!(own_suffix("$CI_REGISTRY_IMAGES"), None);
        assert_eq!(own_suffix("$CI_REGISTRY/other"), None);
    }

    #[test]
    fn fetching_packages_is_seen_by_the_program() {
        assert_eq!(fetched(&["npm ci --prefer-offline"]), [Ecosystem::Npm]);
        assert_eq!(fetched(&["cd web && yarn"]), [Ecosystem::Npm]);
        assert_eq!(
            fetched(&["python -m venv .venv\n.venv/bin/pip install -r requirements.txt"]),
            [Ecosystem::Python]
        );
        assert_eq!(
            fetched(&["npm run build", "yarn test", "echo pip"]),
            Vec::new()
        );
    }

    #[test]
    fn a_plan_changes_nothing_where_it_looks() {
        assert!(only_plans(&[
            "terraform -chdir=infra plan -out=plan.tfplan"
        ]));
        assert!(only_plans(&["cd infra", "tofu init", "tofu plan"]));
        assert!(only_plans(&["helm diff upgrade shop ./chart"]));
        assert!(only_plans(&["kubectl apply --dry-run=server -f k8s/"]));
        assert!(only_plans(&["bin/pulumi preview"]));
        // One command that changes something, and the job delivers.
        assert!(!only_plans(&["terraform plan -out=p", "terraform apply p"]));
        assert!(!only_plans(&["helm upgrade --install shop ./chart"]));
        assert!(!only_plans(&["ansible-playbook site.yml"]));
        assert!(only_plans(&["ansible-playbook --check site.yml"]));
        // A script of its own says neither.
        assert!(!only_plans(&["./deploy.sh"]));
        assert!(!only_plans(&["terraform fmt -check", "terraform validate"]));
        assert!(!only_plans(&[]));
    }
}
