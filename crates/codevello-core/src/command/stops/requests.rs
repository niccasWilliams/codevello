//! Requests to other machines, and which machine that is.
//!
//! What a request changes on the other side cannot be told in general. Some say it themselves:
//! the methods `PUT`, `PATCH` and `DELETE`, a file that is sent, and `POST` to a forge, where that
//! opens merge requests and publishes releases. Any other `POST` is as often a question.

use super::files::{CURL, WGET};
use super::line::{Known, Word};
use super::options::{operands, read, Shape};
use super::{stop, Outcome, Place, State};
use crate::command::Syntax;

#[rustfmt::skip]
const HTTPIE: Shape = Shape {
    letters: "aAopPs",
    longs: &[
        "--auth", "--auth-type", "--bearer", "--boundary", "--cert", "--cert-key", "--max-redirects", "--output",
        "--print", "--proxy", "--raw", "--response-charset", "--session", "--session-read-only", "--style", "--timeout",
        "--verify", "--format-options",
    ],
};
const HTTPIES: &[&str] = &["http", "https", "xh", "xhs"];
/// The parameters of `Invoke-RestMethod` that take a value. Any clear beginning names them.
#[rustfmt::skip]
const PARAMETERS: &[&str] = &[
    "-uri", "-method", "-custommethod", "-infile", "-form", "-body", "-headers", "-authentication", "-certificate",
    "-certificatethumbprint", "-connectiontimeoutseconds", "-contenttype", "-credential", "-erroraction",
    "-errorvariable", "-maximumredirection", "-maximumretrycount", "-operationtimeoutseconds", "-outfile",
    "-outvariable", "-proxy", "-proxycredential", "-responseheadersvariable", "-retryintervalsec", "-sessionvariable",
    "-sslprotocol", "-statuscodevariable", "-timeoutsec", "-token", "-transferencoding", "-useragent",
    "-warningaction", "-websession",
];

/// Whether `name` sends requests.
pub(super) fn is_known(name: &str) -> bool {
    matches!(
        name,
        "curl"
            | "curlie"
            | "wget"
            | "wget2"
            | "invoke-restmethod"
            | "irm"
            | "invoke-webrequest"
            | "iwr"
    ) || HTTPIES.contains(&name)
}

/// What a request says about itself.
#[derive(Default)]
struct Request {
    /// In capitals.
    methods: Vec<String>,
    /// A variable decides what is done.
    unclear: bool,
    addresses: Vec<Word>,
    sends_file: bool,
    bodies: Vec<Word>,
}

impl Request {
    fn takes_method(&mut self, word: &Word) {
        if word.known == Known::Exactly {
            self.methods.push(word.text.to_uppercase());
        } else {
            self.unclear = true;
        }
    }

    fn is(&self, methods: &[&str]) -> bool {
        self.methods
            .iter()
            .any(|method| methods.contains(&method.as_str()))
    }
}

/// The host in an address, in small letters. `None` where a variable decides.
pub(super) fn host(word: &Word) -> Option<String> {
    let text = word.text.as_str();
    let text = match word.known {
        Known::Exactly | Known::OneOf if !word.guessed => text,
        _ => {
            let certain = text.get(..word.gap)?;
            let behind = text.get(word.tail..).unwrap_or_default();
            let start = certain.find("://").map_or(0, |at| at + 3);
            if certain[start..].contains(['/', ':', '?', '#'])
                && !certain[start..].contains('@')
                && !behind.contains('@')
            {
                certain
            } else {
                // `postgres://app:$PASSWORD@localhost/app`.
                behind
                    .split_once('@')
                    .filter(|(_, host)| host.contains(['/', ':', '?']))?
                    .1
            }
        }
    };
    let text = text.split_once("://").map_or(text, |(_, rest)| rest);
    if text.contains('\\') {
        return Some(text.to_lowercase());
    }
    let end = text.find(['/', '?', '#']).unwrap_or(text.len());
    let host = text[..end].rsplit('@').next().unwrap_or_default();
    let host = match host.strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or_default(),
        None => host.split(':').next().unwrap_or_default(),
    };
    Some(host.to_lowercase())
}

/// Whether a host is this machine.
pub(super) fn is_local(host: &str) -> bool {
    let mut parts = host.split('.');
    let loops = parts.next() == Some("127")
        && host.split('.').count() == 4
        && parts.all(|part| part.parse::<u8>().is_ok());
    loops
        || matches!(host, "localhost" | "::1" | "host.docker.internal")
        || host
            .strip_suffix(".localhost")
            .is_some_and(|name| !name.is_empty())
}

/// Whether an address belongs to the API of GitHub or GitLab, also one that somebody runs.
fn is_forge(address: &Word, source: &str) -> bool {
    let text = address.text.to_lowercase();
    let host = host(address).unwrap_or_default();
    let labels = || host.split('.');
    let named = labels().any(|part| part.starts_with("github") || part.starts_with("gitlab"));
    let is_api = labels()
        .next()
        .is_some_and(|part| matches!(part, "api" | "uploads"))
        || text.contains("/api/");
    let set_by_pipeline = host.is_empty()
        && ["CI_API_V4_URL", "CI_API_GRAPHQL_URL", "GITHUB_API_URL"]
            .iter()
            .any(|name| source.contains(name));
    (named && is_api) || text.contains("/api/v4/") || set_by_pipeline
}

impl State<'_> {
    pub(super) fn requests(&mut self, name: &str, arguments: &[Word]) -> Outcome {
        if !is_known(name) {
            return Ok(());
        }
        let cmdlet = self.syntax == Syntax::PowerShell
            && (name.starts_with("invoke-")
                || matches!(name, "irm" | "iwr")
                || (matches!(name, "curl" | "wget") && has_parameters(arguments)));
        let request = if cmdlet {
            self.of_cmdlet(name, arguments)?
        } else if HTTPIES.contains(&name) {
            of_httpie(arguments)
        } else if name.starts_with("wget") {
            of_wget(arguments)
        } else {
            of_curl(arguments)
        };
        self.may_send(name, &request)
    }

    fn may_send(&self, name: &str, request: &Request) -> Outcome {
        let away = |address: &Word| {
            // Seen from another machine, `localhost` is that one.
            self.place == Place::Away
                || host(address).is_none_or(|host| !host.is_empty() && !is_local(&host))
                || self.source.contains("localhost$")
        };
        if !request.addresses.is_empty() && !request.addresses.iter().any(away) {
            return Ok(());
        }
        let changes = ["PUT", "PATCH", "DELETE"];
        if let Some(method) = request
            .methods
            .iter()
            .find(|method| changes.contains(&method.as_str()))
        {
            return stop(format!("`{name}` sends `{method}` to another machine"));
        }
        if request.unclear {
            return stop(format!(
                "it cannot be told in advance what `{name}` does on another machine"
            ));
        }
        if request.sends_file {
            return stop(format!("`{name}` sends a file to another machine"));
        }
        let forge = |address: &&Word| away(address) && is_forge(address, &self.source);
        if let Some(address) = request
            .addresses
            .iter()
            .find(forge)
            .filter(|_| request.is(&["POST"]))
        {
            let text = address.text.to_lowercase();
            let asks = text.contains("graphql")
                && !request.bodies.is_empty()
                && request.bodies.iter().all(|body| {
                    let known = body.known == Known::Exactly && !body.text.contains("=@");
                    known && !body.text.starts_with('@') && !body.text.contains("mutation")
                });
            let path = text.split('?').next().unwrap_or_default();
            if !asks && !path.contains("/search") {
                return stop(format!("`{name}` sends `POST` to the API of a forge"));
            }
        }
        Ok(())
    }

    fn of_cmdlet(&mut self, name: &str, arguments: &[Word]) -> Result<Request, super::Halt> {
        let mut words = Vec::new();
        for word in arguments {
            match word.text.strip_prefix('@').filter(|_| !word.quoted) {
                Some(table) => match self.entries(table) {
                    Some(entries) => words.extend(entries),
                    None => {
                        return stop(format!("it cannot be told in advance what `{name}` sends"))
                    }
                },
                None => words.push(word.clone()),
            }
        }
        let mut request = Request::default();
        let mut words = words.into_iter();
        while let Some(word) = words.next() {
            if !word.text.starts_with('-') || word.quoted {
                if request.addresses.is_empty() {
                    request.addresses.push(word);
                }
                continue;
            }
            let lower = word.text.to_lowercase();
            let (option, own) = match lower.split_once(':') {
                Some((option, value)) if !value.is_empty() => (
                    option.to_owned(),
                    Some(word.with(&word.text[word.text.len() - value.len()..])),
                ),
                _ => (lower.trim_end_matches(':').to_owned(), None),
            };
            let Some(parameter) = PARAMETERS
                .iter()
                .find(|known| known.starts_with(option.as_str()))
            else {
                continue;
            };
            let Some(value) = own.or_else(|| words.next()) else {
                break;
            };
            match *parameter {
                "-uri" => request.addresses.insert(0, value),
                "-method" | "-custommethod" => request.takes_method(&value),
                "-infile" => request.sends_file = true,
                "-form" => {
                    let source = self.source.to_lowercase();
                    let files = ["get-item", "gi ", "fileinfo", "get-childitem"];
                    request.sends_file |= files.iter().any(|sign| source.contains(sign));
                }
                "-body" => request.bodies.push(value),
                _ => {}
            }
        }
        request.addresses.truncate(1);
        Ok(request)
    }

    /// What stands in `$name = @{ … }`, as the parameters it is for. `None` if it may hold more.
    fn entries(&mut self, name: &str) -> Option<Vec<Word>> {
        let lower = self.source.to_lowercase();
        self.spend(lower.len()).ok()?;
        let name = name.to_lowercase();
        let starts = [format!("${name} = @{{"), format!("${name}=@{{")];
        let (at, sign) = starts
            .iter()
            .find_map(|sign| Some((lower.find(sign)?, sign)))?;
        let changed = ["=", " =", " +", "+", ".", "["]
            .iter()
            .map(|end| lower.matches(&format!("${name}{end}")).count())
            .sum::<usize>();
        // Small letters may take more room than large ones; then the places do not fit.
        if changed != 1 || lower.len() != self.source.len() {
            return None;
        }
        let body = self.source.get(at + sign.len()..)?.to_owned();
        let mut depth = 1;
        let mut words = Vec::new();
        for line in body.split(['\n', ';']) {
            if depth == 1 {
                if let Some((key, value)) = line.split_once('=') {
                    let key = key.trim().trim_matches(['"', '\'']);
                    words.push(Word::plain(&format!("-{key}")));
                    words.push(self.entry(value.trim().trim_end_matches('}').trim()));
                }
            }
            for c in line.chars() {
                match c {
                    '{' => depth += 1,
                    '}' => depth -= 1,
                    _ => {}
                }
                if depth == 0 {
                    return Some(words);
                }
            }
        }
        None
    }

    fn entry(&mut self, text: &str) -> Word {
        let read = self.beside(|state| super::line::Line::new(text, state).into_words());
        match read.as_deref() {
            Ok([word]) => word.clone(),
            _ => Word::unsure("", Known::No),
        }
    }
}

/// `curl` is the name of a cmdlet in one PowerShell and of the program in the other.
fn has_parameters(arguments: &[Word]) -> bool {
    arguments.iter().any(|word| {
        let option = word.text.to_lowercase();
        option.len() > 3
            && PARAMETERS
                .iter()
                .any(|known| known.starts_with(option.as_str()))
    })
}

fn of_curl(arguments: &[Word]) -> Request {
    let given = read(arguments, CURL);
    let mut request = Request {
        addresses: given.operands.clone(),
        ..Request::default()
    };
    request.addresses.extend(given.values(&["--url"]));
    for method in given.values(&["-X", "--request"]) {
        request.takes_method(&method);
    }
    let data = [
        "-d",
        "--data",
        "--data-ascii",
        "--data-binary",
        "--data-raw",
        "--data-urlencode",
        "--json",
    ];
    request.bodies = given.values(&data);
    let forms = given.values(&["-F", "--form"]);
    if request.methods.is_empty() && !(request.bodies.is_empty() && forms.is_empty()) {
        let method = if given.has(&["-G", "--get"]) {
            "GET"
        } else {
            "POST"
        };
        request.methods.push(method.to_owned());
    }
    request.sends_file = given.has(&["-T", "--upload-file"])
        || forms
            .iter()
            .any(|form| form.text.contains("=@") || form.text.contains("=<"))
        || given
            .values(&["--data-binary"])
            .iter()
            .any(|data| data.text.starts_with('@'));
    request
}

fn of_wget(arguments: &[Word]) -> Request {
    let given = read(arguments, WGET);
    let mut request = Request {
        addresses: given.operands.clone(),
        ..Request::default()
    };
    for method in given.values(&["--method"]) {
        request.takes_method(&method);
    }
    request.bodies = given.values(&["--post-data", "--body-data"]);
    request.sends_file = given.has(&["--post-file", "--body-file"]);
    if request.methods.is_empty() && !request.bodies.is_empty() {
        request.methods.push("POST".to_owned());
    }
    request
}

fn of_httpie(arguments: &[Word]) -> Request {
    let given = read(arguments, HTTPIE);
    let mut request = Request::default();
    let mut words = given.operands.iter().peekable();
    let verbs = ["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS"];
    let first = words.next_if(|word| {
        verbs.contains(&word.text.to_uppercase().as_str())
            || (word.known == Known::No && word.text.is_empty())
    });
    // One unknown word alone is the address.
    match first {
        Some(word) if words.peek().is_some() => request.takes_method(word),
        Some(word) => request.addresses.push(word.clone()),
        None => {}
    }
    if request.addresses.is_empty() {
        request.addresses.extend(words.next().cloned());
    }
    for item in words {
        // `name@file` sends the file, `name=value` a value and `Name:value` a header.
        let sign = item.text.find(['=', ':', '@']);
        request.sends_file |= sign.is_some_and(|at| item.text[at..].starts_with('@'));
        if item.text.contains('=') && !item.text.contains("==") {
            request.bodies.push(item.clone());
        }
    }
    if request.methods.is_empty() && !request.bodies.is_empty() {
        request.methods.push("POST".to_owned());
    }
    request
}

/// The words of a command that say on which machine its database is.
pub(super) fn servers(arguments: &[Word]) -> Vec<Word> {
    let mut found = Vec::new();
    for (at, word) in arguments.iter().enumerate() {
        let text = word.text.as_str();
        let lower = text.to_lowercase();
        let names = matches!(text, "-h" | "--host" | "--hostname" | "-S")
            || (lower.len() > 2 && "-serverinstance".starts_with(&lower));
        if names {
            found.extend(arguments.get(at + 1).cloned());
        } else if let Some(host) = text.strip_prefix("--host=") {
            found.push(word.with(host));
        } else if let Some(host) = text.strip_prefix("-h").or(text.strip_prefix("-S")) {
            found.push(word.with(host));
        } else if text.contains("://") && !text.contains(' ') {
            found.push(word.clone());
        } else if let Some(sign) = ["server=", "data source=", "host="]
            .iter()
            .find(|sign| lower.starts_with(*sign) || lower.contains(&format!(";{sign}")))
        {
            let start = lower.find(sign).unwrap_or_default() + sign.len();
            let host = text.get(start..).unwrap_or_default();
            found.push(word.with(host.split([';', ' ']).next().unwrap_or_default()));
        }
    }
    found
}

/// Whether the server of a database is another machine, as far as the word says it.
pub(super) fn is_away(server: &Word) -> bool {
    if server.text.contains("://") {
        return host(server).is_none_or(|host| !host.is_empty() && !is_local(&host));
    }
    if server.known != Known::Exactly {
        return true;
    }
    let text = server.text.to_lowercase();
    let text = text.strip_prefix("tcp:").unwrap_or(&text);
    // `localhost\SQLEXPRESS,1433`.
    let text = text.split(['\\', ',']).next().unwrap_or_default();
    // A path names a socket of this machine.
    let here = matches!(text, "" | "." | "(local)" | "(localdb)") || text.starts_with('/');
    let name = if text == "::1" {
        text
    } else {
        text.split(':').next().unwrap_or_default()
    };
    !here && !is_local(name)
}

/// The operands of a cmdlet that puts a path together, without the names of its parameters.
pub(super) fn path_of(name: &str, arguments: &[Word]) -> Option<String> {
    let parts = operands(arguments);
    let exact = !parts.is_empty() && parts.iter().all(|word| word.is_exact());
    let parts: Vec<&str> = parts.iter().map(|word| word.text.as_str()).collect();
    match (name, parts.as_slice()) {
        _ if !exact => None,
        ("join-path", [_, _, ..]) => Some(parts.join("\\")),
        ("resolve-path" | "rvpa" | "convert-path", [path]) => Some((*path).to_owned()),
        _ => None,
    }
}
