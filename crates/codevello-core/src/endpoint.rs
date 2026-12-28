//! Whether an address is safe to send a credential to.

use crate::config::DataBoundary;
use std::net::IpAddr;
use url::{Host, Url};

/// Whether `url` names this machine, which nothing sent to it leaves.
pub fn is_loopback(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain(name)) => name == "localhost",
        Some(Host::Ipv4(address)) => address.is_loopback(),
        Some(Host::Ipv6(address)) => address.is_loopback(),
        None => false,
    }
}

/// Whether others on the network can read what is sent to `url`. A private address does not
/// change that: it says who may connect, not who listens.
pub fn is_exposed(url: &Url) -> bool {
    url.scheme() != "https" && !is_loopback(url)
}

/// Whether two addresses lead to the same place: scheme, host and port. A credential was given
/// for one place and must not follow to another.
pub fn same_origin(one: &str, other: &str) -> bool {
    let origin = |address: &str| Some(Url::parse(address.trim()).ok()?.origin());
    origin(one).is_some_and(|one| origin(other) == Some(one))
}

/// Where an endpoint sits, judged by its address alone. Whatever is not provably on this
/// machine or in a private network counts as external: a cloud endpoint must never be shown
/// as the company's own, and a repository may switch a session to internal profiles only.
pub fn boundary_of(base_url: &str) -> DataBoundary {
    let url = Url::parse(base_url).ok();
    let host = url.as_ref().and_then(Url::host_str);
    let host = host.unwrap_or_default().trim_matches(['[', ']']);
    match host.parse::<IpAddr>() {
        Ok(ip) if ip.is_loopback() => DataBoundary::Local,
        Ok(IpAddr::V4(ip)) if ip.is_private() => DataBoundary::Internal,
        Err(_) if host == "localhost" => DataBoundary::Local,
        _ => DataBoundary::External,
    }
}

/// The PEM file with further certificate authorities to trust, and the setting that names it:
/// `configured` (from `ca_cert_path`) or else the environment. `NODE_EXTRA_CA_CERTS` is honoured
/// because machines behind a TLS-inspecting proxy that run Node-based tools have it set already.
pub fn ca_bundle(configured: Option<&str>) -> Option<(&'static str, String)> {
    let env = |name| std::env::var(name).ok();
    let sources = [
        ("ca_cert_path", configured.map(str::to_owned)),
        ("CODEVELLO_CA_CERT", env("CODEVELLO_CA_CERT")),
        ("NODE_EXTRA_CA_CERTS", env("NODE_EXTRA_CA_CERTS")),
    ];
    let mut named = sources.into_iter().filter_map(|(source, path)| {
        let path = path?.trim().to_owned();
        (!path.is_empty()).then_some((source, path))
    });
    named.next()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::DataBoundary::{External, Internal, Local};

    #[test]
    fn only_addresses_that_cannot_be_public_are_labelled_local_or_internal() {
        // (base URL, boundary of a new connection)
        let cases = [
            ("http://localhost:11434/v1", Local),
            ("http://127.0.0.1:8080", Local),
            ("http://[::1]:8080/v1", Local),
            ("https://10.2.3.4/v1", Internal),
            ("http://192.168.1.20:4000", Internal),
            ("https://api.openai.com/v1", External),
            ("https://ai.example.internal/v1", External),
            ("https://localhost.example.com/v1", External),
            ("https://8.8.8.8/v1", External),
            ("not a url", External),
        ];
        for (base_url, expected) in cases {
            assert_eq!(boundary_of(base_url), expected, "{base_url}");
        }
    }

    #[test]
    fn a_place_is_scheme_host_and_port() {
        // (one address, another, same place)
        let cases = [
            (
                "https://ai.example/v1",
                "https://AI.example:443/v2?x=1",
                true,
            ),
            ("http://localhost:11434", "http://localhost:11434/v1", true),
            ("https://ai.example", "http://ai.example", false),
            ("https://ai.example", "https://ai.example:8443", false),
            ("https://ai.example", "https://ai.example.org", false),
            (
                "https://ai.example",
                "https://ai.example@other.example",
                false,
            ),
            ("", "", false),
            ("not a url", "not a url", false),
        ];
        for (one, other, same) in cases {
            assert_eq!(same_origin(one, other), same, "{one} {other}");
        }
    }

    #[test]
    fn only_https_and_this_machine_are_private() {
        // (address, exposed)
        let cases = [
            ("https://ai.example.internal/v1", false),
            ("http://localhost:11434/v1", false),
            ("http://LOCALHOST/v1", false),
            ("http://127.0.0.1:4000", false),
            ("http://127.8.0.1", false),
            ("http://[::1]:8080", false),
            ("http://192.168.1.20:4000", true),
            ("http://10.0.0.5", true),
            ("http://ai.example.internal/v1", true),
            ("http://localhost.example.com", true),
            ("http://127.0.0.1.example.com", true),
            ("http://127.0.0.1@example.com", true),
            ("http://0.0.0.0:8080", true),
        ];
        for (address, exposed) in cases {
            assert_eq!(
                is_exposed(&Url::parse(address).unwrap()),
                exposed,
                "{address}"
            );
        }
    }
}
