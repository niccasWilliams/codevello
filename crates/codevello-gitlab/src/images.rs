//! Which images the pipelines of all local repositories use.
//!
//! No registry is asked: this says what others already run, not what there is.

use crate::include::yaml_files;
use crate::pipeline::parts;
use crate::repos::Repos;
use crate::source::FileStore;
use crate::view::{looks_like_pipeline, redacted};
use crate::yaml::Node;
use std::collections::BTreeMap;

/// Files looked at in all repositories together, and in one of them.
const MAX_FILES: usize = 5_000;
const MAX_FILES_PER_REPO: usize = 500;

/// Where an image is used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Use {
    /// The project or folder.
    pub repo: String,
    pub path: String,
    /// Counted from one.
    pub line: usize,
}

/// Images as they are written, with every place that uses them.
pub type Images = BTreeMap<String, Vec<Use>>;

/// Reads the pipeline files of `repos` as they are in their folders now.
pub fn collect(repos: &Repos) -> Images {
    let mut images = Images::new();
    let mut left = MAX_FILES;
    // Worktrees repeat what their repository says.
    for repo in repos.all().iter().filter(|repo| !repo.git.is_worktree()) {
        let mut paths = Vec::new();
        yaml_files(&repo.root, "", 0, &mut paths);
        paths.sort();
        let mut files = FileStore::default();
        for path in paths.into_iter().take(MAX_FILES_PER_REPO.min(left)) {
            left -= 1;
            let full = path
                .split('/')
                .fold(repo.root.clone(), |to, part| to.join(part));
            let Some(file) = files.read(&full) else {
                continue;
            };
            let source = files.get(file);
            if !looks_like_pipeline(&path, source) {
                continue;
            }
            let Some(config) = parts(&source.parsed).config else {
                continue;
            };
            for (image, node) in written(&config) {
                // Somebody may have put a password into an address.
                if redacted(image) != image {
                    continue;
                }
                images.entry(image.to_owned()).or_default().push(Use {
                    repo: repo.label(),
                    path: path.clone(),
                    line: source.position(node.span.start).line + 1,
                });
            }
        }
    }
    images
}

/// The images named for a whole file, for `default` and for its jobs.
pub fn written(config: &Node) -> Vec<(&str, &Node)> {
    let own = config
        .map()
        .into_iter()
        .flatten()
        .map(|entry| &*entry.value);
    let holders = std::iter::once(config).chain(own.filter(|node| node.map().is_some()));
    holders.flat_map(of).collect()
}

/// The images of one job, or of what has the same keywords.
pub fn of(holder: &Node) -> Vec<(&str, &Node)> {
    let services = holder.get("services").map(Node::items).unwrap_or_default();
    let nodes = holder.get("image").into_iter().chain(services);
    nodes
        .filter_map(|node| {
            let node = node.get("name").unwrap_or(node);
            Some((node.text().filter(|text| !text.is_empty())?, &**node))
        })
        .collect()
}

/// The registry GitLab's runner would ask, without a mirror. `None` if a variable decides.
pub fn registry(image: &str) -> Option<&str> {
    let (first, rest) = image.split_once('/').unwrap_or(("", image));
    if first.contains('$') || first.is_empty() && rest.contains('$') {
        return None;
    }
    let is_host = first.contains(['.', ':']) || first == "localhost";
    Some(if is_host { first } else { DOCKER_HUB })
}

pub const DOCKER_HUB: &str = "docker.io";

/// Whether `image` lies under one of `registries`, each a host or a host with a path. An image
/// whose address depends on a variable does, as far as anybody can tell.
pub fn is_allowed(image: &str, registries: &[String]) -> bool {
    let Some(host) = registry(image) else {
        return true;
    };
    let address = if image.starts_with(host) {
        image.to_owned()
    } else {
        format!("{host}/{image}")
    };
    registries.iter().any(|allowed| {
        let allowed = allowed.trim_start_matches("https://").trim_end_matches('/');
        let rest = address.strip_prefix(allowed);
        // A variable further back may lead to where it is allowed.
        rest.is_some_and(|rest| rest.is_empty() || rest.starts_with(['/', ':', '@']))
            || address.contains('$') && allowed.starts_with(host)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_without_a_registry_is_one_of_docker_hub() {
        let cases = [
            ("python:3.12", Some("docker.io")),
            ("team/tool", Some("docker.io")),
            (
                "registry.example.com/python:3",
                Some("registry.example.com"),
            ),
            ("localhost/x", Some("localhost")),
            ("host:5000/x", Some("host:5000")),
            ("$CI_REGISTRY/x", None),
            ("$IMAGE", None),
            ("python:$VERSION", None),
        ];
        for (image, expected) in cases {
            assert_eq!(registry(image), expected, "{image}");
        }
    }

    #[test]
    fn only_what_is_certain_lies_outside() {
        let registries = [
            "registry.example.com/base".to_owned(),
            "docker.io".to_owned(),
        ];
        for image in [
            "registry.example.com/base/python:3",
            "python:3",
            "$X/python",
            "registry.example.com/$GROUP/x",
        ] {
            assert!(is_allowed(image, &registries), "{image}");
        }
        for image in [
            "registry.example.com/baseline/x",
            "quay.example.org/x",
            "registry.example.com/x",
        ] {
            assert!(!is_allowed(image, &registries), "{image}");
        }
        assert!(!is_allowed("python:3", &registries[..1]));
    }
}
