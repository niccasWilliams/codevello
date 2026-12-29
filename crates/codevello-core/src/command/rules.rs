//! Which uses of which tools are everyday ones. Everything not named here is not.

use super::words::{Part, Redirect, Word};
use super::Syntax;
use crate::policy::PolicyEngine;
use std::path::{Component, Path, PathBuf};

/// Print what they are given or read; a few options that do more are refused further down.
const READERS: &[&str] = &[
    "basename",
    "cat",
    "cksum",
    "cmp",
    "column",
    "comm",
    "cut",
    "date",
    "df",
    "diff",
    "dirname",
    "du",
    "echo",
    "egrep",
    "false",
    "fgrep",
    "file",
    "find",
    "fold",
    "grep",
    "head",
    "id",
    "join",
    "jq",
    "ls",
    "md5sum",
    "nl",
    "od",
    "paste",
    "printf",
    "pwd",
    "readlink",
    "realpath",
    "rev",
    "rg",
    "sed",
    "seq",
    "sha1sum",
    "sha256sum",
    "shasum",
    "sleep",
    "sort",
    "stat",
    "tac",
    "tail",
    "test",
    "tr",
    "tree",
    "true",
    "uname",
    "uniq",
    "wc",
    "which",
    "whoami",
];
/// The same for PowerShell, whose names ignore case.
const CMDLETS: &[&str] = &[
    "cat",
    "dir",
    "echo",
    "gc",
    "gci",
    "get-childitem",
    "get-content",
    "get-date",
    "get-location",
    "gl",
    "ls",
    "measure",
    "measure-object",
    "out-null",
    "out-string",
    "pwd",
    "resolve-path",
    "select",
    "select-object",
    "select-string",
    "sleep",
    "sls",
    "sort",
    "sort-object",
    "start-sleep",
    "test-path",
    "type",
    "write",
    "write-host",
    "write-output",
];
/// Those that show names only, never what is in a file.
const NAMES_ONLY: &[&str] = &["dir", "echo", "gci", "get-childitem", "ls", "test-path"];
/// Those whose arguments are text and never the name of a file.
const TEXT_ONLY: &[&str] = &[
    "echo",
    "printf",
    "seq",
    "tr",
    "write",
    "write-host",
    "write-output",
];

/// Whether a program only looks at files, whatever it is given, and git with it: which of its
/// commands count as everyday ones is decided with each of them.
pub(super) fn only_reads(name: &str) -> bool {
    let name = name.to_lowercase();
    name == "git" || READERS.contains(&name.as_str()) || CMDLETS.contains(&name.as_str())
}

/// Test runners, linters and formatters that work on the project they are started in.
pub(super) const DEV_TOOLS: &[&str] = &[
    "actionlint",
    "ava",
    "biome",
    "black",
    "clang-format",
    "eslint",
    "flake8",
    "gofmt",
    "golangci-lint",
    "isort",
    "jest",
    "markdownlint",
    "mocha",
    "mypy",
    "phpstan",
    "phpunit",
    "prettier",
    "pylint",
    "pyright",
    "pytest",
    "rspec",
    "rubocop",
    "ruff",
    "rustfmt",
    "shellcheck",
    "stylelint",
    "tsc",
    "vitest",
    "vue-tsc",
    "yamllint",
];
/// Python modules of the same kind, for `python -m`.
const PYTHON_MODULES: &[&str] = &[
    "black",
    "compileall",
    "flake8",
    "isort",
    "mypy",
    "pylint",
    "pyright",
    "pytest",
    "ruff",
    "unittest",
];
/// Tools that may be asked for their version.
const VERSIONED: &[&str] = &[
    "bun",
    "bundle",
    "cargo",
    "cmake",
    "composer",
    "deno",
    "docker",
    "dotnet",
    "gh",
    "git",
    "glab",
    "go",
    "gradle",
    "java",
    "javac",
    "kubectl",
    "make",
    "mvn",
    "node",
    "npm",
    "npx",
    "perl",
    "php",
    "pip",
    "pip3",
    "pnpm",
    "poetry",
    "python",
    "python3",
    "ruby",
    "rustc",
    "rustup",
    "swift",
    "terraform",
    "uv",
    "yarn",
];

const CARGO: &[&str] = &[
    "b", "bench", "build", "c", "check", "clippy", "doc", "fmt", "metadata", "nextest", "r", "run",
    "t", "test", "tree",
];
const GIT_READS: &[&str] = &[
    "blame",
    "describe",
    "diff",
    "log",
    "ls-files",
    "rev-list",
    "rev-parse",
    "shortlog",
    "show",
    "status",
];
const GO: &[&str] = &[
    "build", "doc", "fmt", "list", "run", "test", "version", "vet",
];
const GO_OPTIONS: &[&str] = &[
    "bench",
    "benchmem",
    "benchtime",
    "count",
    "cover",
    "coverprofile",
    "failfast",
    "json",
    "m",
    "o",
    "race",
    "run",
    "short",
    "tags",
    "timeout",
    "v",
];
const DOTNET: &[&str] = &["build", "format", "run", "test"];
const DOTNET_OPTIONS: &[&str] = &[
    "--configuration",
    "--filter",
    "--framework",
    "--logger",
    "--no-build",
    "--no-restore",
    "--nologo",
    "--project",
    "--verbosity",
    "--verify-no-changes",
    "-c",
    "-f",
    "-v",
];
const JVM_TASKS: &[&str] = &[
    "assemble",
    "build",
    "check",
    "classes",
    "compile",
    "compileJava",
    "compileKotlin",
    "compileTestJava",
    "detekt",
    "javadoc",
    "ktlintCheck",
    "lint",
    "package",
    "spotlessCheck",
    "test",
    "testClasses",
    "verify",
];
const JVM_OPTIONS: &[&str] = &[
    "--continue",
    "--info",
    "--no-daemon",
    "--offline",
    "--parallel",
    "--quiet",
    "--stacktrace",
    "--tests",
    "-B",
    "-U",
    "-o",
    "-q",
];
/// Scripts `yarn` and `pnpm` start by their name alone.
const SCRIPTS: &[&str] = &[
    "build",
    "check",
    "eslint",
    "format",
    "jest",
    "lint",
    "test",
    "tsc",
    "type-check",
    "typecheck",
    "vitest",
];
/// Settings a command may be started with. Most others can make a tool load or run something.
const HARMLESS_VARIABLES: &[&str] = &[
    "CARGO_TERM_COLOR",
    "CI",
    "COLUMNS",
    "DEBUG",
    "FORCE_COLOR",
    "LANG",
    "LC_ALL",
    "NODE_ENV",
    "NO_COLOR",
    "PYTHONDONTWRITEBYTECODE",
    "PYTHONUNBUFFERED",
    "RUST_BACKTRACE",
    "RUST_LOG",
    "TZ",
];
/// What the name of a script or build target gives away.
const TELLING_TASKS: &[&str] = &[
    "clean",
    "delete",
    "deploy",
    "destroy",
    "drop",
    "install",
    "migrat",
    "nuke",
    "prod",
    "provision",
    "publish",
    "purge",
    "push",
    "release",
    "remove",
    "reset",
    "rollback",
    "seed",
    "ship",
    "upload",
    "wipe",
];
/// What the name of an option gives away that runs, installs or sends something.
const TELLING_OPTIONS: &[&str] = &[
    "command", "eval", "exec", "hook", "init", "install", "open", "pastebin", "publish", "runner",
    "shell", "upload", "wrapper",
];
/// Commands for files that leave the project changed.
const CHANGING: &[&str] = &[
    "cp",
    "del",
    "erase",
    "md",
    "mkdir",
    "mv",
    "rd",
    "remove-item",
    "ri",
    "rm",
    "rmdir",
    "tee",
    "touch",
];

/// Why a tool is not an everyday one, for those a person will meet most.
#[rustfmt::skip]
const RISKY: &[(&[&str], &str)] = &[
    (&["sudo", "su", "doas", "pkexec", "runas"], "runs with the rights of another user"),
    (&["chmod", "chown", "chgrp", "setfacl", "icacls", "takeown", "attrib", "set-acl"], "changes permissions"),
    (&["curl", "wget", "nc", "ncat", "ssh", "scp", "sftp", "ftp", "telnet", "rsync", "invoke-webrequest",
       "invoke-restmethod", "iwr", "irm", "gh", "glab", "aws", "gcloud", "az", "vercel", "netlify", "railway",
       "flyctl", "heroku", "wrangler"], "talks to other machines"),
    (&["sh", "bash", "zsh", "dash", "ksh", "fish", "csh", "tcsh", "cmd", "powershell", "pwsh", "wsl", "eval",
       "exec", "source", ".", "command", "builtin", "xargs", "parallel", "env", "nohup", "setsid", "nice", "time",
       "watch", "script", "trap", "alias", "export", "invoke-expression", "iex", "invoke-command", "icm",
       "start-process", "saps", "start-job", "foreach-object", "foreach", "%", "busybox"],
     "runs other commands that cannot be checked from here"),
    (&["python", "python3", "py", "node", "deno", "ruby", "perl", "php", "awk", "gawk", "osascript", "java",
       "wscript", "cscript", "rundll32"], "runs a program whose content decides what happens"),
    (&["npx", "bunx", "pipx", "uvx", "pip", "pip3", "poetry", "uv", "gem", "composer", "brew", "apt", "apt-get",
       "dnf", "yum", "pacman", "apk", "snap", "choco", "winget", "scoop", "rustup", "msiexec"],
     "can download and run something"),
    (&["docker", "docker-compose", "podman", "kubectl", "helm", "ansible", "ansible-playbook", "pulumi",
       "systemctl", "service", "launchctl", "crontab", "at", "schtasks", "sc", "reg", "regedit", "netsh",
       "mount", "umount", "kill", "pkill", "killall", "taskkill", "stop-process", "shutdown", "reboot",
       "psql", "mysql", "redis-cli", "mongosh"], "acts outside the project"),
    (&["dd", "shred", "truncate", "mkfs", "fdisk", "diskpart", "format", "ln", "mklink", "new-item", "ni",
       "set-content", "sc", "add-content", "ac", "out-file", "clear-content", "move-item", "mi", "copy-item",
       "cpi", "tar", "unzip", "zip", "patch", "install"], "changes files without showing how"),
];

type Checked<T = ()> = Result<T, String>;

/// Where the commands of a line run, as far as it can be told.
pub(super) struct Place<'a> {
    syntax: Syntax,
    policy: &'a PolicyEngine,
    /// Every directory the shell may be in: a `cd` may have failed or not been reached.
    dirs: Vec<PathBuf>,
}

impl<'a> Place<'a> {
    pub fn new(syntax: Syntax, policy: &'a PolicyEngine) -> Self {
        let dirs = vec![policy.workspace_root().to_path_buf()];
        Self {
            syntax,
            policy,
            dirs,
        }
    }

    /// The words that name what `part` does, if that is an everyday thing.
    pub fn check(&mut self, part: &Part) -> Checked<Vec<String>> {
        for redirect in &part.redirects {
            match redirect {
                Redirect::From(file) => self.argument(file, false)?,
                Redirect::To(file) => self.new_file(file)?,
            }
        }
        let words = self.without_settings(&part.words)?;
        let Some((program, arguments)) = words.split_first() else {
            return Err("it only sets variables".to_owned());
        };
        if program.glob {
            return Err("the name of the program is a pattern".to_owned());
        }
        let name = self.program(&program.text)?;
        let used = self.uses(&name, arguments)?;
        let writes = part
            .redirects
            .iter()
            .any(|redirect| matches!(redirect, Redirect::To(file) if file.text != "/dev/null"));
        let writes = writes || CHANGING.contains(&name.as_str());
        let mark = writes.then(|| super::WRITES.to_owned());
        let action = arguments.iter().take(used).map(|word| word.text.clone());
        Ok(mark.into_iter().chain([name]).chain(action).collect())
    }

    /// The command behind harmless `NAME=value` settings and a `timeout`.
    fn without_settings<'w>(&self, mut words: &'w [Word]) -> Checked<&'w [Word]> {
        if self.syntax == Syntax::PowerShell {
            return Ok(words);
        }
        while let [first, rest @ ..] = words {
            let Some((name, value)) = first.text.split_once('=') else {
                break;
            };
            let harmless = |c: char| c.is_ascii_alphanumeric() || "_-.,:=*".contains(c);
            if !HARMLESS_VARIABLES.contains(&name) || !value.chars().all(harmless) {
                return Err(format!("setting `{name}` can change what runs"));
            }
            words = rest;
        }
        match words {
            [timeout, limit, rest @ ..]
                if timeout.text == "timeout"
                    && !rest.is_empty()
                    && limit.text.starts_with(|c: char| c.is_ascii_digit()) =>
            {
                Ok(rest)
            }
            _ => Ok(words),
        }
    }

    /// The plain name of a program the shell finds by itself, or of one inside the project
    /// that is known by its place.
    fn program(&self, text: &str) -> Checked<String> {
        let mut name = text.to_owned();
        if self.syntax == Syntax::PowerShell {
            name = name.to_lowercase().replace('\\', "/");
            for suffix in [".exe", ".cmd"] {
                name = name
                    .strip_suffix(suffix)
                    .map_or(name.clone(), str::to_owned);
            }
        }
        let local = name.strip_prefix("./").unwrap_or(&name);
        if let Some(tool) = local.strip_prefix("node_modules/.bin/") {
            if DEV_TOOLS.contains(&tool) {
                return Ok(tool.to_owned());
            }
        }
        match name.as_str() {
            "./gradlew" | "./gradlew.bat" => Ok("gradle".to_owned()),
            "./mvnw" => Ok("mvn".to_owned()),
            _ if name.contains('/') => Err(format!(
                "`{text}` is a program whose content decides what happens"
            )),
            _ => Ok(name),
        }
    }

    /// Checks the arguments of the program `name` and returns how many of them belong to the
    /// name of what it does.
    fn uses(&mut self, name: &str, arguments: &[Word]) -> Checked<usize> {
        let texts: Vec<&str> = arguments.iter().map(|word| word.text.as_str()).collect();
        if let ([only], true) = (texts.as_slice(), VERSIONED.contains(&name)) {
            let asks = match *only {
                "--version" | "-V" | "-version" => true,
                "version" => matches!(name, "docker" | "go" | "kubectl" | "terraform"),
                "-v" => matches!(name, "node" | "npm" | "pnpm" | "yarn"),
                _ => false,
            };
            if asks {
                return Ok(1);
            }
        }
        if self.syntax == Syntax::PowerShell {
            if let Some(used) = self.cmdlet(name, arguments)? {
                return Ok(used);
            }
        } else if let Some(used) = self.file_command(name, arguments)? {
            return Ok(used);
        }
        if name == "git" {
            return self.git(arguments);
        }

        let used = match name {
            "rg" => return self.reader(name, arguments, &texts).map(|()| 0),
            "cargo" => cargo(&texts)?,
            "go" => go(&texts)?,
            "dotnet" => dotnet(&texts)?,
            "npm" | "pnpm" | "yarn" | "bun" => self.scripts(name, &texts)?,
            "npx" => self.local_tool(&texts)?,
            "make" | "just" | "task" | "ninja" => targets(name, &texts)?,
            "cmake" => cmake(&texts)?,
            "ctest" => ctest(&texts)?,
            "golangci-lint" if texts.first() != Some(&"run") => return Err(refusal(name)),
            "gradle" | "mvn" => jvm(name, &texts)?,
            "python" | "python3" | "py" => match texts.as_slice() {
                ["-m", module, ..] if PYTHON_MODULES.contains(module) => 2,
                _ => return Err(refusal(name)),
            },
            "node" => match texts.as_slice() {
                ["--test" | "--check", rest @ ..]
                    if !rest.iter().any(|text| text.starts_with('-')) =>
                {
                    1
                }
                _ => return Err(refusal(name)),
            },
            "terraform" => match texts.first() {
                Some(&("fmt" | "validate")) => 1,
                _ => return Err(format!("`{name}` acts outside the project")),
            },
            "bundle" => match texts.as_slice() {
                ["exec", "rspec" | "rubocop", ..] => 2,
                _ => return Err(refusal(name)),
            },
            _ if DEV_TOOLS.contains(&name) => 0,
            _ => return Err(refusal(name)),
        };
        let runs_scripts = matches!(name, "npm" | "pnpm" | "yarn" | "bun");
        let runs = runs_scripts || texts.first() == Some(&"run");
        for word in &arguments[used..] {
            takes_something_to_run(&word.text)?;
            self.left_alone_by_others(word)?;
            // `cargo run -- deploy`: what the program is told, unless it is a file or an option.
            if runs && !word.text.starts_with('-') && !word.text.contains(['.', '/', '\\']) {
                task(&word.text)?;
            }
        }
        self.all_inside(arguments, false)?;
        Ok(used)
    }

    /// Commands for files and text of a POSIX system. `None` for any other program.
    fn file_command(&mut self, name: &str, arguments: &[Word]) -> Checked<Option<usize>> {
        let texts: Vec<&str> = arguments.iter().map(|word| word.text.as_str()).collect();
        let operands = || arguments.iter().filter(|word| !word.text.starts_with('-'));
        let only = |options: &[&str]| -> Checked {
            let given = texts.iter().filter(|text| text.starts_with('-'));
            match given.into_iter().find(|text| !options.contains(text)) {
                Some(option) => Err(format!("`{name}` is used with `{option}`")),
                None => Ok(()),
            }
        };
        match name {
            "cd" => {
                let [dir] = arguments else {
                    return Err("`cd` leaves the project".to_owned());
                };
                self.change_dir(dir)?;
            }
            "mkdir" => {
                only(&["-p", "-v"])?;
                operands().try_for_each(|word| self.changed(word))?;
            }
            "touch" => {
                only(&[])?;
                operands().try_for_each(|word| self.changed(word))?;
            }
            "rmdir" => {
                only(&[])?;
                operands().try_for_each(|word| self.changed(word))?;
            }
            "rm" => {
                // Not even abbreviations of `--recursive` are on the list.
                only(&["-f", "-v"]).map_err(|_| "`rm` can delete whole directories".to_owned())?;
                operands().try_for_each(|word| self.changed(word))?;
            }
            "cp" | "mv" => {
                only(&["-r", "-R", "-a", "-p", "-v", "-n"])?;
                let [from, to] = operands().collect::<Vec<_>>()[..] else {
                    return Err(format!("`{name}` may replace files without showing it"));
                };
                self.changed(from)?;
                self.new_file(to)?;
            }
            "tee" => {
                only(&[])?;
                operands().try_for_each(|word| self.new_file(word))?;
            }
            _ if READERS.contains(&name) => self.reader(name, arguments, &texts)?,
            _ => return Ok(None),
        }
        Ok(Some(0))
    }

    fn reader(&self, name: &str, arguments: &[Word], texts: &[&str]) -> Checked {
        if TEXT_ONLY.contains(&name) {
            // Only what the shell expands is more than text: it shows the names of files.
            let mut patterns = arguments.iter().filter(|word| word.glob);
            return patterns.try_for_each(|word| self.argument(word, true));
        }
        let has = |long: &str, short: Option<char>| texts.iter().any(|t| is_option(t, long, short));
        let writes = || Err(format!("`{name}` writes a file or starts a program here"));
        match name {
            "grep" | "egrep" | "fgrep"
                if has("--recursive", Some('r'))
                    || has("--dereference-recursive", Some('R'))
                    || has("--directories", Some('d')) =>
            {
                return Err(format!(
                    "a recursive `{name}` reads every file, those with credentials too; \
                     `grep_search` leaves them out"
                ));
            }
            "rg" if has("--hidden", Some('.'))
                || has("--no-ignore", Some('u'))
                || has("--unrestricted", None)
                || has("--follow", Some('L'))
                || texts.iter().any(|text| text.starts_with("--no-ignore")) =>
            {
                return Err("`rg` is told to read hidden or ignored files".to_owned());
            }
            "rg" if has("--pre", None) || has("--hostname-bin", None) => return writes(),
            "rg" if texts.iter().any(|text| text.starts_with("--pre")) => return writes(),
            "sort" if has("--output", Some('o')) || has("--compress-program", None) => {
                return writes()
            }
            "tree" if has("--output", Some('o')) => return writes(),
            "file" if has("--compile", Some('C')) => return writes(),
            "uniq" if texts.iter().filter(|text| !text.starts_with('-')).count() > 1 => {
                return writes()
            }
            "diff" if has("--recursive", Some('r')) => {
                return Err("a recursive `diff` reads files with credentials too".to_owned())
            }
            "du" | "sort" | "wc" if has("--files0-from", None) => {
                return Err(format!("`{name}` takes the names of files from a file"))
            }
            "jq" if texts.iter().any(|text| text.to_lowercase().contains("env")) => {
                return Err("`jq` can show the environment".to_owned())
            }
            "date"
                if !texts
                    .iter()
                    .all(|text| text.starts_with('+') || *text == "-u") =>
            {
                return Err("`date` can set the clock".to_owned())
            }
            "sed" => return self.sed(arguments),
            "find" => return self.find(arguments),
            _ => {}
        }
        self.all_inside(arguments, NAMES_ONLY.contains(&name))
    }

    /// Only `sed -n '10,20p' file`: a script can write files and run commands.
    fn sed(&self, arguments: &[Word]) -> Checked {
        let prints = |script: &str| {
            let lines = script.strip_suffix('p');
            lines.is_some_and(|lines| {
                let (first, last) = lines.split_once(',').unwrap_or((lines, "1"));
                let is_line =
                    |text: &str| !text.is_empty() && text.chars().all(|c| c.is_ascii_digit());
                is_line(first) && (last == "$" || is_line(last))
            })
        };
        match arguments {
            [quiet, script, files @ ..] if quiet.text == "-n" && prints(&script.text) => {
                if files.iter().any(|word| word.text.starts_with('-')) {
                    return Err("`sed` can change files without showing how".to_owned());
                }
                self.all_inside(files, false)
            }
            _ => Err("`sed` can change files without showing how".to_owned()),
        }
    }

    fn find(&self, arguments: &[Word]) -> Checked {
        let acts = |text: &str| {
            ["-exec", "-ok", "-delete", "-fprint", "-fls", "-files0"]
                .iter()
                .any(|option| text.starts_with(option))
        };
        if arguments.iter().any(|word| acts(&word.text)) {
            return Err("`find` deletes, writes or runs something here".to_owned());
        }
        let takes_pattern = |word: &Word| {
            let options = [
                "-name",
                "-iname",
                "-path",
                "-ipath",
                "-wholename",
                "-regex",
                "-iregex",
            ];
            options.contains(&word.text.as_str())
        };
        for (index, word) in arguments.iter().enumerate() {
            let is_pattern = index > 0 && takes_pattern(&arguments[index - 1]);
            if !is_pattern || word.glob {
                self.argument(word, true)?;
            }
        }
        Ok(())
    }

    /// Cmdlets and their aliases. `None` for any other program.
    fn cmdlet(&mut self, name: &str, arguments: &[Word]) -> Checked<Option<usize>> {
        let is_option = |word: &&Word| word.text.starts_with('-');
        if arguments.iter().any(|word| word.text.starts_with("--%")) {
            return Err("`--%` hides what it will do".to_owned());
        }
        match name {
            "cd" | "chdir" | "sl" | "set-location" => {
                let [dir] = arguments else {
                    return Err(format!("`{name}` leaves the project"));
                };
                self.change_dir(dir)?;
            }
            "mkdir" | "md" => {
                if arguments.iter().any(|word| is_option(&word)) {
                    return Err(format!("`{name}` is used with options"));
                }
                arguments.iter().try_for_each(|word| self.changed(word))?;
            }
            "rm" | "del" | "erase" | "ri" | "rd" | "rmdir" | "remove-item" => {
                let whole = |word: &Word| self.dirs.iter().any(|dir| dir.join(&word.text).is_dir());
                if arguments.iter().any(|word| is_option(&word) || whole(word)) {
                    return Err(format!("`{name}` can delete whole directories"));
                }
                arguments.iter().try_for_each(|word| self.changed(word))?;
            }
            _ if CMDLETS.contains(&name) => {
                if TEXT_ONLY.contains(&name) {
                    return Ok(Some(0));
                }
                // `env:` and `HKLM:` are places to read from as well.
                if arguments.iter().any(|word| word.text.contains(':')) {
                    return Err(format!("`{name}` may read something other than a file"));
                }
                let names_only = NAMES_ONLY.contains(&name);
                self.all_inside(arguments, names_only)?;
            }
            _ if READERS.contains(&name) && name != "rg" => return Err(refusal(name)),
            _ => {
                // Many tools are batch files there, whose arguments `cmd` reads once more.
                let read_again =
                    |word: &Word| word.text.contains(['&', '|', '<', '>', '^', '%', '"', '!']);
                if arguments.iter().any(read_again) {
                    return Err("an argument holds a character `cmd` acts on".to_owned());
                }
                return Ok(None);
            }
        }
        Ok(Some(0))
    }

    fn change_dir(&mut self, dir: &Word) -> Checked {
        if dir.glob || dir.text.starts_with('-') || dir.text.is_empty() {
            return Err("`cd` goes somewhere that cannot be told from here".to_owned());
        }
        self.argument(dir, false)?;
        let reached = self.dirs.iter().filter_map(|from| {
            let target = from.join(self.as_path(&dir.text));
            self.policy.resolve_path(&target).ok()
        });
        let reached: Vec<PathBuf> = reached.collect();
        self.dirs.extend(reached);
        Ok(())
    }

    fn git(&self, arguments: &[Word]) -> Checked<usize> {
        let mut rest = arguments;
        if let [first, after @ ..] = rest {
            if first.text == "--no-pager" {
                rest = after;
            }
        }
        let Some((verb, rest)) = rest.split_first() else {
            return Err("`git` is used without a command".to_owned());
        };
        let used = arguments.len() - rest.len();
        let verb = verb.text.as_str();
        let texts: Vec<&str> = rest.iter().map(|word| word.text.as_str()).collect();
        let only = |options: &[&str]| {
            let mut given = texts.iter().filter(|text| text.starts_with('-'));
            given.all(|option| options.contains(option))
        };
        let operands = texts.iter().filter(|text| !text.starts_with('-')).count();
        let everyday = match verb {
            _ if GIT_READS.contains(&verb) => !texts.iter().any(|text| {
                is_option(text, "--output", None)
                    || is_option(text, "--ext-diff", None)
                    || is_option(text, "--textconv", None)
                    || text.starts_with("-O")
            }),
            "add" => true,
            "branch" => {
                let lists = ["-a", "-r", "-v", "-vv", "--all", "--list", "--show-current"];
                only(&lists) && (operands == 0 || (texts.len() == 1))
            }
            "switch" => only(&["-c", "--create"]) && operands == 1,
            "checkout" => matches!(texts.as_slice(), ["-b", name] if !name.starts_with('-')),
            "restore" => {
                let staged = texts.first().is_some_and(|text| *text == "--staged");
                staged && only(&["--staged"])
            }
            "stash" => matches!(texts.first(), Some(&("list" | "show"))),
            "fetch" => {
                let plain = |text: &&str| !text.contains(':') && !text.contains('/');
                only(&["--all", "--tags", "-q"]) && operands <= 1 && texts.iter().all(plain)
            }
            "remote" => matches!(texts.as_slice(), [] | ["-v"]),
            "tag" => matches!(texts.as_slice(), [] | ["-l" | "--list"]),
            "commit" => return commits(&texts).map(|()| used),
            _ => false,
        };
        if !everyday {
            return Err(git_refusal(verb, &texts));
        }
        self.all_inside(rest, false)?;
        Ok(used)
    }

    /// `npm test`, `npm run lint` and their relatives.
    fn scripts(&self, name: &str, texts: &[&str]) -> Checked<usize> {
        let with_value = ["--prefix", "--workspace", "--filter", "-F", "-C", "--dir"];
        let alone = [
            "--silent",
            "-s",
            "--workspaces",
            "--if-present",
            "-r",
            "--recursive",
            "--no-fund",
        ];
        let mut at = 0;
        loop {
            match texts.get(at) {
                Some(option) if with_value.contains(option) => at += 2,
                Some(option) if alone.contains(option) => at += 1,
                _ => break,
            }
        }
        let rest = texts.get(at..).unwrap_or_default();
        let (used, script) = match rest {
            ["test" | "t", ..] => (1, "test"),
            ["run" | "run-script", script, ..] => (2, *script),
            ["ls" | "list" | "why", ..] if name != "bun" => (1, "ls"),
            ["exec", tool, ..] if name == "pnpm" => {
                self.installed(tool)?;
                (2, *tool)
            }
            [script, ..] if matches!(name, "pnpm" | "yarn") && SCRIPTS.contains(script) => {
                (1, *script)
            }
            _ => {
                let what = rest.first().copied().unwrap_or_default();
                return Err(format!(
                    "`{name} {what}` can download, run or publish something"
                ));
            }
        };
        // `bun run` takes the name of a file just as well.
        if script.starts_with('-') || (name == "bun" && script.contains(['.', '/', '\\'])) {
            return Err(refusal(name));
        }
        task(script)?;
        // npm keeps every option for itself until `--`, and some of those name a program.
        let own = rest[used..].iter().take_while(|text| **text != "--");
        let mut own = own.filter(|text| text.starts_with('-'));
        if let Some(option) = own.find(|text| name == "npm" && !alone.contains(text)) {
            return Err(format!("`{name}` is used with `{option}`"));
        }
        if rest[used..].iter().any(|text| text.starts_with("--config")) && name == "pnpm" {
            return Err(format!("`{name}` is used with other settings"));
        }
        Ok(at + used)
    }

    fn local_tool(&self, texts: &[&str]) -> Checked<usize> {
        let skipped = usize::from(matches!(texts.first(), Some(&("--no" | "--no-install"))));
        let tool = texts.get(skipped).copied().unwrap_or_default();
        self.installed(tool)?;
        Ok(skipped + 1)
    }

    /// `npx` downloads what the project does not have.
    fn installed(&self, tool: &str) -> Checked {
        let here = |dir: &PathBuf| {
            let root = self.policy.workspace_root();
            let mut dirs = dir.ancestors().take_while(|dir| dir.starts_with(root));
            dirs.any(|dir| dir.join("node_modules/.bin").join(tool).exists())
        };
        if DEV_TOOLS.contains(&tool) && self.dirs.iter().all(here) {
            Ok(())
        } else {
            Err(format!("`{tool}` may be downloaded and run"))
        }
    }

    fn all_inside(&self, words: &[Word], names_only: bool) -> Checked {
        words
            .iter()
            .try_for_each(|word| self.argument(word, names_only))
    }

    /// Whether every path an argument could name lies in the project and holds no credentials.
    fn argument(&self, word: &Word, names_only: bool) -> Checked {
        let text = self.as_path(&word.text);
        if text.contains("://") {
            return Err(format!("`{}` is an address on the network", word.text));
        }
        if word.glob && !self.pattern_is_plain(&text, names_only) {
            return Err(format!(
                "the pattern `{}` may match files with credentials",
                word.text
            ));
        }
        self.inside(&text)?;
        let pieces = text.split(['=', ':', ',']);
        for piece in pieces.map(|piece| piece.trim_start_matches('@')) {
            self.inside(piece)?;
        }
        // `-f/etc/passwd`, `-C..`: a value right behind the letters of an option.
        if text.starts_with('-') && !text.starts_with("--") {
            for (index, (at, c)) in text.char_indices().enumerate().skip(2) {
                if index == 2 || matches!(c, '/' | '~' | '.') {
                    self.inside(&text[at..])?;
                }
            }
        }
        Ok(())
    }

    fn inside(&self, text: &str) -> Checked {
        let outside = || Err(format!("`{text}` is outside the project"));
        if text.is_empty() || text == "/dev/null" {
            return Ok(());
        }
        if text.starts_with('~') {
            return outside();
        }
        if self.syntax == Syntax::PowerShell {
            let mut start = text.chars();
            let letter = start.next().is_some_and(|c| c.is_ascii_alphabetic());
            // `C:x` is a path on another drive, `ENV~1` the short name of any file.
            if letter && start.next() == Some(':') {
                return outside();
            }
            let short_name = text.split_once('~').is_some_and(|(before, after)| {
                !before.starts_with("HEAD") && after.starts_with(|c: char| c.is_ascii_digit())
            });
            if short_name {
                return Err(format!("`{text}` may be the short name of another file"));
            }
        }
        // Windows does not even look for a name with these. `:` starts a stream of the file in
        // front of it, which is checked as a piece of its own.
        let name = if cfg!(windows) {
            text.replace(['*', '?', '"', '<', '>', '|', ':', '\n'], "_")
        } else {
            text.to_owned()
        };
        let path = Path::new(&name);
        // Behind a link, `..` does not lead back to where the name came from.
        let climbs = |parts: Vec<Component>| {
            let mut parts = parts
                .iter()
                .skip_while(|part| matches!(part, Component::ParentDir));
            parts.any(|part| matches!(part, Component::ParentDir))
        };
        if climbs(path.components().collect()) {
            return Err(format!("`{text}` cannot be followed from here"));
        }
        for dir in &self.dirs {
            let Ok(resolved) = self.policy.resolve_path(&dir.join(path)) else {
                return outside();
            };
            if self.policy.is_protected_file(&resolved) {
                return Err(format!("`{text}` may hold credentials"));
            }
        }
        Ok(())
    }

    /// A pattern that can match no hidden file and, unless only names are shown, no file whose
    /// ending marks it as a key.
    fn pattern_is_plain(&self, text: &str, names_only: bool) -> bool {
        if names_only {
            return true;
        }
        if self.syntax == Syntax::PowerShell || text.contains(['?', '[']) {
            return false;
        }
        let mut parts: Vec<&str> = text.split('/').collect();
        let Some(file) = parts.pop() else {
            return false;
        };
        let hidden = |part: &&str| part.starts_with('.') && !matches!(*part, "." | "..");
        let Some(ending) = file.strip_prefix("*.").filter(|rest| !rest.contains('*')) else {
            return false;
        };
        let harmless = |name: String| self.inside(&name).is_ok();
        !parts.iter().any(hidden)
            && harmless(format!("x.{ending}"))
            && harmless(format!(".{ending}"))
    }

    /// Whether the project's own file or folder may be created, touched or removed unseen.
    fn changed(&self, word: &Word) -> Checked {
        if word.glob {
            return Err(format!("the pattern `{}` may match many files", word.text));
        }
        self.argument(word, false)?;
        for dir in &self.dirs {
            let path = dir.join(self.as_path(&word.text));
            let resolved = self.policy.resolve_path(&path)?;
            if resolved == self.policy.workspace_root() {
                return Err(format!("`{}` is the project itself", word.text));
            }
        }
        self.left_alone_by_others(word)
    }

    /// Refuses an argument that names a file an editor, a shell or git runs on its own: a tool
    /// may write to it, as `go build -o` does.
    fn left_alone_by_others(&self, word: &Word) -> Checked {
        let text = self.as_path(&word.text);
        for piece in text.split(['=', ':', ',']) {
            for dir in &self.dirs {
                let resolved = self.policy.resolve_path(&dir.join(piece));
                if resolved.is_ok_and(|path| self.policy.runs_by_itself(&path)) {
                    return Err(format!("other programs run `{}` on their own", word.text));
                }
            }
        }
        Ok(())
    }

    /// Whether a command may write to the file: only one that is not there yet, because
    /// nothing would show what was lost.
    fn new_file(&self, word: &Word) -> Checked {
        if word.text == "/dev/null" && self.syntax == Syntax::Posix {
            return Ok(());
        }
        self.changed(word)?;
        let path = self.as_path(&word.text);
        let there = |dir: &PathBuf| dir.join(&path).symlink_metadata().is_ok();
        if self.dirs.iter().any(there) {
            return Err(format!("it replaces `{}` without showing how", word.text));
        }
        Ok(())
    }

    fn as_path(&self, text: &str) -> String {
        match self.syntax {
            Syntax::Posix => text.to_owned(),
            Syntax::PowerShell => text.replace('\\', "/"),
        }
    }
}

/// Whether `text` is the option `long`, any abbreviation of it, or holds the letter `short`.
pub(super) fn is_option(text: &str, long: &str, short: Option<char>) -> bool {
    if text.starts_with("--") {
        let name = text.split('=').next().unwrap_or(text);
        return name.len() > 2 && long.starts_with(name);
    }
    let letters = text.strip_prefix('-').unwrap_or_default();
    short.is_some_and(|short| letters.contains(short))
}

fn takes_something_to_run(option: &str) -> Checked {
    if !option.starts_with('-') {
        return Ok(());
    }
    let name = option.split('=').next().unwrap_or(option).to_lowercase();
    if TELLING_OPTIONS.iter().any(|part| name.contains(part)) {
        return Err(format!("`{option}` may name something to run"));
    }
    Ok(())
}

/// Refuses scripts and targets whose name says that they do more than build or check.
fn task(name: &str) -> Checked {
    let lower = name.to_lowercase();
    match TELLING_TASKS.iter().find(|part| lower.contains(**part)) {
        Some(_) => Err(format!("`{name}` sounds like more than a build or a test")),
        None => Ok(()),
    }
}

fn cargo(texts: &[&str]) -> Checked<usize> {
    let verb = texts.first().copied().unwrap_or_default();
    if !CARGO.contains(&verb) {
        return Err(format!(
            "`cargo {verb}` can publish, install or delete something"
        ));
    }
    let own = texts.iter().take_while(|text| **text != "--");
    for text in own {
        if is_option(text, "--config", Some('Z')) {
            return Err(format!("`{text}` can change what cargo runs"));
        }
    }
    Ok(1)
}

fn go(texts: &[&str]) -> Checked<usize> {
    let verb = texts.first().copied().unwrap_or_default();
    if !GO.contains(&verb) {
        return Err(format!("`go {verb}` can download or run something"));
    }
    for text in &texts[1..] {
        let option = text.trim_start_matches('-').split('=').next();
        if text.starts_with('-') && !option.is_some_and(|name| GO_OPTIONS.contains(&name)) {
            return Err(format!("`go {verb}` is used with `{text}`"));
        }
    }
    let local = |text: &&str| {
        let is_go = Path::new(text)
            .extension()
            .is_some_and(|ending| ending == "go");
        (text.starts_with("./") || *text == "." || is_go) && !text.contains('@')
    };
    if verb == "run" && !texts.get(1).is_some_and(local) {
        return Err("`go run` can download and run something".to_owned());
    }
    Ok(1)
}

fn dotnet(texts: &[&str]) -> Checked<usize> {
    let verb = texts.first().copied().unwrap_or_default();
    let known = |text: &&&str| !text.starts_with(['-', '/']) || DOTNET_OPTIONS.contains(text);
    if !DOTNET.contains(&verb) || texts.iter().filter(known).count() < texts.len() {
        return Err(format!(
            "`dotnet {verb}` can do more than build and test here"
        ));
    }
    Ok(1)
}

fn targets(name: &str, texts: &[&str]) -> Checked<usize> {
    let known = |text: &str| {
        let jobs = text.strip_prefix("-j");
        jobs.is_some_and(|count| count.chars().all(|c| c.is_ascii_digit()))
            || matches!(text, "-C" | "-f" | "-k" | "-s" | "-B")
    };
    for text in texts {
        if text.contains('=') || (text.starts_with('-') && !known(text)) {
            return Err(format!("`{name}` is used with `{text}`"));
        }
        task(text)?;
    }
    let names_target = texts.first().is_some_and(|text| !text.starts_with('-'));
    Ok(usize::from(names_target))
}

fn cmake(texts: &[&str]) -> Checked<usize> {
    let known = [
        "--build",
        "--config",
        "--parallel",
        "--target",
        "-B",
        "-S",
        "-j",
    ];
    for text in texts {
        if text.starts_with('-') && !known.contains(text) {
            return Err(format!("`cmake` is used with `{text}`"));
        }
        task(text)?;
    }
    Ok(usize::from(texts.first() == Some(&"--build")))
}

fn ctest(texts: &[&str]) -> Checked<usize> {
    let known = [
        "--output-on-failure",
        "--parallel",
        "--test-dir",
        "--verbose",
        "-C",
        "-R",
        "-V",
        "-j",
    ];
    match texts
        .iter()
        .find(|text| text.starts_with('-') && !known.contains(text))
    {
        Some(option) => Err(format!("`ctest` is used with `{option}`")),
        None => Ok(0),
    }
}

fn jvm(name: &str, texts: &[&str]) -> Checked<usize> {
    let mut takes_value = false;
    for text in texts {
        let task = text.rsplit(':').next().unwrap_or(text);
        let known = JVM_OPTIONS.contains(text) || JVM_TASKS.contains(&task);
        if !takes_value && !known {
            return Err(format!("`{name} {text}` can do more than build and test"));
        }
        takes_value = *text == "--tests";
    }
    let names_task = texts.first().is_some_and(|text| !text.starts_with('-'));
    Ok(usize::from(names_task))
}

/// A commit of what is staged or tracked. The message is text and may name anything.
fn commits(texts: &[&str]) -> Checked {
    let mut rest = texts.iter();
    let mut has_message = false;
    while let Some(text) = rest.next() {
        match *text {
            "-m" | "-am" | "--message" => {
                rest.next();
                has_message = true;
            }
            "-a" | "--all" | "-q" | "--quiet" | "-s" | "--signoff" => {}
            other => return Err(git_refusal("commit", &[other])),
        }
    }
    if has_message {
        Ok(())
    } else {
        Err("`git commit` opens an editor without a message".to_owned())
    }
}

fn git_refusal(verb: &str, texts: &[&str]) -> String {
    let why = match verb {
        "push" | "send-email" | "request-pull" => "sends commits to another machine",
        "pull" | "clone" | "submodule" | "fetch" => "brings in changes from another machine",
        "reset" | "clean" | "checkout" | "restore" | "rm" | "stash" => {
            "can discard work that is not committed"
        }
        "rebase" | "filter-branch" | "filter-repo" | "reflog" | "gc" | "update-ref" | "replace" => {
            "can rewrite or drop history"
        }
        "commit" if texts.iter().any(|text| text.starts_with("--am")) => "rewrites the last commit",
        "config" | "remote" => "reads or changes the settings of the repository",
        _ if verb.starts_with('-') => "is used with options that can change what it runs",
        _ => "is not used in a way known to be harmless",
    };
    let verb = if verb.starts_with('-') { "" } else { verb };
    format!("`{}` {why}", format!("git {verb}").trim_end())
}

fn refusal(name: &str) -> String {
    let known = RISKY.iter().find(|(names, _)| names.contains(&name));
    match known {
        Some((_, why)) => format!("`{name}` {why}"),
        None => format!("`{name}` is not among the tools known to stay in the project"),
    }
}
