//! What a server says about signing in when it refuses a request.

use reqwest::header::{HeaderMap, WWW_AUTHENTICATE};

/// The parameters of a `Bearer` challenge (RFC 6750, section 3, and RFC 9728, section 5.1).
/// All of it is the server's word and has to be checked before it is used.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Challenge {
    /// Where the server describes itself and names its authorization servers.
    pub resource_metadata: Option<String>,
    /// The permissions the refused request needs, separated by spaces.
    pub scope: Option<String>,
    pub error: Option<String>,
    pub error_description: Option<String>,
}

impl Challenge {
    /// The first `Bearer` challenge among the `WWW-Authenticate` headers of a response.
    pub fn from_headers(headers: &HeaderMap) -> Option<Self> {
        let values = headers.get_all(WWW_AUTHENTICATE).iter();
        let mut texts = values.filter_map(|value| value.to_str().ok());
        texts.find_map(Self::parse)
    }

    /// The token was accepted but does not permit the request.
    pub fn is_insufficient_scope(&self) -> bool {
        self.error.as_deref() == Some("insufficient_scope")
    }

    fn parse(header: &str) -> Option<Self> {
        let mut rest = header;
        let mut bearer: Option<Self> = None;
        loop {
            rest = rest.trim_start_matches(|c: char| c == ',' || c.is_whitespace());
            let end = rest.find(|c| !is_token_char(c)).unwrap_or(rest.len());
            let (name, after) = rest.split_at(end);
            if name.is_empty() {
                // Not something this grammar allows; what was read so far still counts.
                return bearer;
            }
            // A name without a value starts the next challenge.
            let Some(value) = after.trim_start().strip_prefix('=') else {
                if bearer.is_some() {
                    return bearer;
                }
                bearer = name.eq_ignore_ascii_case("bearer").then(Self::default);
                rest = after;
                continue;
            };
            let (value, after) = read_value(value.trim_start());
            if let Some(challenge) = &mut bearer {
                challenge.set(name, value);
            }
            rest = after;
        }
    }

    fn set(&mut self, name: &str, value: String) {
        let field = match name.to_ascii_lowercase().as_str() {
            "resource_metadata" => &mut self.resource_metadata,
            "scope" => &mut self.scope,
            "error" => &mut self.error,
            "error_description" => &mut self.error_description,
            _ => return,
        };
        *field = Some(value);
    }
}

/// `tchar` of RFC 9110, section 5.6.2.
fn is_token_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~".contains(c)
}

/// Splits a token or a quoted string off the start of `text`. An unquoted value may be a URL,
/// although it should not be, so it ends at a comma or a space.
fn read_value(text: &str) -> (String, &str) {
    let Some(quoted) = text.strip_prefix('"') else {
        let end = text.find(|c: char| c == ',' || c.is_whitespace());
        let (value, rest) = text.split_at(end.unwrap_or(text.len()));
        return (value.to_owned(), rest);
    };
    let mut value = String::new();
    let mut chars = quoted.char_indices();
    while let Some((at, c)) = chars.next() {
        match c {
            '"' => return (value, &quoted[at + 1..]),
            '\\' => value.extend(chars.next().map(|(_, escaped)| escaped)),
            _ => value.push(c),
        }
    }
    (value, "")
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::header::HeaderValue;

    fn parsed(headers: &[&str]) -> Option<(String, String, String)> {
        let mut map = HeaderMap::new();
        for header in headers {
            map.append(WWW_AUTHENTICATE, HeaderValue::from_str(header).unwrap());
        }
        let challenge = Challenge::from_headers(&map)?;
        let text = |field: Option<String>| field.unwrap_or_default();
        let (metadata, scope) = (challenge.resource_metadata, challenge.scope);
        Some((text(metadata), text(scope), text(challenge.error)))
    }

    #[test]
    fn the_bearer_challenge_is_found_among_others() {
        // (headers, resource metadata, scope, error)
        let cases: [(&[&str], _); 9] = [
            (&["Bearer"], Some(("", "", ""))),
            (
                &[r#"Bearer resource_metadata="https://a.example/meta", scope="read write""#],
                Some(("https://a.example/meta", "read write", "")),
            ),
            (
                &[r#"bearer error=insufficient_scope,scope = "a, b=c" , realm="x\"y""#],
                Some(("", "a, b=c", "insufficient_scope")),
            ),
            (
                &["Bearer resource_metadata=https://a.example/meta?x=1, error=invalid_token"],
                Some(("https://a.example/meta?x=1", "", "invalid_token")),
            ),
            (
                &[r#"Basic realm="scope=no", Bearer scope="yes", DPoP scope="other""#],
                Some(("", "yes", "")),
            ),
            (
                &["Negotiate abc==", r#"Bearer scope="s""#],
                Some(("", "s", "")),
            ),
            (&[r#"Basic scope="read""#], None),
            (&[r#"Bearer scope="open"#], Some(("", "open", ""))),
            (&[], None),
        ];
        for (headers, expected) in cases {
            let expected = expected
                .map(|(a, b, c): (&str, &str, &str)| (a.to_owned(), b.to_owned(), c.to_owned()));
            assert_eq!(parsed(headers), expected, "{headers:?}");
        }
    }
}
