//! Where a module comes from, as its `source` says.

/// The registry that is meant where none is named.
pub const PUBLIC_REGISTRY: &str = "registry.terraform.io";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// Another folder of the repository, as written: `../modules/network`.
    Local(String),
    Registry {
        host: String,
        namespace: String,
        name: String,
        system: String,
    },
    Git {
        /// Without `git::`, folder and query, so it can still hold a password.
        address: String,
        /// Behind `//`, or empty.
        folder: String,
        reference: Option<String>,
    },
    /// An archive, a bucket and the like, or something with a variable in it.
    Other,
}

/// Servers `terraform` takes from Git without being told.
const GIT_HOSTS: [&str; 2] = ["github.com", "bitbucket.org"];

/// `address//folder?query` in its parts. The `//` behind `https:` divides nothing.
fn parts(source: &str) -> (&str, &str, &str) {
    let (rest, query) = source.split_once('?').unwrap_or((source, ""));
    let from = rest.find("://").map_or(0, |at| at + 3);
    match rest[from..].find("//") {
        Some(at) => (&rest[..from + at], &rest[from + at + 2..], query),
        None => (rest, "", query),
    }
}

impl Source {
    pub fn parse(source: &str) -> Self {
        let source = source.trim();
        // Terraform takes these on Windows and means the same.
        if source.starts_with(".\\") || source.starts_with("..\\") {
            return Self::Local(source.replace('\\', "/"));
        }
        if source.starts_with("./") || source.starts_with("../") || [".", ".."].contains(&source) {
            return Self::Local(source.to_owned());
        }
        if source.contains("${") {
            return Self::Other;
        }
        let forced = source.strip_prefix("git::");
        let (address, folder, query) = parts(forced.unwrap_or(source));
        let is_git = forced.is_some()
            || GIT_HOSTS.iter().any(|host| {
                address
                    .strip_prefix(host)
                    .is_some_and(|r| r.starts_with('/'))
            })
            || address.starts_with("git@")
            || address.starts_with("ssh://")
            || address.contains("://") && address.strip_suffix(".git").is_some();
        if is_git {
            let reference = query.split('&').find_map(|one| one.strip_prefix("ref="));
            let is_short = !address.contains("://") && !address.contains('@');
            return Self::Git {
                address: if is_short {
                    format!("https://{address}")
                } else {
                    address.to_owned()
                },
                folder: folder.trim_matches('/').to_owned(),
                reference: reference.filter(|text| !text.is_empty()).map(str::to_owned),
            };
        }
        Self::registry(address).unwrap_or(Self::Other)
    }

    fn registry(address: &str) -> Option<Self> {
        let parts: Vec<&str> = address.split('/').collect();
        let (host, rest) = match parts.as_slice() {
            [host, rest @ ..] if rest.len() == 3 => (*host, rest),
            rest if rest.len() == 3 => (PUBLIC_REGISTRY, rest),
            _ => return None,
        };
        let is_plain = |text: &&str| {
            !text.is_empty()
                && text
                    .chars()
                    .all(|c| c.is_alphanumeric() || "._-".contains(c))
        };
        let is_host = host.contains(['.', ':']) || host == "localhost";
        (is_host && rest.iter().all(is_plain)).then(|| Self::Registry {
            host: host.to_ascii_lowercase(),
            namespace: rest[0].to_owned(),
            name: rest[1].to_owned(),
            system: rest[2].to_owned(),
        })
    }
}

/// The folder `path` leads to from `folder`, both inside the repository. `None` if it leaves it.
pub fn resolve(folder: &str, path: &str) -> Option<String> {
    let mut parts: Vec<&str> = folder.split('/').filter(|part| !part.is_empty()).collect();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(address: &str, folder: &str, reference: Option<&str>) -> Source {
        Source::Git {
            address: address.to_owned(),
            folder: folder.to_owned(),
            reference: reference.map(str::to_owned),
        }
    }

    fn registry(host: &str, namespace: &str, name: &str, system: &str) -> Source {
        Source::Registry {
            host: host.to_owned(),
            namespace: namespace.to_owned(),
            name: name.to_owned(),
            system: system.to_owned(),
        }
    }

    #[test]
    fn a_source_is_read_in_every_way_it_can_be_written() {
        let https = "https://git.example.com/platform/modules.git";
        let cases = [
            ("../modules/net", Source::Local("../modules/net".to_owned())),
            (
                "Azure/network/azurerm",
                registry(PUBLIC_REGISTRY, "Azure", "network", "azurerm"),
            ),
            (
                "git.example.com/platform/network/azurerm",
                registry("git.example.com", "platform", "network", "azurerm"),
            ),
            (
                "git::https://git.example.com/platform/modules.git//network/hub?ref=v1.2.0&depth=1",
                git(https, "network/hub", Some("v1.2.0")),
            ),
            (https, git(https, "", None)),
            (
                "git@git.example.com:platform/modules.git?ref=main",
                git("git@git.example.com:platform/modules.git", "", Some("main")),
            ),
            (
                "github.com/example/net//x",
                git("https://github.com/example/net", "x", None),
            ),
            ("https://example.com/vpc.zip", Source::Other),
            ("s3::https://s3.example.com/x.zip", Source::Other),
            ("git::https://x/${var.a}", Source::Other),
            ("network", Source::Other),
            ("", Source::Other),
        ];
        for (source, expected) in cases {
            assert_eq!(Source::parse(source), expected, "{source}");
        }
    }

    #[test]
    fn a_path_stays_in_the_repository() {
        assert_eq!(
            resolve("envs/dev", "../../modules/net").as_deref(),
            Some("modules/net")
        );
        assert_eq!(resolve("", "./net/").as_deref(), Some("net"));
        assert_eq!(resolve("a", "..").as_deref(), Some(""));
        assert_eq!(resolve("a", "../../b"), None);
    }
}
