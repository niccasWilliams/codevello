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
    "removesync",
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
    ("index", "commit"),
    ("origin", "push"),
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
    search(text, true)
}

/// The same for a text that may delete files where it runs.
pub(super) fn scan_commands(text: &str) -> Option<String> {
    search(text, false)
}

/// Whether the text names something that deletes or moves files.
pub(super) fn deletes(text: &str) -> bool {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_')))
        .any(|word| DELETES.contains(&word.to_lowercase().as_str()))
}

fn search(text: &str, deletes: bool) -> Option<String> {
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
        if RIGHTS.contains(&word) || (deletes && DELETES.contains(&word)) {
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
        .find(|name| {
            let example = [".example", ".sample", ".template"]
                .iter()
                .any(|end| name.ends_with(end));
            CREDENTIALS.contains(name) || (name.starts_with(".env.") && !example)
        })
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
#[rustfmt::skip]
const RUNS: &[&str] = &[
    "system(", "popen(", "execsync(", "exec(", "eval(", "spawn(", "spawnsync(", "subprocess.run(",
    "subprocess.call(", "check_output(", "check_call(", "execvp(", "execfile(", "execfilesync(",
    "invoke-expression",
];
#[rustfmt::skip]
const DECODES: &[&str] = &[
    "b64decode", "base64", "atob", "fromhex", "unhexlify", "fromcharcode", "chr(", "rot13", "decompress", "\\x",
    "\\u", "[::-1]", ".reverse", ".join(", ".replace(",
];
/// Calls that move their first argument to their second one.
#[rustfmt::skip]
const MOVE_CALLS: &[&str] = &["os.rename(", "os.replace(", "shutil.move(", "renamesync(", "fs.rename("];
/// Calls that say which files a program goes through.
#[rustfmt::skip]
const SOURCES: &[&str] = &["os.walk(", "os.listdir(", "os.scandir(", "glob.glob(", "glob.iglob(", "path(", "readdirsync("];
/// Calls and words in which a program deletes a file it has found, or puts it elsewhere.
#[rustfmt::skip]
const DELETES_FOUND: &[&str] = &[
    "os.remove", "os.unlink", "os.rmdir", "os.rename", "os.replace", "shutil.rmtree", "shutil.move", ".unlink(",
    ".rmdir(", "unlinksync", "rmsync", "rmdirsync", "renamesync",
];
/// Where a program may get names of files from that are not written down in it.
#[rustfmt::skip]
const ELSEWHERE: &[&str] = &["argv", "environ", "process.env", "getenv", "input(", "stdin", "getcwd", "cwd(", ".parent", "pardir", "open("];
/// Calls that delete what their first argument names.
#[rustfmt::skip]
const DELETE_CALLS: &[&str] = &[
    "deno.remove(", "deno.removesync(", "file.delete(", "fileutils.rm_rf(", "fileutils.rm_r(", "fileutils.rm(", "fs.rm(", "fs.unlink(", "os.remove(",
    "os.rmdir(", "os.unlink(", "rmdirsync(", "rmsync(", "shutil.rmtree(", "unlinksync(", "dir.rmdir(",
];
#[rustfmt::skip]
const WRITES: &[&str] = &[
    "write_text", "write_bytes", "writefile", "appendfile", "copyfile", "file_put_contents", "print >", "print>",
    "printf >", "shutil.copy", "shutil.move", "chmod", "chdir", "symlink", "createwritestream", "file.write",
    "io.write", ".rename(", ".touch(", "truncate", "openw", ".unlink(", ".rmdir(", ".replace(path", "copytree",
    "cpsync", "mkdir", "outputstream", "filewriter", "writealltext",
];
/// Ways to name the home directory without writing it down.
const HOMES: &[&str] = &[
    "expanduser",
    "homedir(",
    ".home()",
    "'home'",
    "\"home\"",
    "env.home",
    "userprofile",
    "dir.home",
];

/// What a program in another language does, as far as it is written down as a plain text.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Act {
    /// It hands a line to a shell.
    Shell(String),
    /// It starts a program with its arguments.
    Starts(Vec<String>),
    /// It deletes a file or a folder.
    Deletes(String),
}

fn reads_as_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// The text in quotes at the start, and what stands behind it. `None` where a variable could be
/// put into it.
fn quoted(text: &str) -> Option<(&str, &str)> {
    let quote = text
        .chars()
        .next()
        .filter(|c| matches!(c, '\'' | '"' | '`'))?;
    let (body, behind) = text[1..].split_once(quote)?;
    let plain = !body.is_empty() && !body.contains(['$', '\\', '{', '%']);
    plain.then_some((body, behind))
}

/// A list of texts in brackets at the start.
fn list(text: &str) -> Option<(Vec<String>, &str)> {
    let mut rest = text.strip_prefix('[')?.trim_start();
    let mut words = Vec::new();
    loop {
        if let Some(behind) = rest.strip_prefix(']') {
            return Some((words, behind));
        }
        let (word, behind) = quoted(rest)?;
        words.push(word.to_owned());
        let behind = behind.trim_start();
        rest = match behind.strip_prefix(',') {
            Some(behind) => behind.trim_start(),
            None => behind,
        };
    }
}

/// The arguments of a call that runs something, if they are all there. Returns what is behind.
fn runs_literally(arguments: &str) -> Option<(Act, &str)> {
    let arguments = arguments.trim_start();
    if let Some((words, behind)) = list(arguments) {
        let first = words.first()?;
        // `['sh', '-c', …]` is looked into like any other command.
        return (!first.is_empty()).then_some((Act::Starts(words), behind));
    }
    let (first, behind) = quoted(arguments)?;
    let behind = behind.trim_start();
    if behind.starts_with(')') {
        return Some((Act::Shell(first.to_owned()), behind));
    }
    let more = behind.strip_prefix(',')?.trim_start();
    if let Some((words, behind)) = list(more) {
        let whole = std::iter::once(first.to_owned()).chain(words);
        return Some((Act::Starts(whole.collect()), behind));
    }
    let named = more.trim_start_matches(reads_as_word);
    let options =
        more.starts_with('{') || (named.len() < more.len() && named.trim_start().starts_with('='));
    options.then(|| (Act::Shell(first.to_owned()), more))
}

/// The calls that move a file, where both names are written down: these, and the place of the call.
fn moved(text: &str, lower: &str) -> Vec<(String, String, usize, usize)> {
    let mut found = Vec::new();
    for call in MOVE_CALLS {
        for (at, _) in lower.match_indices(call) {
            let from = at + call.len();
            let both = quoted(text[from..].trim_start()).and_then(|(source, behind)| {
                let (target, behind) = quoted(behind.trim_start().strip_prefix(',')?.trim_start())?;
                behind
                    .trim_start()
                    .starts_with(')')
                    .then_some((source, target, behind))
            });
            if let Some((source, target, behind)) = both {
                let end = text.len() - behind.len();
                found.push((source.to_owned(), target.to_owned(), at, end));
            }
        }
    }
    found
}

/// The folders a program goes through whose files it deletes, if they are all written down.
fn goes_through(text: &str, lower: &str) -> Option<Vec<String>> {
    let elsewhere = ELSEWHERE.iter().chain(HOMES);
    let mut elsewhere = elsewhere.chain(DECODES.iter().filter(|way| **way != ".join("));
    let climbs = text.contains("..") || text.contains(".git");
    if climbs || elsewhere.any(|way| lower.contains(way)) {
        return None;
    }
    let mut folders = Vec::new();
    for call in SOURCES {
        for (at, _) in lower.match_indices(call) {
            if lower[..at].ends_with(reads_as_word) {
                continue;
            }
            let (folder, _) = quoted(text[at + call.len()..].trim_start())?;
            // All there is would be the project itself.
            if folder.chars().all(|c| "*./?".contains(c)) {
                return None;
            }
            folders.push(folder.to_owned());
        }
    }
    let far = |piece: &str| piece.starts_with(['/', '~']) || piece.contains(":\\");
    let far = text.split(['\'', '"', '`']).skip(1).step_by(2).any(far);
    (!folders.is_empty() && !far).then_some(folders)
}

/// Takes apart a program written in another language than a shell's: what it runs or deletes in
/// plain words, or why it has to be shown. `certain` says that the text is all there: no variable
/// was put into it.
pub(super) fn program(text: &str, certain: bool) -> Result<Vec<Act>, String> {
    let worked_out = || Err("it runs a command that is worked out by a program".to_owned());
    // Keeps the places of the letters, unlike `to_lowercase`.
    let lower = text.to_ascii_lowercase();
    let own = lower.replace("os.replace(", " ");
    let certain = certain && !DECODES.iter().any(|way| own.contains(way));
    let mut acts = Vec::new();
    // What is understood is left out of the search that follows.
    let mut rest = text.to_owned();
    let mut leave_out = |from: usize, to: usize| {
        rest.replace_range(from..to, &" ".repeat(to - from));
    };
    for call in RUNS {
        for (at, _) in lower.match_indices(call) {
            let before = &lower[..at];
            // `pattern.exec(text)` searches, and `retrieval(` is another word.
            let other = before.ends_with(reads_as_word)
                || (*call == "exec(" && before.ends_with('.') && !before.ends_with("process."));
            if other {
                continue;
            }
            let from = at + call.len();
            // A program within the program is not read any further.
            let is_code = matches!(*call, "eval(" | "execfile(")
                || (*call == "exec(" && !lower.contains("child_process"));
            match runs_literally(&text[from..]).filter(|_| certain && !is_code) {
                Some((act, behind)) => {
                    acts.push(act);
                    leave_out(from, text.len() - behind.len());
                }
                None => return worked_out(),
            }
        }
    }
    for call in DELETE_CALLS {
        for (at, _) in lower.match_indices(call) {
            let from = at + call.len();
            let named = quoted(text[from..].trim_start()).filter(|_| certain);
            // Two texts next to each other would be one in some languages.
            let named = named.filter(|(_, behind)| behind.trim_start().starts_with([',', ')']));
            if let Some((path, behind)) = named {
                acts.push(Act::Deletes(path.to_owned()));
                leave_out(at, text.len() - behind.len());
            }
        }
    }
    for (source, target, at, end) in moved(text, &lower).into_iter().filter(|_| certain) {
        acts.push(Act::Deletes(source));
        acts.push(Act::Deletes(target));
        leave_out(at, end);
    }
    if let Some(folders) = goes_through(text, &lower) {
        acts.extend(folders.into_iter().map(Act::Deletes));
        for call in DELETES_FOUND {
            for (at, _) in lower.match_indices(call) {
                leave_out(at, at + call.len());
            }
        }
    }
    if let Some(why) = scan(&rest) {
        return Err(why);
    }
    let lower = rest.to_ascii_lowercase();
    let steers = [
        "system $",
        "exec $",
        "| \"sh",
        "|\"sh",
        "| \"bash",
        "|\"bash",
        "qx",
        "system \"",
        "system '",
    ];
    if steers.iter().any(|way| lower.contains(way)) {
        return worked_out();
    }
    let pieces = || rest.split(['\'', '"', '`']).skip(1).step_by(2);
    // `open(p, 'w')`, and `open(F, '>x')` of Perl.
    let is_mode = |piece: &str| {
        let letters = piece.chars().all(|c| "wabtxr+".contains(c)) && piece.len() < 4;
        (letters && piece.contains(['w', 'a', 'x', '+'])) || piece.starts_with(['>', '+'])
    };
    let writes = WRITES.iter().any(|way| lower.contains(way)) || pieces().any(is_mode);
    if !writes {
        return Ok(acts);
    }
    if HOMES.iter().any(|way| lower.contains(way)) {
        return Err("it may write to the home directory".to_owned());
    }
    let outside = |path: &&str| {
        let far = path.starts_with(['/', '~']) || path.starts_with("..") || path.contains(":\\");
        far && path.len() > 1
            && !path.starts_with("/tmp/")
            && !path.starts_with("/dev/")
            && !path.starts_with("//")
    };
    let mut far = pieces()
        .map(|piece| piece.trim_start_matches(['>', '+', ' ']))
        .filter(outside);
    match far.next() {
        Some(path) => Err(format!("it may write to `{path}`, outside the project")),
        None => Ok(acts),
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
        ".download",
        ".invoke",
        ".run",
        ".exec",
        ".shellexecute",
        ".kill",
        "]::new",
        "diagnostics.process",
    ];
    // These only hold a text or a number, and a folder more does no harm.
    let harmless = [
        "::createdirectory",
        "text.stringbuilder]::new",
        "[guid]::new",
        "encoding]::new",
        "encoding($false)]::new",
        "[datetime]::new",
        "[version]::new",
        "[uri]::new",
        "list[string]]::new",
        "[regex]::new",
        "[random]::new",
        "stopwatch]::startnew",
    ];
    let mut rest = lower;
    for call in harmless {
        rest = rest.replace(call, " ");
    }
    let hit = calls.iter().any(|call| rest.contains(call));
    hit.then(|| "it calls something that can change files or start programs".to_owned())
}
