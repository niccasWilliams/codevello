//! Which kind of program a command is, and what those do that only read and print.

use super::containers::CONTAINERS;
use super::files::REMOVERS;
use super::languages::{is_python, steers_programs, INTERPRETERS};
use super::line::{Feed, Known, Word, BLOCK};
use super::options::{base_name, is_flag, joined, operands, plain_name, texts, values};
use super::runners::{BUILDERS, SCRIPT_RUNNERS};
use super::scan::scan;
use super::shells::SHELLS;
use super::wrappers::WRAPPERS;
use super::{databases, git, machines, publish, requests, stop, Halt, Outcome, Place, Spot, State};
use crate::command::rules::{is_option, DEV_TOOLS};
use crate::command::Syntax;

/// Names of judged programs that are also plain words, so that behind an unknown program they
/// say nothing.
#[rustfmt::skip]
pub(super) const WORDLIKE: &[&str] = &[
    "apk", "at", "batch", "format", "halt", "installer", "mount", "pkg", "port", "reg", "render", "service",
    "snap", "split", "move", "now", "security",
];

/// Programs that only read and print. Whatever stands behind them is text or the name of a file.
#[rustfmt::skip]
pub(super) const TEXT: &[&str] = &[
    "[", "[[", "ack", "ag", "basename", "bat", "cat", "cksum", "cmp", "column", "comm", "cut", "date", "df", "diff",
    "dir", "dirname", "du", "echo", "egrep", "exa", "eza", "false", "fgrep", "file", "fold", "gc", "gci",
    "get-childitem", "get-command", "get-content", "get-date", "get-help", "get-item", "get-location", "gl", "grep",
    "head", "hexdump", "id", "join", "jq", "less", "ls", "man", "md5sum", "measure-object", "more", "nl", "od",
    "out-null", "out-string", "paste", "printenv", "printf", "ps", "pwd", "readlink", "realpath", "resolve-path",
    "rev", "rg", "select-object", "select-string", "seq", "sha1sum", "sha256sum", "shasum", "sleep", "sls",
    "sort", "sort-object", "start-sleep", "stat", "strings", "tac", "tail", "test", "test-path", "tr", "tree",
    "true", "type", "uname", "uniq", "wc", "whatis", "where", "whereis", "which", "whoami", "write",
    "write-error", "write-host", "write-output", "xxd", "yq", ":",
];
/// Those whose arguments are never the name of a file.
#[rustfmt::skip]
const NEVER_FILES: &[&str] = &[
    "echo", "false", "printf", "seq", "tr", "true", "type", "which", "write", "write-error", "write-host",
    "write-output", "man", "whatis", "where", "whereis", ":", "ls", "dir", "gci", "get-childitem", "test-path",
    "sleep", "get-command", "get-help", "test", "[", "[[", "stat",
];
/// Those that take a pattern or an expression before the names of files.
const PATTERN_FIRST: &[&str] = &[
    "ack", "ag", "egrep", "fgrep", "grep", "jq", "rg", "sls", "yq",
];
/// Those that pass on names of files as they get them.
const FILTERS: &[&str] = &[
    "cat", "egrep", "fgrep", "grep", "head", "sort", "tac", "tail", "uniq",
];
/// Cmdlets that pass on the files they get, or some of them.
const FILE_FILTERS: &[&str] = &["?", "select-object", "sort-object", "where", "where-object"];
/// Programs that run nothing they are given, so that a name behind them is a name.
#[rustfmt::skip]
const RUN_NOTHING: &[&str] = &[
    "asdf", "brew", "checkov", "conda", "gem", "kill", "kustomize", "md", "mkdir", "nvm", "pgrep", "pip", "pip3",
    "pipenv", "poetry", "read", "rustup", "tflint", "touch", "uv", "volta", "mise",
];

/// Whether there is something to find out about a program by its name.
pub(super) fn is_judged(name: &str) -> bool {
    let more = [
        "eval",
        "cp",
        "cargo",
        "find",
        "dd",
        "ln",
        "rsync",
        "scp",
        "powershell",
        "pwsh",
        "cmd",
        "iex",
        "invoke-expression",
        "poetry",
        "uv",
        "gem",
        "hatch",
        "flit",
        "ssh",
        "autossh",
        "mosh",
    ];
    let lists = [
        BUILDERS,
        SHELLS,
        WRAPPERS,
        INTERPRETERS,
        REMOVERS,
        SCRIPT_RUNNERS,
        CONTAINERS,
        git::OTHERS,
    ];
    name == "git"
        || name.starts_with("git-")
        || is_python(name)
        || machines::rights(name).is_some()
        || publish::is_known(name)
        || databases::is_known(name)
        || requests::is_known(name)
        || lists.iter().any(|list| list.contains(&name))
        || more.contains(&name)
}

/// Programs that look at files, and run or send nothing of what those say.
#[rustfmt::skip]
pub(super) const CHECKERS: &[&str] = &[
    "actionlint", "alex", "cspell", "dotenv-linter", "glow", "hadolint", "htmlhint", "jsonlint", "kubeconform",
    "kubeval", "lychee", "markdownlint", "markdownlint-cli2", "mdformat", "prettier", "remark", "shellcheck",
    "shellharden", "shfmt", "sqlfluff", "sqlfmt", "taplo", "textlint", "typos", "vale", "xmllint", "yamllint",
];
/// Stands for all that a function is given, `"$@"`.
pub(super) const ARGUMENTS: &str = "$@";

impl State<'_> {
    /// Whether the line defines functions that run what they are given: `run() { "$@"; }`.
    fn passes_on(&self) -> bool {
        self.syntax == Syntax::Posix
            && self.source.match_indices("\"$@\"").any(|(at, _)| {
                let before = self.source[..at].trim_end_matches([' ', '\t']);
                before.ends_with(['{', '\n', ';', '&', '|', '!'])
                    || [" do", " then", " time", " else"]
                        .iter()
                        .any(|word| before.ends_with(word))
            })
            && self.source.contains("()")
    }

    /// Editors that are told in the line what to change.
    fn edits(&mut self, name: &str, arguments: &[Word], fed: bool) -> Outcome {
        let told = fed
            || matches!(name, "ed" | "ex")
            || arguments.iter().any(|word| {
                word.text.starts_with("-c")
                    || word.text.contains("batch")
                    || word.text.starts_with("-e")
            });
        if !told {
            return Ok(());
        }
        for word in arguments.iter().filter(|word| !is_flag(word)) {
            let far = word.text.starts_with(['/', '~']) || word.text.starts_with("..");
            // `:!` and `system()` start programs.
            if word.text.contains('!') && !word.text.contains("wq!") && !word.text.contains("q!") {
                return stop(format!("`{name}` is told to run another program"));
            }
            if far {
                self.writes(word, name)?;
            }
        }
        Ok(())
    }

    /// Judges a program with its arguments and says what it prints.
    pub(super) fn program(&mut self, words: &[Word], input: Option<Feed>) -> Result<Feed, Halt> {
        let length: usize = words.iter().map(|word| word.text.len() + 1).sum();
        self.spend(length)?;
        self.deeper()?;
        let output = self.judged(words, input);
        self.depth -= 1;
        output
    }

    /// The name of a program. It has to be certain, but not where it lies: `"$JAVA_HOME/bin/java"`.
    fn name(&self, first: &Word) -> Result<String, Halt> {
        if first.guessed {
            return stop("the name of the program is worked out while it runs");
        }
        let is_test = matches!(first.text.as_str(), "[" | "[[" | "?");
        let certain = if first.known == Known::Exactly {
            &first.text
        } else {
            // A variable without quotes could hold several words, unless it was set elsewhere.
            let set_here = !first.quoted && self.source.contains('=');
            let tail = first.text.get(first.tail..).unwrap_or_default();
            let known = tail.rsplit_once('/').map(|(_, name)| name);
            match known.filter(|name| !name.is_empty() && !set_here) {
                Some(_) => tail,
                None => return stop("the name of the program is worked out while it runs"),
            }
        };
        if first.glob && !is_test {
            return stop("the name of the program is worked out while it runs");
        }
        Ok(plain_name(certain))
    }

    fn judged(&mut self, words: &[Word], input: Option<Feed>) -> Result<Feed, Halt> {
        let Some((first, arguments)) = words.split_first() else {
            return Ok(Feed::Unknown);
        };
        if first.text == BLOCK && first.known == Known::Exactly {
            return Ok(Feed::Unknown);
        }
        if first.text == ARGUMENTS && self.passes_on() {
            // What it is given was judged where the function is called.
            return Ok(Feed::Unknown);
        }
        let name = self.name(first)?;
        let name = name.as_str();
        if self.passes_on() && self.source.contains(&format!("{name}()")) {
            self.program(arguments, None)?;
        }
        if self.place == Place::Away {
            machines::only_looks(name, arguments)?;
        }
        // `sls` is a cmdlet in PowerShell and a tool for deployments elsewhere.
        let deploys = name == "sls" && self.syntax == Syntax::Posix;
        if let Some(path) = requests::path_of(name, arguments) {
            return Ok(Feed::Text(path));
        }
        if TEXT.contains(&name) && !deploys {
            return self.prints(name, arguments, input);
        }
        if matches!(name, "sudo" | "doas") && matches!(self.place, Place::Alone | Place::Shared) {
            // The administrator of a container is none here.
            return self.wrapper(name, arguments, input);
        }
        if matches!(self.place, Place::Here | Place::Away) {
            machines::judge(name, arguments)?;
        }
        self.ran = true;
        self.mentions(name, first, arguments);
        if name != "find" {
            self.names_credentials(name, arguments)?;
        }
        let reads_code = is_python(name) || INTERPRETERS.contains(&name) || SHELLS.contains(&name);
        if let Some(Feed::Text(text)) = input.as_ref().filter(|_| !reads_code) {
            self.texts.push(text.clone());
        }
        self.requests(name, arguments)?;
        self.databases(name, arguments, input.as_ref())?;
        steers_programs(name, arguments)?;
        if name == "lerna" {
            let words = operands(arguments);
            let at = arguments.iter().position(|word| word.text == "exec");
            match (words.first().map(|word| word.text.as_str()), at) {
                (Some("exec"), Some(at)) => self.each_package(&arguments[at + 1..])?,
                (Some("run"), _) => words
                    .get(1)
                    .map_or(Ok(()), |script| publish::telling(&script.text))?,
                _ => {}
            }
        }
        if CONTAINERS.contains(&name) {
            self.container(name, arguments, input.as_ref())?;
            self.outputs(arguments, name)?;
            return Ok(Feed::Unknown);
        }
        if name == "aws" && self.downloads(arguments)? {
            return Ok(Feed::Unknown);
        }
        if let Some(judged) = publish::judge(name, arguments, self.place == super::Place::Away) {
            return judged.map(|()| Feed::Unknown);
        }
        self.dispatch(name, first, arguments, input)
    }

    #[allow(
        clippy::too_many_lines,
        reason = "one table, a line for each kind of program"
    )]
    fn dispatch(
        &mut self,
        name: &str,
        first: &Word,
        arguments: &[Word],
        input: Option<Feed>,
    ) -> Result<Feed, Halt> {
        let mut output = Feed::Unknown;
        match name {
            "git" => {
                self.git(arguments)?;
                output = self.git_output(arguments);
            }
            _ if name.starts_with("git-") => {
                let mut words = vec![Word::plain(&name[4..])];
                words.extend_from_slice(arguments);
                self.git(&words)?;
            }
            _ if git::OTHERS.contains(&name) => git::other(name, arguments)?,
            "eval" => self.text_as_code_here(arguments)?,
            "iex" | "invoke-expression" => self.invoked(name, arguments, input.as_ref())?,
            "trap" => {
                if let Some(code) = arguments.first().filter(|word| !is_flag(word)) {
                    self.text_as_code_here(std::slice::from_ref(code))?;
                }
            }
            "alias" | "set-alias" | "new-alias" | "sal" | "nal" if !arguments.is_empty() => {
                return stop(format!("`{name}` gives a command another name"));
            }
            "hash" if arguments.iter().any(|word| word.text.starts_with("-p")) => {
                return stop("`hash -p` gives a command another name");
            }
            "." if self.syntax == Syntax::PowerShell => return self.program(arguments, input),
            "." | "source" => self.sourced(arguments)?,
            "wsl" => {
                let mut at = 0;
                let mut moved = false;
                while let Some(word) = arguments.get(at).filter(|word| is_flag(word)) {
                    match word.text.as_str() {
                        "-d" | "--distribution" | "-u" | "--user" | "--shell-type" => at += 1,
                        "--cd" => {
                            at += 1;
                            moved = true;
                        }
                        "-e" | "--exec" | "--" | "-l" | "--list" | "-v" | "--verbose"
                        | "--status" | "--version" | "--help" => {}
                        _ => return stop("`wsl` changes the system"),
                    }
                    at += 1;
                }
                let command = arguments.get(at..).unwrap_or_default();
                if moved && !command.is_empty() {
                    (self.here, self.been) = (None, None);
                }
                self.beside(|state| {
                    state.syntax = Syntax::Posix;
                    state.program(command, None)
                })?;
                self.text_as_code(command, Syntax::Posix)?;
            }
            _ if SHELLS.contains(&name) => self.shell(name, arguments, input.as_ref())?,
            "powershell" | "pwsh" => self.powershell(name, arguments, input.as_ref())?,
            "cmd" => self.command_prompt(arguments)?,
            _ if WRAPPERS.contains(&name) => return self.wrapper(name, arguments, input),
            _ if SCRIPT_RUNNERS.contains(&name) => {
                self.package_manager(name, arguments, input.as_ref())?;
            }
            _ if is_python(name) || INTERPRETERS.contains(&name) => {
                self.interpreter(name, arguments, input.as_ref())?;
            }
            "find" | "fd" | "fdfind" => return self.find(name, arguments),
            "sed" | "gsed" => self.sed(arguments)?,
            "sftp" if input.is_some() => {
                return stop("`sftp` is given commands that may change another machine");
            }
            _ if self.lacks_files(name, arguments, input.as_ref()) => {
                return stop(format!(
                    "it cannot be told in advance what `{name}` acts on"
                ));
            }
            "?" | "where-object" => {
                let passes = matches!(input, Some(Feed::Listed | Feed::Whole));
                return Ok(input.filter(|_| passes).unwrap_or(Feed::Unknown));
            }
            _ if REMOVERS.contains(&name) => self.changes_files(name, arguments, input.as_ref())?,
            _ if self.moves_files(name, arguments)? => {}
            "start-process" | "saps" | "start" => self.started(arguments)?,
            "foreach-object" | "%" | "foreach" => {
                let member = operands(arguments);
                let changes = |word: &&Word| {
                    let name = word.text.to_lowercase();
                    ["delete", "moveto", "copyto", "kill", "invoke"].contains(&name.as_str())
                };
                if member.iter().any(changes) {
                    return stop(format!("`{name}` may delete or move files"));
                }
            }
            "kill" if arguments.len() > 1 && arguments.iter().any(|word| word.text == "-1") => {
                return stop("`kill -1` ends every program");
            }
            "dotnet" | "msbuild" | "dotnet-cake" => self.dotnet(arguments)?,
            "cargo" => self.cargo(arguments)?,
            "go" => {
                if let [verb, target, ..] = operands(arguments).as_slice() {
                    if matches!(verb.text.as_str(), "run" | "generate") {
                        publish::telling(base_name(&target.text))?;
                    }
                }
                self.runs_unseen = true;
            }
            _ if BUILDERS.contains(&name) => self.builder(name, arguments, input.as_ref())?,
            "rclone" | "s3cmd" | "lftp" if !arguments.iter().any(looks_at_remote) => {
                return stop(format!("`{name}` can change files on another machine"));
            }
            _ if first.text.starts_with("/etc/init.d/") => {
                return stop(format!("`{name}` changes services of the system"));
            }
            "ssh" | "autossh" | "mosh" => self.remote(arguments, input.as_ref())?,
            "ed" | "ex" | "vi" | "vim" | "nvim" | "emacs" => {
                self.edits(name, arguments, input.is_some())?;
            }
            "cpx" | "cpy" | "copyfiles" | "ncp" | "cpr" | "cp-cli" => {
                let files = operands(arguments);
                let target = files.last().filter(|_| files.len() > 1);
                target.map_or(Ok(()), |target| self.receives(target, name))?;
            }
            _ if DEV_TOOLS.contains(&name) => self.formats(name, arguments)?,
            _ => self.unknown(first, name, arguments, input.is_some())?,
        }
        self.outputs(arguments, name)?;
        Ok(output)
    }

    /// Remembers which files a program may run by their name.
    fn mentions(&mut self, name: &str, first: &Word, arguments: &[Word]) {
        let checks = |word: &Word| CHECKERS.contains(&plain_name(&word.text).as_str());
        if matches!(name, "chmod" | "git") || arguments.iter().chain([first]).any(checks) {
            return;
        }
        let modules = is_python(name) || INTERPRETERS.contains(&name);
        for word in arguments.iter().chain([first]) {
            for part in word.text.split(|c: char| {
                c.is_whitespace() || matches!(c, '=' | ',' | ';' | '\'' | '"' | '(' | ')')
            }) {
                let part = base_name(part).to_lowercase();
                if modules {
                    let stem = part.rsplit('.').next().unwrap_or_default();
                    self.mentioned.insert(format!("{stem}.*"));
                }
                if super::is_prose(&part) && super::files::WRITERS.contains(&name) {
                    continue;
                }
                self.mentioned.insert(part);
            }
        }
    }

    /// Reading and printing: harmless, but what comes out may be handed on.
    fn prints(
        &mut self,
        name: &str,
        arguments: &[Word],
        input: Option<Feed>,
    ) -> Result<Feed, Halt> {
        if name == "rg" {
            for program in values(arguments, "--pre", "") {
                self.program(&[program], None)?;
            }
        }
        if matches!(name, "man" | "less" | "more" | "bat") {
            // `man -P 'git push'`.
            arguments_scanned(arguments)?;
        }
        let second = matches!(name, "uniq" | "xxd").then_some(1);
        let in_place = name == "yq"
            && arguments
                .iter()
                .any(|word| is_option(&word.text, "--inplace", Some('i')));
        if let Some(first) = second.or(in_place.then_some(1)) {
            for file in operands(arguments).into_iter().skip(first) {
                self.puts(file, name)?;
            }
        }
        if name == "sort" {
            self.outputs(arguments, name)?;
        }
        if matches!(name, "pwd" | "get-location" | "gl") {
            let here = self.current().filter(|_| operands(arguments).is_empty());
            return Ok(here.map_or(Feed::Unknown, Feed::Text));
        }
        let counts = |word: &Word| word.is_exact() && word.text.parse::<u32>().is_ok();
        if name == "seq" && !arguments.is_empty() && arguments.iter().all(counts) {
            return Ok(Feed::Text("1".to_owned()));
        }
        let windows_type = name == "type" && self.syntax == Syntax::PowerShell;
        if !NEVER_FILES.contains(&name) || windows_type {
            let skipped = usize::from(PATTERN_FIRST.contains(&name));
            let files: Vec<Word> = operands(arguments)
                .into_iter()
                .skip(skipped)
                .cloned()
                .collect();
            self.names_credentials(name, &files)?;
        }
        if matches!(
            name,
            "echo" | "printf" | "write" | "write-output" | "write-host"
        ) {
            let text = joined(arguments);
            self.texts.push(text.replace("%s", ""));
            return Ok(printed(name, arguments));
        }
        if let Some(listed) = self.lists(name, arguments) {
            return Ok(listed);
        }
        let passes = FILTERS.contains(&name)
            && operands(arguments).len() <= usize::from(name.contains("grep"));
        let passes = passes
            || matches!(name, "head" | "tail")
            || (self.syntax == Syntax::PowerShell && FILE_FILTERS.contains(&name));
        match input {
            Some(feed @ (Feed::Listed | Feed::Whole)) if passes => Ok(feed),
            Some(Feed::Text(text)) if name == "cat" => {
                self.texts.push(text.clone());
                let alone = arguments.iter().all(|word| word.text == "-");
                Ok(if alone {
                    Feed::Text(text)
                } else {
                    Feed::Unknown
                })
            }
            _ => Ok(Feed::Unknown),
        }
    }

    /// Whether what is printed are names of files of the project.
    fn lists(&self, name: &str, arguments: &[Word]) -> Option<Feed> {
        let has = |long: &str, short: char| {
            arguments.iter().any(|word| {
                let text = word.text.as_str();
                text == long || (!text.starts_with("--") && is_option(text, long, Some(short)))
            })
        };
        let cmdlet = self.syntax == Syntax::PowerShell;
        let (own, narrowed) = if cmdlet {
            without_filters(arguments)
        } else {
            (arguments.to_vec(), false)
        };
        let files = operands(&own);
        let paths = files
            .get(usize::from(PATTERN_FIRST.contains(&name))..)
            .unwrap_or_default();
        let stays = |word: &&Word| self.stays(word, name, true).is_ok();
        let here = [&Word::plain(".")];
        match name {
            // Without the hidden ones, so that `.git` is not among them.
            "ls" | "dir" | "gci" | "get-childitem" => {
                let hidden = if cmdlet {
                    let shows = |word: &Word| {
                        let option = word.text.to_lowercase();
                        option.len() > 2
                            && ["-force", "-hidden", "-attributes"]
                                .iter()
                                .any(|long| long.starts_with(&option))
                    };
                    arguments.iter().any(shows)
                } else {
                    has("--all", 'a') || has("--almost-all", 'A')
                };
                let paths = if paths.is_empty() { &here[..] } else { paths };
                let listed = self.listed(paths, hidden);
                if narrowed {
                    // Something particular, as in `-Filter node_modules`.
                    listed.map(|_| Feed::Listed)
                } else {
                    listed
                }
            }
            "rg" => {
                let names = has("--files-with-matches", 'l');
                let all = arguments.iter().any(|word| word.text == "--files");
                let hidden = has("--hidden", '.') || has("--unrestricted", 'u');
                // Here every operand is a folder.
                let paths = if all { &files[..] } else { paths };
                let paths = if paths.is_empty() { &here[..] } else { paths };
                let listed = self.listed(paths, hidden).filter(|_| names || all);
                listed.map(|feed| if names { Feed::Listed } else { feed })
            }
            "grep" | "egrep" | "fgrep" => {
                let lists = has("--files-with-matches", 'l') && !paths.is_empty();
                (lists && paths.iter().all(stays)).then_some(Feed::Listed)
            }
            _ => None,
        }
    }

    /// What is listed below some folders, if all of them are in the project.
    pub(super) fn listed(&self, folders: &[&Word], hidden: bool) -> Option<Feed> {
        if folders
            .iter()
            .all(|word| self.stays(word, "ls", true).is_ok())
        {
            return Some(Feed::Listed);
        }
        let inside = |word: &&Word| self.stays(word, "ls", true).is_ok() || self.is_root(word);
        (!hidden && folders.iter().all(inside)).then_some(Feed::Whole)
    }

    /// Whether names relative to where the command runs stay in the project.
    pub(super) fn is_in_project(&self) -> bool {
        self.holds_free(".")
    }

    pub(super) fn is_root(&self, word: &Word) -> bool {
        word.is_exact()
            && matches!(self.spot(&word.text, true), Spot::Project)
            && self.holds_free(&word.text)
    }

    fn git_output(&self, arguments: &[Word]) -> Feed {
        let texts = texts(arguments);
        if !self.is_in_project() {
            return Feed::Unknown;
        }
        match texts.as_slice() {
            // `-o` lists what git does not know, which nothing brings back.
            ["ls-files"] => Feed::Whole,
            ["ls-files", rest @ ..] if !rest.iter().any(|text| text.starts_with('-')) => {
                Feed::Listed
            }
            ["diff", rest @ ..] if rest.contains(&"--name-only") => Feed::Listed,
            ["grep", rest @ ..]
                if rest.iter().any(|text| {
                    *text == "--files-with-matches"
                        || (text.starts_with('-') && !text.starts_with("--") && text.contains('l'))
                }) =>
            {
                Feed::Listed
            }
            _ => Feed::Unknown,
        }
    }

    /// Stops for arguments that name a file with credentials, unless it is left out by them or
    /// only the program reads it.
    fn names_credentials(&self, program: &str, arguments: &[Word]) -> Outcome {
        let mut skips = false;
        let given = texts(arguments);
        let first = arguments.iter().find(|word| !is_flag(word));
        let first = first.map(|word| word.text.as_str()).unwrap_or_default();
        let has = |sign: &str| given.contains(&sign);
        // The program reads the file and starts something with it; nothing of it is shown.
        let loads = match program {
            "node" | "tsx" => !["-e", "-p", "--eval", "--print"]
                .iter()
                .any(|sign| has(sign)),
            "docker-compose" | "podman-compose" => !has("config"),
            "docker" | "podman" => first == "compose" && !has("config"),
            "dotenv" | "dotenvx" | "env-cmd" => true,
            _ => matches!(first, "dotenv" | "dotenvx" | "env-cmd"),
        };
        let shows = ["env", "printenv", "echo", "get", "print", "-p"]
            .iter()
            .any(|sign| has(sign));
        let loads = loads && !shows;
        let by_letter = program.contains("env") || first.contains("env");
        for word in arguments {
            let text = word.text.as_str();
            let leaves_out = text.starts_with("--exclude") || text.starts_with("--ignore");
            let sets = loads
                && (text.starts_with("--env-file")
                    || (by_letter && matches!(text, "-e" | "-f" | "--file")));
            if !leaves_out && !sets && !skips {
                self.protected(word)?;
            }
            skips = (leaves_out || sets) && !text.contains('=');
        }
        Ok(())
    }

    fn unknown(&mut self, first: &Word, name: &str, arguments: &[Word], fed: bool) -> Outcome {
        let runs = [
            "poetry",
            "uv",
            "pipenv",
            "hatch",
            "pdm",
            "rye",
            "bundle",
            "mise",
            "asdf",
            "direnv",
            "rbenv",
            "nix",
            "conda",
            "volta",
            "micromamba",
            "doppler",
            "op",
            "infisical",
            "dotenvx",
            "chamber",
            "aws-vault",
            "envchain",
            "teller",
            "sops",
            "vault-env",
            "proto",
            "devbox",
            "pixi",
            "flox",
        ];
        if runs.contains(&name) {
            let verbs = ["run", "exec", "x", "r", "develop", "shell", "exec-env"];
            let at = arguments
                .iter()
                .position(|word| !is_flag(word))
                .filter(|at| verbs.contains(&arguments[*at].text.as_str()));
            let at = at.or_else(|| {
                // `uv tool run`.
                let tool = matches!(arguments, [first, ..] if first.text == "tool");
                (tool && arguments.get(1).is_some_and(|word| word.text == "run")).then_some(1)
            });
            if let Some(at) = at {
                let command = &arguments[at + 1..];
                // Behind the dashes, no value of an option can be taken for the command.
                let own = ["--", "-c", "--command"];
                let begins = command
                    .iter()
                    .position(|word| own.contains(&word.text.as_str()))
                    .filter(|at| {
                        !command[..*at]
                            .iter()
                            .any(|word| is_judged(&plain_name(&word.text)))
                    });
                let command = begins.map_or(command, |at| &command[at + 1..]);
                if let Some(word) = operands(command).first() {
                    publish::telling(base_name(&word.text))?;
                }
                // `direnv exec . make` names a folder first.
                let folder =
                    usize::from(name == "direnv" && begins.is_none() && !command.is_empty());
                self.wrapped(&command[folder..], &[], None)?;
                return self.behind(arguments);
            }
        }
        let is_file = first.text.contains(['/', '\\'])
            || [".ps1", ".sh"].iter().any(|end| name.ends_with(end));
        if is_file || fed {
            self.runs_unseen = true;
        }
        if RUN_NOTHING.contains(&name) {
            let verb = operands(arguments).first().map(|word| word.text.clone());
            let publishes = verb.filter(|verb| matches!(verb.as_str(), "publish" | "push"));
            return match publishes.filter(|_| !matches!(name, "mkdir" | "md" | "touch")) {
                Some(verb) => stop(format!("`{name} {verb}` can publish or deploy")),
                None => arguments_scanned(arguments),
            };
        }
        publish::telling(name)?;
        publishes(name, arguments)?;
        if is_file {
            self.runs_file(first)?;
        }
        arguments_scanned(arguments)?;
        self.behind(arguments)
    }
}

/// The arguments of `Get-ChildItem` without the values of its filters, and whether one of those
/// asks for something particular that no file of git's has as its name.
fn without_filters(arguments: &[Word]) -> (Vec<Word>, bool) {
    let filters = [
        "-filter",
        "-include",
        "-exclude",
        "-depth",
        "-attributes",
        "-erroraction",
        "-ea",
    ];
    let own = [
        "config", "HEAD", "index", "refs", "objects", "hooks", "logs", "main", "pack", ".git",
    ];
    let (mut kept, mut narrowed) = (Vec::new(), false);
    let mut words = arguments.iter();
    while let Some(word) = words.next() {
        kept.push(word.clone());
        let option = word.text.to_lowercase();
        if option.len() < 3 || !filters.iter().any(|name| name.starts_with(&option)) {
            continue;
        }
        let Some(value) = words.next() else {
            break;
        };
        let asks = "-filter".starts_with(&option) || "-include".starts_with(&option);
        let hits = own
            .iter()
            .any(|name| super::places::fits(&value.text, name));
        narrowed |= asks && value.known == Known::Exactly && !hits;
    }
    (kept, narrowed)
}

/// Whether a tool for files on other machines only looks at them.
fn looks_at_remote(word: &Word) -> bool {
    let looks = [
        "about",
        "cat",
        "check",
        "config",
        "help",
        "info",
        "listremotes",
        "ls",
        "lsd",
        "lsf",
        "lsl",
        "size",
        "version",
        "--help",
        "--version",
    ];
    looks.contains(&word.text.as_str())
}

/// The text `echo` and `printf` print, where that is certain.
fn printed(name: &str, arguments: &[Word]) -> Feed {
    let mut words = arguments;
    while let Some((first, rest)) = words.split_first() {
        let skipped = match name {
            "echo" => matches!(first.text.as_str(), "-n" | "-e" | "-E" | "-ne" | "-en"),
            "printf" => matches!(first.text.as_str(), "%s" | "%s\\n" | "%s " | "--"),
            _ => is_flag(first),
        };
        if !skipped {
            break;
        }
        words = rest;
    }
    let text = joined(words).replace("\\n", "\n").replace("\\t", "\t");
    let hides = text.contains('\\')
        || (name == "printf" && words.len() == arguments.len() && text.contains('%'));
    if hides || !words.iter().all(Word::is_exact) {
        Feed::Unknown
    } else {
        Feed::Text(text)
    }
}

/// Whether a program nobody knows is told to publish: by its first word, or by the word behind
/// that. Further words are more likely names of files.
pub(super) fn publishes(name: &str, arguments: &[Word]) -> Outcome {
    // `--mode release` and `--directory deploy` say how and where.
    let names = [
        "--mode",
        "--directory",
        "--dir",
        "--grep",
        "--config",
        "--configuration",
    ];
    let own: Vec<Word> = (0..arguments.len())
        .filter(|at| *at == 0 || !names.contains(&arguments[at - 1].text.as_str()))
        .map(|at| arguments[at].clone())
        .collect();
    let words = operands(&own);
    let verbs = [
        "publish",
        "unpublish",
        "deploy",
        "undeploy",
        "upload",
        "push",
        "gh-deploy",
        "hex.publish",
        "destroy",
        "release",
        "shipit",
    ];
    // `build deploy` builds what lies in `deploy`.
    let local = [
        "build", "check", "compile", "diff", "format", "generate", "lint", "render", "run", "show",
        "template", "test", "tests", "validate", "view", "add", "install", "remove", "log", "logs",
        "status",
    ];
    let first = words.first().map(|word| word.text.as_str());
    let first_is_local = first.is_some_and(|word| local.contains(&word));
    // `act -n push` shows what it would do.
    let rehearses = |word: &Word| matches!(word.text.as_str(), "-n" | "--dry-run" | "--dryrun");
    if arguments.iter().any(rehearses) {
        return Ok(());
    }
    // `prisma db push` brings a database up to date.
    let is_schema = matches!(name, "prisma" | "drizzle-kit");
    let mut hits = words
        .iter()
        .filter(|word| verbs.contains(&word.text.as_str()) && !(is_schema && word.text == "push"));
    match hits.next() {
        _ if name.starts_with("publish-") => stop(format!("`{name}` publishes")),
        Some(word) if !first_is_local => {
            stop(format!("`{name} {}` can publish or deploy", word.text))
        }
        _ => Ok(()),
    }
}

/// Looks into arguments that hold more than one word.
pub(super) fn arguments_scanned(arguments: &[Word]) -> Outcome {
    let spaced = arguments.iter().filter(|word| {
        word.text
            .contains(|c: char| c.is_whitespace() || ";|&(`".contains(c))
    });
    for word in spaced {
        scan(&word.text).map_or(Ok(()), stop)?;
    }
    Ok(())
}
