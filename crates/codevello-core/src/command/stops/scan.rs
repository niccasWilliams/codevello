//! Searches text nobody can take apart for the commands the auto mode stops for.

/// Words that are the name of a program and hardly anything else.
const RIGHTS: &[&str] = &[
    "diskpart",
    "doas",
    "fdisk",
    "launchctl",
    "mkfs",
    "pkexec",
    "reboot",
    "runas",
    "shutdown",
    "sudo",
    "systemctl",
    "visudo",
    "wipefs",
];
/// What deletes or moves files, in a shell or in another language.
const DELETES: &[&str] = &[
    "clear-content",
    "erase",
    "move-item",
    "mv",
    "removedirs",
    "remove-item",
    "renamesync",
    "rimraf",
    "rm",
    "rmdir",
    "rmdirsync",
    "rm_r",
    "rm_rf",
    "rmsync",
    "rmtree",
    "shred",
    "unlink",
    "unlinksync",
];
/// The same as a pair, because each word alone means many things.
const DELETE_PAIRS: &[(&str, &str)] = &[
    ("file", "delete"),
    ("dir", "delete"),
    ("directory", "delete"),
    ("os", "remove"),
    ("os", "rename"),
    ("os", "replace"),
    ("shutil", "move"),
    ("fs", "rename"),
    ("deno", "remove"),
];
const GIT: &[&str] = &[
    "am",
    "checkout",
    "cherry-pick",
    "clean",
    "commit",
    "commit-tree",
    "filter-branch",
    "filter-repo",
    "merge",
    "push",
    "rebase",
    "reset",
    "restore",
    "revert",
    "send-email",
    "stash",
    "update-ref",
];
const PUBLISHERS: &[&str] = &[
    "aws",
    "az",
    "bun",
    "cargo",
    "cdk",
    "docker",
    "firebase",
    "fly",
    "flyctl",
    "gcloud",
    "gem",
    "gh",
    "glab",
    "helm",
    "heroku",
    "kubectl",
    "mvn",
    "netlify",
    "npm",
    "nuget",
    "pnpm",
    "podman",
    "poetry",
    "pulumi",
    "railway",
    "serverless",
    "terraform",
    "tofu",
    "twine",
    "uv",
    "vercel",
    "wrangler",
    "yarn",
];
const PUBLISHES: &[&str] = &[
    "apply",
    "create",
    "delete",
    "deploy",
    "destroy",
    "merge",
    "publish",
    "push",
    "release",
    "rollback",
    "unpublish",
    "up",
    "upgrade",
    "upload",
    "--prod",
];
/// Names of files with credentials that a program may be told to open.
const CREDENTIALS: &[&str] = &[
    ".env",
    ".npmrc",
    ".netrc",
    ".pypirc",
    ".git-credentials",
    "id_rsa",
    "id_ed25519",
];
/// How far behind the name of a program its command may stand: options come first.
const REACH: usize = 6;

/// Why the text has to be shown, if one of the commands could be in it.
pub(super) fn scan(text: &str) -> Option<String> {
    let text = joined(text);
    let words: Vec<String> = text
        .split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_')))
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect();
    let found = |what: &str| Some(format!("`{what}` may be in what it runs"));
    for (at, word) in words.iter().enumerate() {
        let word = word.as_str();
        let next = words.get(at + 1).map(String::as_str);
        let near = &words[at + 1..words.len().min(at + 1 + REACH)];
        let follows = |list: &[&str]| {
            let hit = near.iter().find(|word| list.contains(&word.as_str()));
            hit.map(|verb| format!("{word} {verb}"))
        };
        if RIGHTS.contains(&word) || DELETES.contains(&word) {
            return found(word);
        }
        if let Some(verb) = word.strip_prefix("git-").filter(|verb| GIT.contains(verb)) {
            return found(&format!("git {verb}"));
        }
        let hit = match word {
            "git" => follows(GIT),
            _ if PUBLISHERS.contains(&word) => follows(PUBLISHES),
            _ => None,
        };
        if let Some(command) = hit {
            return found(&command);
        }
        let pair = next.is_some_and(|next| DELETE_PAIRS.contains(&(word, next)));
        if pair {
            return found(&format!("{word}.{}", next.unwrap_or_default()));
        }
    }
    let mut names = text.split(|c: char| {
        c.is_whitespace()
            || matches!(
                c,
                '/' | '\\' | '(' | ')' | '=' | ':' | ',' | ';' | '\'' | '"'
            )
    });
    names
        .find(|name| CREDENTIALS.contains(name) || name.starts_with(".env."))
        .map(|name| format!("`{name}` may hold credentials"))
}

/// The text without what splits a word only to the eye: `gi''t`, `g\it`, `'gi' + 't'`.
fn joined(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let is_quote = |c: char| matches!(c, '\'' | '"');
    let mut out = String::new();
    let mut at = 0;
    while let Some(c) = chars.get(at).copied() {
        if is_quote(c) {
            let mut ahead = at + 1;
            while chars.get(ahead).is_some_and(|c| *c == ' ') {
                ahead += 1;
            }
            if matches!(chars.get(ahead), Some('+' | '.')) {
                ahead += 1;
                while chars.get(ahead).is_some_and(|c| *c == ' ') {
                    ahead += 1;
                }
            }
            let closes = chars.get(ahead).copied().is_some_and(is_quote);
            let put_together = chars[at + 1..ahead.min(chars.len())].contains(&'+')
                || chars[at + 1..ahead.min(chars.len())].contains(&'.');
            if closes && (ahead == at + 1 || put_together) {
                at = ahead + 1;
                continue;
            }
            let within = out.ends_with(char::is_alphanumeric)
                && chars.get(at + 1).is_some_and(|c| c.is_alphanumeric());
            if !within {
                out.push(' ');
            }
            at += 1;
            continue;
        }
        if c == '\\' {
            match chars.get(at + 1) {
                Some('n' | 't' | '\n') => {
                    out.push(' ');
                    at += 2;
                }
                _ => at += 1,
            }
            continue;
        }
        out.push(c);
        at += 1;
    }
    out
}

/// Ways of other languages to run a command or a text.
const RUNS: &[&str] = &[
    "system(",
    "popen(",
    "execsync(",
    "exec(",
    "eval(",
    "spawn(",
    "spawnsync(",
    "subprocess.run(",
    "subprocess.call(",
    "check_output(",
    "check_call(",
    "execvp(",
    "execfile(",
    "execfilesync(",
    "invoke-expression",
];
const DECODES: &[&str] = &[
    "b64decode",
    "base64",
    "atob",
    "fromhex",
    "unhexlify",
    "fromcharcode",
    "chr(",
    "rot13",
    "decompress",
    "\\x",
    "\\u",
    "[::-1]",
    ".reverse",
    ".join(",
    ".replace(",
];
const WRITES: &[&str] = &[
    "write_text",
    "write_bytes",
    "writefile",
    "appendfile",
    "copyfile",
    "file_put_contents",
    "'w'",
    "\"w\"",
    "'a'",
    "\"a\"",
    "'wb'",
    "\"wb\"",
    "print >",
    "print>",
    "shutil.copy",
    "chmod",
    "chdir",
    "symlink",
];

/// Whether the first argument of a call is a text, or a list of texts, that is all there.
fn is_literal(arguments: &str) -> bool {
    let variable = |text: &str| text.contains(['$', '{', '%', '+']);
    let Some(quote) = arguments.chars().next() else {
        return false;
    };
    let rest = &arguments[quote.len_utf8()..];
    match quote {
        '[' => {
            let list = rest.split(']').next().unwrap_or_default();
            // Every other part stands between the texts, where a name would be a variable.
            let mut between = list.split(['\'', '"']).step_by(2);
            !variable(list)
                && between.all(|part| part.chars().all(|c| c == ',' || c.is_whitespace()))
        }
        '\'' | '"' | '`' => rest.split_once(quote).is_some_and(|(text, after)| {
            !variable(text) && after.trim_start().starts_with([',', ')'])
        }),
        _ => false,
    }
}

/// Why a program written on the command line, in another language than a shell's, has to be
/// shown. `certain` says that the text is all there: no variable was put into it.
pub(super) fn program(text: &str, certain: bool) -> Option<String> {
    if let Some(why) = scan(text) {
        return Some(why);
    }
    let lower = text.to_lowercase();
    for call in RUNS {
        for (at, _) in lower.match_indices(call) {
            let before = &lower[..at];
            // `pattern.exec(text)` searches, and `retrieval(` is another word.
            let other = before.ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
                || (*call == "exec(" && before.ends_with('.') && !before.ends_with("process."));
            let literal = is_literal(lower[at + call.len()..].trim_start());
            let decodes = DECODES.iter().any(|way| lower.contains(way));
            if !other && (!certain || !literal || decodes) {
                return Some("it runs a command that is worked out by a program".to_owned());
            }
        }
    }
    let steers = [
        "system $", "exec $", "| \"sh", "|\"sh", "| \"bash", "|\"bash", "qx",
    ];
    if steers.iter().any(|way| lower.contains(way)) {
        return Some("it runs a command that is worked out by a program".to_owned());
    }
    let quoted = text.split(['\'', '"', '`']).skip(1).step_by(2);
    let outside = |path: &&str| {
        let far = path.starts_with(['/', '~']) || path.starts_with("..") || path.contains(":\\");
        far && path.len() > 1 && !path.starts_with("/tmp/") && !path.starts_with("/dev/")
    };
    let writes = WRITES.iter().any(|way| lower.contains(way));
    let mut far = quoted.filter(outside);
    match far.next() {
        Some(path) if writes => Some(format!("it may write to `{path}`, outside the project")),
        _ => None,
    }
}

/// Why an expression of PowerShell that calls into .NET has to be shown.
pub(super) fn methods(text: &str) -> Option<String> {
    let lower = text.to_lowercase();
    let calls = [
        "::delete",
        "::move",
        "::copy",
        "::replace",
        "::write",
        "::append",
        "::create",
        "::start",
        "::setaccesscontrol",
        "::setenvironmentvariable",
        ".delete",
        ".moveto",
        ".copyto",
        ".invoke",
        ".run",
        ".exec",
        ".shellexecute",
        ".kill",
        "]::new",
    ];
    let known = ["::createdirectory"];
    let hit = calls.iter().any(|call| lower.contains(call));
    (hit && !known.iter().any(|call| lower.contains(call)))
        .then(|| "it calls something that can change files or start programs".to_owned())
}
