//! Failures that are known well enough to say what to do. Anything else gets no diagnosis: a
//! wrong one costs more time than none.

#![allow(
    clippy::unnecessary_wraps,
    reason = "the texts of all rules have one signature"
)]

use super::read::{Line, Part};
use super::reduce::{weight, Failing};
use super::Facts;
use crate::pipelines::RunState;
use regex::{Captures, Regex};
use std::borrow::Cow;
use std::sync::LazyLock;

const MAX_QUOTED: usize = 120;

pub(super) struct Found {
    pub text: String,
    pub at: Option<usize>,
}

struct Rule {
    pattern: Regex,
    say: fn(&Captures, &str) -> Option<String>,
}

fn quoted(text: &str) -> String {
    let short: String = text.trim().chars().take(MAX_QUOTED).collect();
    format!("`{short}`")
}

fn group<'a>(found: &'a Captures, name: &str) -> Option<&'a str> {
    found.name(name).map(|found| found.as_str())
}

/// `python:3.12` comes from Docker Hub; `registry.example.com/python:3.12` does not.
fn names_a_registry(image: &str) -> bool {
    let first = image.split('/').next().unwrap_or_default();
    image.contains('/') && (first.contains('.') || first.contains(':') || first == "localhost")
}

fn image_text(found: &Captures, line: &str) -> Option<String> {
    let image = group(found, "image").or_else(|| group(found, "image2"))?;
    let image = image.trim_end_matches([':', ',', '"']);
    let lower = line.to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|word| lower.contains(word));
    let shown = quoted(image);
    let why = if has(&["x509", "certificate"]) {
        "the runner does not trust the certificate of the registry. Its administrator has to add \
         the certificate authority to the runner"
            .to_owned()
    } else if has(&[
        "no such host",
        "i/o timeout",
        "dial tcp",
        "connection refused",
        "network is unreachable",
        "deadline exceeded",
        "client.timeout",
        "temporary failure",
    ]) {
        if names_a_registry(image) {
            "the runner cannot reach that registry. Check its address, and whether runners may \
             connect to it"
                .to_owned()
        } else {
            "the runner cannot reach Docker Hub, where images without an address come from. Put \
             the address of your own registry in front of it"
                .to_owned()
        }
    } else if has(&["toomanyrequests", "rate limit"]) {
        "Docker Hub limits how often images are taken. Use a copy in your own registry".to_owned()
    } else if has(&[
        "unauthorized",
        "denied",
        "authentication required",
        "no basic auth",
    ]) {
        if names_a_registry(image) {
            "the registry does not let the runner in, or the image is not there. Check its name, \
             and DOCKER_AUTH_CONFIG or the job token access of its project"
                .to_owned()
        } else {
            "there is no such public image. Check its name, or put the address of your registry \
             in front of it"
                .to_owned()
        }
    } else if has(&["not found", "manifest unknown", "does not exist"]) {
        "the registry has no such image or tag. Check the spelling, and whether it was pushed"
            .to_owned()
    } else {
        "the line says why. Check its name and the registry".to_owned()
    };
    Some(format!("The image {shown} could not be pulled: {why}."))
}

fn host_text(found: &Captures, _: &str) -> Option<String> {
    let host = ["a", "b", "c", "d", "e", "f"];
    let host = host.iter().find_map(|name| group(found, name));
    let place = host.map_or_else(|| "a host it needs".to_owned(), quoted);
    Some(format!(
        "The job cannot reach {place}. Runners often have no internet: use an address inside your \
         network, such as a mirror of the package index, or have a proxy set for the job."
    ))
}

fn certificate_text(_: &Captures, _: &str) -> Option<String> {
    Some(
        "The certificate of a server is not trusted inside the job. The image lacks the \
         certificate authority of your company: use an image that has it, or name the file, for \
         example in SSL_CERT_FILE, REQUESTS_CA_BUNDLE or NODE_EXTRA_CA_CERTS. Do not switch the \
         check off."
            .to_owned(),
    )
}

fn login_text(_: &Captures, _: &str) -> Option<String> {
    Some(
        "The registry or server refuses the login of this job. The token is missing, expired or \
         not allowed there. A protected variable is empty on a branch that is not protected, and \
         a job token works in another project only if that project allows it."
            .to_owned(),
    )
}

fn memory_text(_: &Captures, _: &str) -> Option<String> {
    Some(
        "The job most likely ran out of memory. Let it do less at once, or give it a runner with \
         more."
            .to_owned(),
    )
}

fn timeout_text(found: &Captures, _: &str) -> Option<String> {
    let after = group(found, "time").map_or_else(String::new, |time| format!(" of {time}"));
    Some(format!(
        "The job took longer than its limit{after}. See above where it stood still, or raise \
         `timeout` of the job. The runner may have a limit of its own."
    ))
}

fn variable_text(found: &Captures, _: &str) -> Option<String> {
    let names = ["a", "b", "c", "d"];
    let name = names.iter().find_map(|name| group(found, name))?;
    Some(format!(
        "The variable {} is not set in this job. If it is set in the project: a protected variable \
         exists only on protected branches and tags, and one with an environment only in jobs of \
         that environment.",
        quoted(name)
    ))
}

fn python_text(found: &Captures, _: &str) -> Option<String> {
    let name = group(found, "a").or_else(|| group(found, "b"))?;
    Some(format!(
        "The package index has no {} that fits. Check the name and version, whether that version \
         was published, whether the job uses the right index, and the Python version of the image.",
        quoted(name)
    ))
}

fn import_text(found: &Captures, _: &str) -> Option<String> {
    let name = group(found, "a").or_else(|| group(found, "b"))?;
    if name.starts_with(['.', '/']) {
        return Some(format!(
            "The file {} is imported and not there. Check the path, upper and lower case included, \
             and whether an earlier job has to build it.",
            quoted(name)
        ));
    }
    Some(format!(
        "The module {} is not installed in this job. Add it to the dependencies, or install them \
         before this command.",
        quoted(name)
    ))
}

fn npm_text(found: &Captures, _: &str) -> Option<String> {
    let name = group(found, "a").or_else(|| group(found, "b"));
    let name = name.map_or_else(
        || "a package".to_owned(),
        |name| quoted(name.trim_end_matches('.')),
    );
    Some(format!(
        "The npm registry has no {name}. Check the name and version, whether it was published, and \
         whether `.npmrc` leads to the right registry."
    ))
}

fn npm_conflict_text(_: &Captures, _: &str) -> Option<String> {
    Some(
        "The npm packages ask for versions that do not go together. The lines below name both \
         sides; change one of them in package.json and commit the lock file."
            .to_owned(),
    )
}

fn lock_text(_: &Captures, _: &str) -> Option<String> {
    Some(
        "package.json and the lock file do not match. Run `npm install` and commit the lock file."
            .to_owned(),
    )
}

fn exists_text(_: &Captures, _: &str) -> Option<String> {
    Some(
        "This version of the package is already published and cannot be uploaded again. Publish a \
         new version."
            .to_owned(),
    )
}

fn tests_text(line: &str) -> Option<String> {
    let found = TESTS_FAILED.captures(line)?;
    let count = found.get(1).or(found.get(2)).or(found.get(3))?.as_str();
    Some(if count == "1" {
        "A test failed.".to_owned()
    } else {
        format!("{count} tests failed.")
    })
}

fn command_text(found: &Captures, _: &str) -> Option<String> {
    let name = group(found, "a").or_else(|| group(found, "b"))?;
    Some(format!(
        "The program {} is not in the image of this job. Install it before, or use an image that \
         has it.",
        quoted(name)
    ))
}

/// The first that fits wins, so what causes others comes first.
static RULES: LazyLock<Vec<Rule>> = LazyLock::new(|| {
    type Say = fn(&Captures, &str) -> Option<String>;
    let rules: [(&str, Say); 14] = [
        (
            r#"(?x) [Ff]ailed\sto\spull\simage\s["'](?P<image>[^"']+)["']
             | (?:manifest\sfor|pull\saccess\sdenied\sfor)\s(?P<image2>\S+)"#,
            image_text,
        ),
        (
            r"(?:execution took longer than (?P<time>[\dhms.]+)|Job execution timeout|exceeded the maximum execution time)",
            timeout_text,
        ),
        (
            r"(?x) OOMKilled | heap\sout\sof\smemory | [Cc]annot\sallocate\smemory | OutOfMemoryError
             | ^MemoryError\b | std::bad_alloc | \bKilled$ | exit\s(?:code|status)\s137\b | signal:\s9,\sSIGKILL",
            memory_text,
        ),
        (
            r"(?x) x509: | SSL\scertificate\sproblem | CERTIFICATE_VERIFY_FAILED | SELF_SIGNED_CERT
             | self[-\s]signed\scertificate | unable\sto\sget\slocal\sissuer | UNABLE_TO_VERIFY_LEAF
             | PKIX\spath\sbuilding\sfailed | server\scertificate\sverification\sfailed",
            certificate_text,
        ),
        (
            r"(?x) Could\snot\sresolve\shost:\s(?P<a>[\w.\-]+)
             | lookup\s(?P<b>[\w.\-]+)[^:]*:\s(?:no\ssuch\shost|i/o\stimeout|Temporary)
             | getaddrinfo\s(?:ENOTFOUND|EAI_AGAIN)\s(?P<c>[\w.\-]+)
             | host='(?P<d>[\w.\-]+)'.*(?:Max\sretries|[Nn]ame\sresolution|unreachable|timed\sout)
             | Failed\sto\sconnect\sto\s(?P<e>[\w.\-]+)
             | Could\snot\sconnect\sto\s(?P<f>[\w\-]+\.[\w.\-]+)
             | Temporary\sfailure\s(?:in\sname\sresolution|resolving) | Name\sor\sservice\snot\sknown
             | Network\sis\sunreachable | No\sroute\sto\shost | bad\saddress\s'
             | dial\stcp\s\S+\s(?:i/o\stimeout|connect:)",
            host_text,
        ),
        (
            r"(?x) unauthorized:\s | denied:\s(?:requested\saccess|access\sforbidden) | HTTP\sBasic:\sAccess\sdenied
             | no\sbasic\sauth\scredentials | \b401\s(?:Client\sError|Unauthorized) | \bE401\b
             | Authentication\sfailed\sfor | incorrect\susername\sor\spassword",
            login_text,
        ),
        (
            r"(?x) File\salready\sexists | previously\spublished\sversions | EPUBLISHCONFLICT
             | [Pp]ackage\s(?:\S+\s)?already\sexists | version\salready\sexists
             | [Vv]alidation\sfailed:\sFile\sname\shas\salready\sbeen\staken
             | already\sexists\sat\shttps?: | status\scode\s409 | \b409\sConflict",
            exists_text,
        ),
        (
            r#"(?x) (?:^|\s|:)(?P<a>[A-Za-z_]\w*):\s(?:unbound\svariable|parameter\s(?:not\sset|null\sor\snot\sset))
             | KeyError:\s'(?P<b>[A-Z][A-Z0-9_]+)'
             | [Vv]ariable\s["'`$]*(?P<c>[A-Z][A-Z0-9_]+)["'`]*\s(?:is\s)?(?:not\sset|not\sdefined|missing|required|must\sbe\sset)
             | (?P<d>\b[A-Z][A-Z0-9]*_[A-Z0-9_]+)\s(?:is\snot\sset|is\srequired|must\sbe\sset|is\smissing)"#,
            variable_text,
        ),
        (
            r"(?x) No\smatching\sdistribution\sfound\sfor\s(?P<a>\S+)
             | satisfies\sthe\srequirement\s(?P<b>\S+)",
            python_text,
        ),
        (
            r"npm (?:ERR!|error) code ERESOLVE|ERESOLVE unable to resolve",
            npm_conflict_text,
        ),
        (
            r"can only install packages when your package\.json and package-lock|ERR_PNPM_OUTDATED_LOCKFILE|lockfile needs to be updated",
            lock_text,
        ),
        (
            r"(?x) npm\s(?:ERR!|error)\s(?:404\s+'(?P<a>[^']+)'\sis\snot | notarget\sNo\smatching\sversion\sfound\sfor\s(?P<b>\S+)
             | code\sE404)",
            npm_text,
        ),
        (
            r"(?x) ^(?:E\s+)?ModuleNotFoundError:\sNo\smodule\snamed\s'(?P<a>[^']+)'
             | ^\s*(?:Error:\s|Module\snot\sfound:\sError:\s|.*error\sTS2307:\s)(?:Cannot\sfind|Can't\sresolve)\s(?:module\s)?'(?P<b>[^']+)'",
            import_text,
        ),
        (
            r"(?x) (?::\s|^)(?:line\s\d+:\s)?(?P<a>[\w.\-/+]+):\s(?:command\s)?not\sfound$
             | exec:\s\x22(?P<b>[^\x22]+)\x22:\sexecutable\sfile\snot\sfound",
            command_text,
        ),
    ];
    let rule = |(pattern, say): (&str, Say)| Rule {
        pattern: Regex::new(pattern).expect("the pattern is valid"),
        say,
    };
    rules.into_iter().map(rule).collect()
});

/// The summary of pytest, Jest and Cargo.
static TESTS_FAILED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?x) ^=+\s(?:.*\s)?(\d+)\sfailed\b | ^Tests:\s+(\d+)\sfailed\b
        | ^test\sresult:\sFAILED\..*?(\d+)\sfailed",
    )
    .expect("the pattern is valid")
});
static EXIT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^ERROR: Job failed.*?exit (?:code|status) (\d+)").expect("the pattern is valid")
});

/// Known from the job alone.
fn from_facts(facts: &Facts) -> Option<String> {
    let tags = || {
        let tags: Vec<String> = facts.tags.iter().map(|tag| quoted(tag)).collect();
        tags.join(", ")
    };
    let no_runner = "Ask who runs the runners, or change `tags` to those of a runner this project \
                     may use. A runner for protected branches takes no jobs from others.";
    match facts.failure.as_deref()? {
        "stuck_pending_no_matching_runners" if facts.tags.is_empty() => Some(format!(
            "No runner takes this job: it has no tags, and no runner here takes jobs without. \
             {no_runner}"
        )),
        "stuck_pending_no_matching_runners" => Some(format!(
            "No runner has the tags {} of this job. {no_runner}",
            tags()
        )),
        "stuck_pending_with_matching_runners" => Some(
            "There are runners for this job, but none had time. Try again later, or ask for more."
                .to_owned(),
        ),
        "job_execution_timeout" | "server_timeout_running" => Some(
            "The job took longer than its limit. The end of the log shows where it stood still; \
             `timeout` of the job raises the limit."
                .to_owned(),
        ),
        _ => None,
    }
}

pub(super) fn diagnose(lines: &[Cow<Line>], facts: &Facts) -> Option<Found> {
    let stuck =
        |facts: &Facts| {
            let tags: Vec<String> = facts.tags.iter().map(|tag| quoted(tag)).collect();
            format!(
            "The job waits for a runner with {}. If that takes long, no runner has them, or none \
             has time.",
            if tags.is_empty() { "no tags".into() } else { format!("the tags {}", tags.join(", ")) }
        )
        };
    if facts.state == RunState::Pending && lines.is_empty() {
        let text = stuck(facts);
        return Some(Found { text, at: None });
    }
    if facts.state != RunState::Failed {
        return None;
    }
    if lines.is_empty() {
        let general = "This job never ran: GitLab gave it up while it waited";
        let text = from_facts(facts).or_else(|| match facts.failure.as_deref()? {
            "stuck_or_timeout_failure" => Some(format!(
                "{general}. Most likely no runner has its tags or time for it."
            )),
            _ => None,
        });
        return text.map(|text| Found { text, at: None });
    }
    let failing = Failing::find(lines);
    let candidates = || {
        let range = failing.range.clone();
        range.filter(|&at| lines[at].part != Part::AfterScript && !lines[at].command)
    };
    // What a failed test prints is about the test and not about the job.
    let tests = candidates().rfind(|&at| TESTS_FAILED.is_match(&lines[at].text));
    for rule in RULES.iter() {
        let hits = candidates().filter(|&at| {
            let line = &lines[at].text;
            let of_job = tests.is_none() || line.starts_with("ERROR: Job failed");
            of_job && rule.pattern.is_match(line)
        });
        // The one that sounds most like the reason, of those the last.
        let Some(at) = hits.max_by_key(|&at| (weight(&lines[at]), at)) else {
            continue;
        };
        let line = &lines[at].text;
        let text = rule.pattern.captures(line);
        if let Some(text) = text.and_then(|found| (rule.say)(&found, line)) {
            return Some(Found { text, at: Some(at) });
        }
    }
    if let Some(text) = from_facts(facts) {
        return Some(Found { text, at: None });
    }
    if let Some(text) = tests.and_then(|at| tests_text(&lines[at].text)) {
        return Some(Found { text, at: tests });
    }
    let verdict = lines.iter().rposition(|line| EXIT.is_match(&line.text))?;
    let code = EXIT.captures(&lines[verdict].text)?[1].to_owned();
    let command = failing.command.map(|at| {
        let command = lines[at].text.trim_start_matches("$ ");
        quoted(command.split(" # collapsed").next().unwrap_or(command))
    });
    let text = match command {
        Some(command) => format!("The command {command} ended with exit code {code}."),
        None => format!("The script ended with exit code {code}."),
    };
    Some(Found {
        text,
        at: Some(verdict),
    })
}
