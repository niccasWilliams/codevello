//! The pages of a server that belong to a repository, worked out from its Git address.

use std::fmt::Write as _;

/// Where a repository lives on the web.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Web {
    /// `https://git.example.com/group/project`
    base: String,
    is_github: bool,
}

/// What a page for a new merge request is filled in with.
#[derive(Debug, Clone, Default)]
pub(crate) struct Draft<'a> {
    pub from: &'a str,
    pub to: &'a str,
    pub title: &'a str,
    pub description: &'a str,
    pub remove_branch: bool,
    pub squash: bool,
}

/// Browsers and servers cut longer addresses off.
const MAX_ADDRESS: usize = 6_000;

impl Web {
    /// `None` for a repository in a folder and anything else without a page.
    pub fn of(address: &str) -> Option<Self> {
        let address = address.trim();
        let (scheme, rest) = match address.split_once("://") {
            Some((scheme @ ("https" | "http"), rest)) => (scheme, rest),
            Some(("ssh" | "git+ssh", rest)) => ("https", rest),
            Some(_) => return None,
            None => {
                // `git@host:group/project`, but not `C:\folder` or `./folder:x`.
                let (host, path) = address.split_once(':')?;
                let is_host = host.len() > 1 && !host.contains(['/', '\\']);
                let path = path.trim_start_matches('/');
                return is_host.then(|| Self::at("https", host, path))?;
            }
        };
        let (host, path) = rest.split_once('/')?;
        // The port of ssh is not the one of the web server.
        let host = match (address.starts_with("http"), host.rsplit_once(':')) {
            (false, Some((host, _))) => host,
            _ => host,
        };
        Self::at(scheme, host, path)
    }

    fn at(scheme: &str, host: &str, path: &str) -> Option<Self> {
        let host = host.rsplit('@').next()?;
        let path = path.trim_end_matches('/');
        let path = path.strip_suffix(".git").unwrap_or(path);
        let odd = |text: &str| {
            text.is_empty() || text.contains(|c: char| c.is_whitespace() || "?#\"'<>\\".contains(c))
        };
        if odd(host) || odd(path) {
            return None;
        }
        Some(Self {
            base: format!("{scheme}://{host}/{path}"),
            is_github: host.eq_ignore_ascii_case("github.com"),
        })
    }

    /// GitHub takes push options and does nothing with them.
    pub fn is_github(&self) -> bool {
        self.is_github
    }

    pub fn new_merge_request(&self, draft: &Draft) -> String {
        let (from, to) = (encoded(draft.from), encoded(draft.to));
        let mut address = if self.is_github {
            format!("{}/compare/{to}...{from}?expand=1", self.base)
        } else {
            format!(
                "{}/-/merge_requests/new?{}={from}&{}={to}",
                self.base,
                field("source_branch"),
                field("target_branch")
            )
        };
        let mut add = |name: &str, value: &str| {
            let name = if self.is_github {
                match name {
                    "title" => "title".to_owned(),
                    "description" => "body".to_owned(),
                    _ => return,
                }
            } else {
                field(name)
            };
            let more = format!("&{name}={}", encoded(value));
            if !value.is_empty() && address.len() + more.len() <= MAX_ADDRESS {
                address.push_str(&more);
            }
        };
        add("title", draft.title);
        if draft.remove_branch {
            add("force_remove_source_branch", "1");
        }
        if draft.squash {
            add("squash", "1");
        }
        add("description", draft.description);
        address
    }
}

fn field(name: &str) -> String {
    format!("merge_request%5B{name}%5D")
}

fn encoded(text: &str) -> String {
    let mut encoded = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~/".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    encoded
}

/// The page of a merge request a server prints after a push. `made` tells one that exists from
/// the offer to make one.
pub(crate) fn printed(complaint: &str, made: bool) -> Option<String> {
    let words = complaint
        .lines()
        .filter_map(|line| line.strip_prefix("remote:"))
        .flat_map(str::split_whitespace);
    let mut pages = words.filter(|word| {
        let is_web = word.starts_with("https://") || word.starts_with("http://");
        let number = word.split_once("/merge_requests/").map(|(_, rest)| rest);
        let is_made = number.is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()));
        let is_offer =
            number.is_some_and(|rest| rest.starts_with("new")) || word.contains("/pull/new/");
        is_web && if made { is_made } else { is_offer }
    });
    pages.next().map(crate::error::without_credentials)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_are_worked_out_from_any_address() {
        let base = |address| Web::of(address).map(|web| web.base);
        let expected = Some("https://git.example.com/platform/app".to_owned());
        for address in [
            "git@git.example.com:platform/app.git",
            "ssh://git@git.example.com:2222/platform/app.git",
            "https://me:token@git.example.com/platform/app.git/",
            "https://git.example.com/platform/app",
        ] {
            assert_eq!(base(address), expected, "{address}");
        }
        assert_eq!(
            base("http://git.example.com:8080/a/b"),
            Some("http://git.example.com:8080/a/b".into())
        );
        for none in [
            "/srv/git/app.git",
            "C:\\git\\app",
            "../app",
            "file:///srv/a/b",
            "",
        ] {
            assert_eq!(base(none), None, "{none}");
        }
    }

    #[test]
    fn a_page_is_filled_in() {
        let draft = Draft {
            from: "feature/a&b",
            to: "dev",
            title: "Größe",
            squash: true,
            ..Draft::default()
        };
        let web = Web::of("git@git.example.com:a/b.git").unwrap();
        assert_eq!(
            web.new_merge_request(&draft),
            "https://git.example.com/a/b/-/merge_requests/new?merge_request%5Bsource_branch%5D=feature/a%26b&merge_request%5Btarget_branch%5D=dev&merge_request%5Btitle%5D=Gr%C3%B6%C3%9Fe&merge_request%5Bsquash%5D=1"
        );
    }

    #[test]
    fn the_page_a_server_prints_is_found() {
        let text = "remote: \nremote: View merge request for x:\nremote:   https://git.example.com/a/b/-/merge_requests/12\n";
        assert_eq!(
            printed(text, true).as_deref(),
            Some("https://git.example.com/a/b/-/merge_requests/12")
        );
        assert_eq!(printed(text, false), None);
    }
}
