//! Where a GitLab server is.

use crate::error::ForgeError;
use codevello_core::is_exposed;
use url::Url;

/// The web address of a server, which may be below a path: `https://host/gitlab`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Address {
    base: Url,
}

impl Address {
    /// Reads what a user typed or pasted: a host, an address, or the address of some page there.
    pub fn parse(text: &str) -> Result<Self, ForgeError> {
        let refused = |why: &str| ForgeError::Address(why.to_owned());
        let text = text.trim();
        let full = if text.contains("://") {
            text.to_owned()
        } else {
            format!("https://{text}")
        };
        let mut base = Url::parse(&full).map_err(|_| {
            refused("This is not the address of a server. Enter it like gitlab.example.com.")
        })?;
        if !["https", "http"].contains(&base.scheme()) || base.host_str().is_none() {
            return Err(refused(
                "Enter the address the server has in a browser, such as https://gitlab.example.com.",
            ));
        }
        if !base.username().is_empty() || base.password().is_some() {
            return Err(refused("Leave out the name and password in the address."));
        }
        if is_exposed(&base) {
            return Err(refused(
                "The token is only sent over https. Use an https address of this server.",
            ));
        }
        base.set_query(None);
        base.set_fragment(None);
        // `/-/` starts the pages of GitLab itself, `/api/v4` its interface.
        let path = base.path().to_owned();
        let path = path.split("/-/").next().unwrap_or_default();
        let path = path.split("/api/v4").next().unwrap_or_default();
        base.set_path(path.trim_end_matches('/'));
        Ok(Self { base })
    }

    /// The host, with its port if that is not the usual one.
    pub fn host(&self) -> String {
        let host = self.base.host_str().unwrap_or_default();
        match self.base.port() {
            Some(port) => format!("{host}:{port}"),
            None => host.to_owned(),
        }
    }

    /// The host without a port, as an address for SSH may name it.
    pub fn bare_host(&self) -> &str {
        self.base.host_str().unwrap_or_default()
    }

    /// The path the server is below, without slashes around it. Mostly empty.
    pub fn path(&self) -> &str {
        self.base.path().trim_matches('/')
    }

    /// Host and path, to show and to tell servers apart.
    pub fn name(&self) -> String {
        match self.path() {
            "" => self.host(),
            path => format!("{}/{path}", self.host()),
        }
    }

    pub fn url(&self) -> &str {
        self.base.as_str().trim_end_matches('/')
    }

    /// The entry of the token in the credential store. The scheme is part of it: a token given
    /// for an encrypted address is not found for another one.
    pub fn account(&self) -> String {
        format!("gitlab:{}", self.url())
    }

    /// The page where a token is made, with name and scope filled in.
    pub fn token_page(&self, scope: &str) -> String {
        let mut page = self.below(&["-", "user_settings", "personal_access_tokens"]);
        page.query_pairs_mut()
            .append_pair("name", "Codevello")
            .append_pair("scopes", scope);
        page.into()
    }

    /// An address of the API. Each part is one segment: a slash in it is encoded.
    pub(crate) fn api(&self, parts: &[&str], query: &[(&str, &str)]) -> Url {
        let mut url = self.below(&["api", "v4"]);
        if let Ok(mut segments) = url.path_segments_mut() {
            segments.extend(parts);
        }
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        url
    }

    pub(crate) fn graphql(&self) -> Url {
        self.below(&["api", "graphql"])
    }

    fn below(&self, parts: &[&str]) -> Url {
        let mut url = self.base.clone();
        if let Ok(mut segments) = url.path_segments_mut() {
            segments.pop_if_empty().extend(parts);
        }
        url
    }

    /// Where a redirect leads if it stays on this server. Behind a proxy a server often names
    /// itself with the wrong scheme or port, so only the path is taken from what it says.
    pub(crate) fn within(&self, target: &Url) -> Option<Url> {
        let root = self.below(&["api", "v4"]);
        let same_host = target.host_str() == self.base.host_str();
        let inside = target.path().starts_with(&format!("{}/", root.path()));
        (same_host && inside).then(|| {
            let mut url = self.base.clone();
            url.set_path(target.path());
            url.set_query(target.query());
            url
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_understood_as_people_paste_it() {
        // (typed, name)
        let cases = [
            ("gitlab.example.com", "gitlab.example.com"),
            (" https://GitLab.example.com/ ", "gitlab.example.com"),
            ("https://git.example.com:8443", "git.example.com:8443"),
            ("https://git.example.com:443", "git.example.com"),
            ("https://example.com/gitlab/", "example.com/gitlab"),
            (
                "https://example.com/gitlab/-/user_settings/personal_access_tokens?a=b#c",
                "example.com/gitlab",
            ),
            ("https://example.com/api/v4/projects", "example.com"),
            ("http://127.0.0.1:8080", "127.0.0.1:8080"),
        ];
        for (typed, name) in cases {
            assert_eq!(Address::parse(typed).unwrap().name(), name, "{typed}");
        }
        let with_login = ["https://me:word", "git.example.com"].join("@");
        for refused in [
            "http://git.example.com",
            "ssh://git.example.com",
            "",
            "a b",
            with_login.as_str(),
        ] {
            assert!(Address::parse(refused).is_err(), "{refused}");
        }
    }

    #[test]
    fn requests_stay_below_the_path_and_encode_names() {
        let address = Address::parse("https://example.com/gitlab").unwrap();
        let url = address.api(&["projects", "a/b c", "tags", "v1/2"], &[("search", "x&y")]);
        assert_eq!(
            url.as_str(),
            "https://example.com/gitlab/api/v4/projects/a%2Fb%20c/tags/v1%2F2?search=x%26y"
        );
        assert_eq!(
            address.token_page("read_api"),
            "https://example.com/gitlab/-/user_settings/personal_access_tokens\
             ?name=Codevello&scopes=read_api"
        );
    }

    #[test]
    fn a_redirect_is_only_followed_within_the_server() {
        let address = Address::parse("https://example.com/gitlab").unwrap();
        let within = |url: &str| address.within(&Url::parse(url).unwrap()).map(String::from);
        assert_eq!(
            within("http://example.com/gitlab/api/v4/projects/8?x=1").as_deref(),
            Some("https://example.com/gitlab/api/v4/projects/8?x=1")
        );
        for elsewhere in [
            "https://example.org/gitlab/api/v4/projects/8",
            "https://example.com/other/api/v4/projects/8",
            "https://example.com/gitlab/users/sign_in",
        ] {
            assert_eq!(within(elsewhere), None, "{elsewhere}");
        }
    }
}
