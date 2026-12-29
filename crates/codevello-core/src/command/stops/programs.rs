//! What each program does with the words behind it, as far as the auto mode stops for it.

use super::line::{Feed, Known, Word, BLOCK};
use super::scan::{program as scan_program, scan};
use super::{publish, stop, Halt, Outcome, State};
use crate::command::rules::{is_option, DEV_TOOLS};
use crate::command::Syntax;

const SHELLS: &[&str] = &[
    "ash", "bash", "csh", "dash", "fish", "ksh", "mksh", "sh", "tcsh", "zsh",
];
/// Programs that take over the rights of somebody else or change how the system is run.
#[rustfmt::skip]
const RIGHTS: &[(&[&str], &str)] = &[
    (&["sudo", "su", "doas", "pkexec", "runas", "run0", "gsudo", "sudoedit", "visudo", "nsenter", "chroot"],
     "runs with the rights of an administrator"),
    (&["useradd", "userdel", "usermod", "groupadd", "groupdel", "passwd", "chsh", "ufw", "iptables", "nft",
       "firewall-cmd", "modprobe", "insmod", "rmmod", "setcap", "setenforce", "bcdedit", "regedit", "csrutil",
       "nvram", "reg", "netsh", "dism", "set-executionpolicy", "wmic",
            "setx", "enable-psremoting", "vssadmin", "defaults", "new-localuser", "set-itemproperty",
       "new-itemproperty", "remove-itemproperty", "enable-windowsoptionalfeature", "install-windowsfeature",
       "disable-windowsoptionalfeature", "add-appxpackage", "remove-appxpackage", "restart-computer",
       "stop-computer", "shutdown", "reboot", "poweroff", "halt", "telinit"],
     "changes the system"),
    (&["systemctl", "service", "launchctl", "rc-service", "rc-update", "update-rc.d", "systemd-run", "crontab",
       "at", "batch", "schtasks", "loginctl", "start-service", "stop-service", "restart-service", "set-service",
       "new-service", "remove-service", "register-scheduledtask", "unregister-scheduledtask"],
     "changes services of the system"),
    (&["apt", "apt-get", "aptitude", "dpkg", "rpm", "dnf", "yum", "zypper", "pacman", "yay", "paru", "apk", "snap",
       "flatpak", "brew", "port", "nix-env", "emerge", "xbps-install", "pkg", "pkgin", "choco", "winget", "scoop",
       "msiexec", "install-package", "install-module", "softwareupdate", "installer"],
     "changes the software of the system"),
    (&["mkfs", "fdisk", "sfdisk", "gdisk", "parted", "diskutil", "mount", "umount", "losetup", "wipefs",
       "blkdiscard", "hdparm", "cryptsetup", "lvremove", "vgremove", "pvremove", "lvcreate", "zfs", "zpool",
       "swapon", "swapoff", "diskpart", "format", "fsck", "tune2fs", "resize2fs", "hdiutil", "format-volume",
       "clear-disk", "initialize-disk", "remove-partition", "mkswap"],
     "changes disks"),
];
/// The first words with which those only look.
#[rustfmt::skip]
const RIGHTS_LOOK: &[&str] = &[
    "--prefix", "--version", "-L", "-Q", "-Qi", "-Ql", "-Qs", "-V", "-l", "-q", "-qa", "-qi", "-ql", "-s",
    "cat", "config", "depends", "deps", "doctor", "info", "is-active", "is-enabled", "leaves", "list",
    "list-timers", "read", "list-unit-files", "list-units", "outdated", "policy", "query", "search", "show", "status",
];
/// Names from [`RIGHTS`] that are also plain words, so that behind an unknown program they
/// say nothing.
const WORDLIKE: &[&str] = &[
    "at",
    "batch",
    "format",
    "halt",
    "installer",
    "mount",
    "pkg",
    "port",
    "reg",
    "service",
    "snap",
];

/// Programs that only read and print. Whatever stands behind them is text or the name of a file.
#[rustfmt::skip]
const TEXT: &[&str] = &[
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
const NEVER_FILES: &[&str] = &[
    "echo",
    "false",
    "printf",
    "seq",
    "tr",
    "true",
    "type",
    "which",
    "write",
    "write-error",
    "write-host",
    "write-output",
    "man",
    "whatis",
    "where",
    "whereis",
    ":",
    "ls",
    "dir",
    "gci",
    "get-childitem",
    "test-path",
    "sleep",
    "get-command",
    "get-help",
    "test",
    "[",
    "[[",
    "stat",
];
/// Those that take a pattern or an expression before the names of files.
const PATTERN_FIRST: &[&str] = &[
    "ack", "ag", "egrep", "fgrep", "grep", "jq", "rg", "sls", "yq",
];
/// Those that pass on names of files as they get them.
const FILTERS: &[&str] = &[
    "cat", "egrep", "fgrep", "grep", "head", "sort", "tac", "tail", "uniq",
];

/// Programs that run the command behind their options.
const WRAPPERS: &[&str] = &[
    "builtin",
    "bunx",
    "busybox",
    "caffeinate",
    "catchsegv",
    "chronic",
    "chrt",
    "command",
    "cross-env",
    "dotenv",
    "env",
    "exec",
    "gtime",
    "gtimeout",
    "ionice",
    "nice",
    "nocorrect",
    "noglob",
    "nohup",
    "npx",
    "parallel",
    "pipx",
    "pnpx",
    "setsid",
    "stdbuf",
    "taskset",
    "time",
    "timeout",
    "toybox",
    "unbuffer",
    "uvx",
    "watch",
    "winpty",
    "xargs",
];
/// Options of wrappers that stand alone, so that the next word is the command.
const ALONE: &[&str] = &[
    "--",
    "--foreground",
    "--ignore-environment",
    "--no-install",
    "--no-run-if-empty",
    "--null",
    "--preserve-status",
    "--yes",
    "-0",
    "-i",
    "-l",
    "-p",
    "-r",
    "-t",
    "-v",
    "-x",
    "-y",
];

const INTERPRETERS: &[&str] = &[
    "awk",
    "bun",
    "deno",
    "gawk",
    "groovy",
    "irb",
    "julia",
    "lua",
    "mawk",
    "nawk",
    "node",
    "nodejs",
    "osascript",
    "perl",
    "php",
    "ruby",
    "rscript",
    "scala",
    "swift",
    "tclsh",
    "ts-node",
    "tsx",
];
/// Options with which those take a program from the command line.
const CODE_OPTIONS: &[&str] = &[
    "-c", "-e", "-E", "-r", "-p", "-pe", "-ne", "-lne", "-ane", "--eval", "--print", "eval",
];

const REMOVERS: &[&str] = &[
    "chattr",
    "chgrp",
    "chmod",
    "chown",
    "del",
    "del-cli",
    "erase",
    "icacls",
    "attrib",
    "takeown",
    "mi",
    "move-item",
    "mv",
    "move",
    "rd",
    "remove-item",
    "ren",
    "rename",
    "rename-item",
    "ri",
    "rimraf",
    "rm",
    "rmdir",
    "rni",
    "set-acl",
    "setfacl",
    "shred",
    "srm",
    "trash",
    "trash-put",
    "truncate",
    "unlink",
    "clear-content",
    "clc",
    "tee",
    "tee-object",
    "sponge",
    "xattr",
    "gzip",
    "gunzip",
    "bzip2",
    "bunzip2",
    "xz",
    "unxz",
    "zstd",
    "zip",
    "split",
];

/// The runners of scripts that come with a package manager for JavaScript.
const SCRIPT_RUNNERS: &[&str] = &["bun", "npm", "pnpm", "yarn"];
const BUILDERS: &[&str] = &[
    "ant", "bazel", "fab", "gmake", "gradle", "gradlew", "grunt", "gulp", "inv", "invoke", "just",
    "make", "mage", "mvn", "mvnw", "ninja", "nox", "nx", "rake", "sbt", "task", "tox", "turbo",
];
const CONTAINERS: &[&str] = &[
    "buildah",
    "docker",
    "docker-compose",
    "nerdctl",
    "podman",
    "podman-compose",
    "skopeo",
];

fn texts(words: &[Word]) -> Vec<&str> {
    words.iter().map(|word| word.text.as_str()).collect()
}

fn joined(words: &[Word]) -> String {
    texts(words).join(" ")
}

fn is_flag(word: &Word) -> bool {
    word.text.starts_with('-') && word.text.len() > 1
}

/// The words that are no options, in their order. Behind `--` every word is one.
fn operands(words: &[Word]) -> Vec<&Word> {
    let mut plain = false;
    let mut found = Vec::new();
    for word in words {
        if !plain && word.text == "--" {
            plain = true;
        } else if plain || !is_flag(word) {
            found.push(word);
        }
    }
    found
}

/// What stands behind an option, or right at its end.
fn values(words: &[Word], long: &str, short: &str) -> Vec<Word> {
    let mut found = Vec::new();
    for (at, word) in words.iter().enumerate() {
        let text = word.text.as_str();
        let rest = |text: &str| word.with(text);
        if text == long || (!short.is_empty() && text == short) {
            found.extend(words.get(at + 1).cloned());
        } else if let Some(value) = text
            .strip_prefix(long)
            .and_then(|text| text.strip_prefix('='))
        {
            found.push(rest(value));
        } else if let Some(value) = text.strip_prefix(short).filter(|_| !short.is_empty()) {
            if !text.starts_with("--") {
                found.push(rest(value));
            }
        }
    }
    found
}

/// The words for the program itself: `--` ends them, but only once a command was named.
fn before_dashes(words: &[Word]) -> &[Word] {
    let ends =
        (0..words.len()).find(|at| words[*at].text == "--" && !operands(&words[..*at]).is_empty());
    &words[..ends.unwrap_or(words.len())]
}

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

/// What stands behind the last sign of sed's `s/…/…/`.
fn replacement_flags(command: &str) -> &str {
    let Some(rest) = command.strip_prefix('s') else {
        return "";
    };
    let sign = rest.chars().next();
    let (mut signs, mut escaped) = (0, false);
    for (at, c) in rest.char_indices() {
        if Some(c) == sign && !escaped {
            signs += 1;
        }
        escaped = c == '\\' && !escaped;
        if signs == 3 {
            return &rest[at + c.len_utf8()..];
        }
    }
    ""
}

/// The plain name of a program: without its folder, ending and version.
fn plain_name(text: &str) -> String {
    let name = text.replace('\\', "/").to_lowercase();
    let mut name = name.rsplit('/').next().unwrap_or_default().to_owned();
    for ending in [".exe", ".cmd", ".bat", ".com"] {
        if let Some(short) = name.strip_suffix(ending) {
            name = short.to_owned();
        }
    }
    // `npx vercel@latest`.
    if let Some((before, _)) = name
        .split_once('@')
        .filter(|(before, _)| !before.is_empty())
    {
        name = before.to_owned();
    }
    name
}

fn is_python(name: &str) -> bool {
    let version = name
        .strip_prefix("python")
        .or_else(|| name.strip_prefix("pypy"));
    name == "py" || version.is_some_and(|rest| rest.chars().all(|c| c.is_ascii_digit() || c == '.'))
}

fn rights(name: &str) -> Option<&'static str> {
    let name = if name.starts_with("mkfs.") {
        "mkfs"
    } else {
        name
    };
    RIGHTS
        .iter()
        .find_map(|(names, why)| names.contains(&name).then_some(*why))
}

/// Whether there is something to find out about a program by its name.
fn is_judged(name: &str) -> bool {
    name == "git"
        || name.starts_with("git-")
        || is_python(name)
        || rights(name).is_some()
        || publish::is_known(name)
        || [
            SHELLS,
            WRAPPERS,
            INTERPRETERS,
            REMOVERS,
            SCRIPT_RUNNERS,
            CONTAINERS,
        ]
        .iter()
        .any(|list| list.contains(&name))
        || matches!(
            name,
            "eval"
                | "cp"
                | "cargo"
                | "find"
                | "dd"
                | "ln"
                | "rsync"
                | "scp"
                | "powershell"
                | "pwsh"
                | "cmd"
                | "iex"
                | "invoke-expression"
                | "poetry"
                | "uv"
                | "gem"
                | "hatch"
                | "flit"
        )
}

impl State<'_> {
    /// Judges a program with its arguments and says what it prints.
    #[allow(
        clippy::too_many_lines,
        reason = "one table, a line for each kind of program"
    )]
    pub(super) fn program(&mut self, words: &[Word], input: Option<Feed>) -> Result<Feed, Halt> {
        let Some((first, arguments)) = words.split_first() else {
            return Ok(Feed::Unknown);
        };
        if first.text == BLOCK {
            return Ok(Feed::Unknown);
        }
        if first.known != Known::Exactly
            || first.glob && !matches!(first.text.as_str(), "[" | "[[" | "?")
        {
            return stop("the name of the program is worked out while it runs");
        }
        let name = plain_name(&first.text);
        let name = name.as_str();
        if TEXT.contains(&name) {
            return self.prints(name, arguments, input);
        }
        if let Some(why) = rights(name) {
            let looks = arguments
                .first()
                .is_some_and(|word| word.is_exact() && RIGHTS_LOOK.contains(&word.text.as_str()));
            let looks = looks && !why.contains("administrator");
            // `mount` alone lists what is mounted; `sc` and `reg` know a query.
            let bare = arguments.is_empty() && matches!(name, "mount" | "brew");
            return if looks || bare {
                Ok(Feed::Unknown)
            } else {
                stop(format!("`{name}` {why}"))
            };
        }
        if name != "find" {
            self.names_credentials(arguments)?;
        }
        if let Some(Feed::Text(text)) = &input {
            self.texts.push(text.clone());
        }
        if let Some(judged) = publish::judge(name, arguments) {
            return judged.map(|()| Feed::Unknown);
        }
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
            "eval" => self.text_as_code(arguments, Syntax::Posix)?,
            "iex" | "invoke-expression" => match (&input, arguments) {
                (None, _) => {
                    let code: Vec<Word> = arguments
                        .iter()
                        .filter(|w| w.text != "-Command")
                        .cloned()
                        .collect();
                    self.text_as_code(&code, Syntax::PowerShell)?;
                }
                (Some(Feed::Text(text)), []) => self.code(&text.clone(), Syntax::PowerShell)?,
                _ => {
                    return stop(format!(
                        "`{name}` runs text that comes from another command"
                    ))
                }
            },
            "trap" => {
                if let Some(code) = arguments.first().filter(|word| !is_flag(word)) {
                    self.text_as_code(std::slice::from_ref(code), Syntax::Posix)?;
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
                let command = arguments.iter().position(|word| !is_flag(word));
                let command = &arguments[command.unwrap_or(arguments.len())..];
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
            _ if REMOVERS.contains(&name) => self.changes_files(name, arguments, input.as_ref())?,
            "cp" | "install" | "ditto" | "copy" | "copy-item" | "cpi" | "xcopy" | "robocopy"
            | "ln" | "mklink" | "rsync" | "scp" | "sftp" | "sc" | "set-content" | "add-content"
            | "ac" | "out-file" | "new-item" | "ni" | "dd" | "tar" | "bsdtar" | "unzip" | "7z"
            | "patch" => {
                self.puts_files(name, arguments)?;
            }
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
            "net" if operands(arguments).len() > 1 => return stop("`net` changes the system"),
            "kill" if arguments.len() > 1 && arguments.iter().any(|word| word.text == "-1") => {
                return stop("`kill -1` ends every program");
            }
            "dotnet" => {
                let texts = texts(arguments);
                // `dotnet publish` builds into a folder.
                if texts.contains(&"push") || texts.contains(&"delete") {
                    return stop(format!("`dotnet {}` can publish", texts.join(" ")));
                }
                self.runs_unseen = true;
            }
            "cargo" => self.cargo(arguments)?,
            _ if CONTAINERS.contains(&name) => self.container(name, arguments)?,
            _ if BUILDERS.contains(&name) => {
                for word in operands(arguments) {
                    publish::telling(&word.text)?;
                }
                for file in values(arguments, "--file", "-f") {
                    let from_input = matches!(file.text.as_str(), "-" | "/dev/stdin");
                    let seen = matches!(input, None | Some(Feed::Text(_)));
                    if file.known == Known::No || (from_input && !seen) {
                        return stop(format!(
                            "`{name}` runs text that comes from another command"
                        ));
                    }
                }
                arguments_scanned(arguments)?;
                self.runs_unseen = true;
            }
            "rclone" | "s3cmd" | "lftp" if !arguments.iter().any(looks_at_remote) => {
                return stop(format!("`{name}` can change files on another machine"));
            }
            "curl"
                if texts(arguments)
                    .iter()
                    .any(|text| matches!(*text, "-T" | "--upload-file")) =>
            {
                return stop("`curl` sends a file to another machine");
            }
            _ if first.text.starts_with("/etc/init.d/") => {
                return stop(format!("`{name}` changes services of the system"));
            }
            "xcrun"
                if arguments
                    .iter()
                    .any(|word| word.text.starts_with("--upload")) =>
            {
                return stop("`xcrun` sends an app to the store");
            }
            "expand-archive" | "export-csv" | "epcsv" | "export-clixml" => {
                let at = usize::from(name == "expand-archive");
                let named = arguments
                    .iter()
                    .any(|word| word.text.to_lowercase().starts_with("-dest"));
                if let Some(target) = operands(arguments).get(at).filter(|_| !named) {
                    self.receives(target, name)?;
                }
            }
            "ssh" => self.remote(arguments, input.as_ref())?,
            _ if DEV_TOOLS.contains(&name) => {}
            _ => self.unknown(first, name, arguments, input.is_some())?,
        }
        self.outputs(arguments, name)?;
        Ok(output)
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
                self.receives(file, name)?;
            }
        }
        if name == "sort" {
            self.outputs(arguments, name)?;
        }
        let windows_type = name == "type" && self.syntax == Syntax::PowerShell;
        if !NEVER_FILES.contains(&name) || windows_type {
            let skipped = usize::from(PATTERN_FIRST.contains(&name));
            let files: Vec<Word> = operands(arguments)
                .into_iter()
                .skip(skipped)
                .cloned()
                .collect();
            self.names_credentials(&files)?;
        }
        if matches!(
            name,
            "echo" | "printf" | "write" | "write-output" | "write-host"
        ) {
            let text = joined(arguments);
            self.texts.push(text.replace("%s", ""));
            return Ok(printed(name, arguments));
        }
        let has = |long: &str, short: char| {
            arguments.iter().any(|word| {
                let text = word.text.as_str();
                text == long || (!text.starts_with("--") && is_option(text, long, Some(short)))
            })
        };
        let files = operands(arguments);
        let paths = files
            .get(usize::from(PATTERN_FIRST.contains(&name))..)
            .unwrap_or_default();
        let stay = |word: &&Word| self.stays(word, name, true).is_ok();
        let lists_names = match name {
            // Everything in the project is the project itself.
            "ls" | "dir" | "gci" | "get-childitem" => {
                !has("--all", 'a')
                    && !has("--almost-all", 'A')
                    && (!paths.is_empty() || stay(&&Word::plain(".")))
            }
            // This one leaves out what is hidden, `.git` too.
            "rg" => {
                (has("--files-with-matches", 'l') || has("--files", 'l'))
                    && paths.iter().all(|word| stay(word) || self.is_root(word))
                    && !has("--hidden", '.')
                    && !has("--unrestricted", 'u')
                    && self.is_in_project()
            }
            "grep" | "egrep" | "fgrep" => has("--files-with-matches", 'l') && !paths.is_empty(),
            _ => false,
        };
        if lists_names && (name == "rg" || paths.iter().all(stay)) {
            return Ok(Feed::Listed);
        }
        let passes = FILTERS.contains(&name)
            && operands(arguments).len() <= usize::from(name.contains("grep"));
        match input {
            Some(Feed::Listed) if passes || name == "head" || name == "tail" => Ok(Feed::Listed),
            Some(Feed::Text(text)) if name == "cat" && arguments.is_empty() => Ok(Feed::Text(text)),
            _ => Ok(Feed::Unknown),
        }
    }

    /// Whether names relative to where the command runs stay in the project.
    pub(super) fn is_in_project(&self) -> bool {
        self.holds_free(".")
    }

    fn is_root(&self, word: &Word) -> bool {
        word.is_exact()
            && matches!(self.spot(&word.text, true), super::Spot::Project)
            && self.holds_free(&word.text)
    }

    fn git_output(&self, arguments: &[Word]) -> Feed {
        let texts = texts(arguments);
        // Without a pattern this is every file of the project, and `-o` lists the work of nobody.
        let some = texts.len() > 1 && !texts[1..].iter().any(|text| text.starts_with('-'));
        let lists = (texts.first() == Some(&"ls-files") && some)
            || (texts.first() == Some(&"diff") && texts.contains(&"--name-only"));
        if lists && self.is_in_project() {
            Feed::Listed
        } else {
            Feed::Unknown
        }
    }

    /// Stops for arguments that name a file with credentials, unless it is left out by them.
    fn names_credentials(&self, arguments: &[Word]) -> Outcome {
        let mut skips = false;
        for word in arguments {
            let leaves_out =
                word.text.starts_with("--exclude") || word.text.starts_with("--ignore");
            if !leaves_out && !skips {
                self.protected(word)?;
            }
            skips = leaves_out && !word.text.contains('=');
        }
        Ok(())
    }

    /// Stops if a file named by an option for the output lies outside the project.
    pub(super) fn outputs(&self, arguments: &[Word], name: &str) -> Outcome {
        let lower = arguments.iter().enumerate();
        for (at, word) in lower.filter(|_| self.syntax == Syntax::PowerShell) {
            let option = word.text.to_lowercase();
            if matches!(
                option.as_str(),
                "-outfile" | "-destinationpath" | "-outputpath"
            ) {
                if let Some(target) = arguments.get(at + 1) {
                    self.receives(target, name)?;
                }
            }
        }
        for (long, short) in [
            ("--output", "-o"),
            ("--output-document", "-O"),
            ("--output-dir", ""),
            ("--outfile", ""),
            ("--outdir", ""),
            ("--outDir", ""),
            ("--directory-prefix", if name == "wget" { "-P" } else { "" }),
        ] {
            for value in values(arguments, long, short) {
                let text = value.text.as_str();
                let path = text.starts_with(['/', '~', '.']) || text.contains(['/', '\\']);
                if value.known == Known::Exactly
                    && path
                    && text != "/dev/null"
                    && !text.contains("://")
                {
                    self.receives(&value, name)?;
                }
            }
        }
        Ok(())
    }

    /// Words joined to a text that a shell runs.
    fn text_as_code(&mut self, words: &[Word], syntax: Syntax) -> Outcome {
        if words.iter().any(|word| word.known != Known::Exactly) {
            return stop("a shell runs text that is worked out while it runs");
        }
        self.code(&joined(words), syntax)
    }

    fn sourced(&mut self, arguments: &[Word]) -> Outcome {
        match arguments.first() {
            Some(file) if file.text == BLOCK => Ok(()),
            Some(file) if file.known != Known::Exactly => {
                stop("a shell runs text that is worked out while it runs")
            }
            Some(file) => {
                self.runs_unseen = true;
                publish::telling(&file.text)
            }
            None => Ok(()),
        }
    }

    /// What a shell reads its commands from when it is given no file.
    fn standard_input(&mut self, name: &str, input: Option<&Feed>, syntax: Syntax) -> Outcome {
        match input {
            None => Ok(()),
            Some(Feed::Text(text)) => self.code(&text.clone(), syntax),
            Some(_) => stop(format!(
                "`{name}` runs text that comes from another command"
            )),
        }
    }

    fn shell(&mut self, name: &str, arguments: &[Word], input: Option<&Feed>) -> Outcome {
        let (mut takes_code, mut takes_input) = (false, false);
        let mut rest = arguments;
        while let Some((word, behind)) = rest.split_first() {
            let text = word.text.as_str();
            if word.known != Known::Exactly {
                return stop("a shell runs text that is worked out while it runs");
            }
            if !text.starts_with(['-', '+']) || text == "-" {
                break;
            }
            rest = behind;
            if matches!(text, "--rcfile" | "--init-file") {
                rest = behind.get(1..).unwrap_or_default();
            }
            if !text.starts_with("--") {
                takes_code |= text.contains('c') && text.starts_with('-');
                takes_input |= text.contains('s') && text.starts_with('-');
                if text.ends_with(['o', 'O']) {
                    rest = behind.get(1..).unwrap_or_default();
                }
            }
        }
        match rest.first() {
            Some(code) if takes_code => {
                self.text_as_code(std::slice::from_ref(code), Syntax::Posix)
            }
            // Behind `-s` stand only arguments for what comes in.
            Some(file)
                if !takes_input
                    && !matches!(file.text.as_str(), "-" | "/dev/stdin" | "/dev/fd/0") =>
            {
                self.runs_unseen = true;
                publish::telling(&file.text)
            }
            _ => self.standard_input(name, input, Syntax::Posix),
        }
    }

    fn powershell(&mut self, name: &str, arguments: &[Word], input: Option<&Feed>) -> Outcome {
        let mut rest = arguments;
        while let Some((word, behind)) = rest.split_first() {
            let option = word.text.to_lowercase().replacen("--", "-", 1);
            let option = option.replacen('/', "-", 1);
            let Some(option) = option.strip_prefix('-').filter(|_| !word.quoted) else {
                break;
            };
            rest = behind;
            if option.is_empty() {
                break;
            }
            if option == "ec"
                || "encodedcommand".starts_with(option)
                || "encodedarguments".starts_with(option)
            {
                return stop(format!("`{name}` is given a command nobody can read"));
            }
            if "command".starts_with(option) || option == "commandwithargs" {
                return self.text_as_code(rest, Syntax::PowerShell);
            }
            if "file".starts_with(option) {
                self.runs_unseen = true;
                return rest
                    .first()
                    .map_or(Ok(()), |file| publish::telling(&file.text));
            }
            let alone = [
                "noprofile",
                "nologo",
                "noninteractive",
                "noexit",
                "login",
                "mta",
                "sta",
            ];
            if !alone.iter().any(|known| known.starts_with(option)) {
                rest = rest.get(1..).unwrap_or_default();
            }
        }
        if rest.is_empty() {
            return self.standard_input(name, input, Syntax::PowerShell);
        }
        self.runs_unseen = true;
        self.text_as_code(rest, Syntax::PowerShell)
    }

    fn command_prompt(&mut self, arguments: &[Word]) -> Outcome {
        let is_run = |word: &Word| {
            let option = word.text.to_lowercase();
            option.starts_with("/c") || option.starts_with("/k") || option.starts_with("/r")
        };
        let Some(at) = arguments.iter().position(is_run) else {
            return Ok(());
        };
        let mut code = joined(&arguments[at..]);
        code.drain(..2);
        if code.contains(['^', '%', '!'])
            || arguments.iter().any(|word| word.known != Known::Exactly)
        {
            return stop("`cmd` is given a command that is worked out while it runs");
        }
        self.code(code.trim(), Syntax::PowerShell)
    }

    /// Runs the command that begins at the first word that cannot belong to an option.
    pub(super) fn wrapped(
        &mut self,
        words: &[Word],
        more: &[Word],
        input: Option<&Feed>,
    ) -> Outcome {
        let mut follows_option = false;
        for (at, word) in words.iter().enumerate() {
            let text = word.text.as_str();
            if is_flag(word) || text == "--" {
                // `-n1` holds its value itself.
                let open = text.len() == 2 || text.starts_with("--");
                follows_option = open && !ALONE.contains(&text) && !text.contains('=');
                continue;
            }
            let is_setting = text
                .split_once('=')
                .is_some_and(|(name, _)| !name.is_empty() && name.chars().all(super::is_name));
            let is_number = text.starts_with(|c: char| c.is_ascii_digit());
            if is_setting || (is_number && at + 1 < words.len()) {
                follows_option = false;
                continue;
            }
            let mut command = words[at..].to_vec();
            command.extend_from_slice(more);
            if follows_option {
                // This may be the value of the option, or the command already.
                if !word.is_exact() || is_judged(&plain_name(text)) {
                    self.program(&command, input.cloned())?;
                }
                follows_option = false;
                continue;
            }
            return self.program(&command, input.cloned()).map(drop);
        }
        Ok(())
    }

    fn wrapper(
        &mut self,
        name: &str,
        arguments: &[Word],
        input: Option<Feed>,
    ) -> Result<Feed, Halt> {
        let first = arguments
            .first()
            .map(|word| word.text.as_str())
            .unwrap_or_default();
        if name == "command" && matches!(first, "-v" | "-V") {
            return Ok(Feed::Unknown);
        }
        for word in arguments {
            // `env -S 'git push'`, `watch 'git push'`, `npx -c 'git push'`.
            if word.text.contains(char::is_whitespace) && word.known == Known::Exactly {
                let code = word.text.strip_prefix("-S").unwrap_or(&word.text);
                if matches!(name, "env" | "watch" | "npx" | "parallel" | "chronic") {
                    self.code(code, Syntax::Posix)?;
                }
            }
            if let Some((name, value)) = super::assignment(&word.text) {
                super::setting(name, value)?;
            }
            if name == "parallel" && word.text.contains('{') {
                scan(&word.text).map_or(Ok(()), stop)?;
            }
        }
        if name == "env" {
            for folder in values(arguments, "--chdir", "-C") {
                if !self.is_root(&folder) {
                    self.stays(&folder, "env -C", true)?;
                }
            }
        }
        if let ("xargs", Some(Feed::Text(text))) = (name, &input) {
            if let Some(mark) = values(arguments, "--replace", "-I").first() {
                let at = arguments
                    .iter()
                    .position(|word| word.text.ends_with(&mark.text));
                let rest = &arguments[at.map_or(0, |at| at + 1)..];
                for line in text.lines() {
                    let put = |word: &Word| word.with(&word.text.replace(&mark.text, line.trim()));
                    let command: Vec<Word> = rest.iter().map(put).collect();
                    self.wrapped(&command, &[], None)?;
                }
                return Ok(Feed::Unknown);
            }
        }
        if let ("xargs" | "parallel", Some(feed)) = (name, &input) {
            // The names become the text of a shell, or the lines are the commands.
            let as_code = arguments.last().is_some_and(|word| {
                word.text.starts_with('-')
                    && !word.text.starts_with("--")
                    && word.text.ends_with('c')
            });
            if as_code || (name == "parallel" && operands(arguments).is_empty()) {
                return match feed {
                    Feed::Text(text) => self
                        .code(&text.clone(), Syntax::Posix)
                        .map(|()| Feed::Unknown),
                    _ => stop(format!(
                        "`{name}` runs text that comes from another command"
                    )),
                };
            }
        }
        let more = match (name, input) {
            ("xargs" | "parallel", Some(Feed::Text(text))) => {
                text.split_whitespace().map(Word::plain).collect()
            }
            ("xargs" | "parallel", Some(Feed::Listed)) => vec![Word::unsure("{}", Known::Listed)],
            ("xargs" | "parallel", _) => vec![Word::unsure("{}", Known::No)],
            (_, input) => {
                // What comes in belongs to the command that is wrapped.
                self.wrapped(arguments, &[], input.as_ref())?;
                return Ok(Feed::Unknown);
            }
        };
        let replaced: Vec<Word> = match more.as_slice() {
            // `xargs -I {} rm {}` puts the names in the middle.
            [name] if name.known != Known::Exactly => {
                let marks = values(arguments, "--replace", "-I");
                let mark = marks.first().map_or("{}", |mark| mark.text.as_str());
                let put = |word: &Word| match word.text.as_str() {
                    text if !mark.is_empty() && text != "-I" && text.contains(mark) => {
                        let inside = name.known == Known::Listed
                            && text.starts_with(mark)
                            && !text.contains("..");
                        Word::unsure(text, if inside { Known::Listed } else { Known::No })
                    }
                    _ => word.clone(),
                };
                let start = marks.first().map_or(0, |mark| {
                    let at = arguments
                        .iter()
                        .position(|word| word.text.ends_with(&mark.text));
                    at.map_or(0, |at| at + 1)
                });
                arguments[start..].iter().map(put).collect()
            }
            _ => arguments.to_vec(),
        };
        self.wrapped(&replaced, &more, None)?;
        Ok(Feed::Unknown)
    }

    fn interpreter(&mut self, name: &str, arguments: &[Word], input: Option<&Feed>) -> Outcome {
        let is_awk = name.ends_with("awk");
        self.runs_unseen = true;
        let mut has_program = false;
        for (at, word) in arguments.iter().enumerate() {
            let text = word.text.as_str();
            if is_python(name) && (text == "-m" || text.starts_with("-m")) && !has_program {
                // `python -m twine upload` is `twine upload`.
                let mut words: Vec<Word> = arguments[at + 1..].to_vec();
                if text.len() > 2 {
                    words.insert(0, word.with(&text[2..]));
                }
                return self.program(&words, None).map(drop);
            }
            let takes_code = (!is_python(name) && CODE_OPTIONS.contains(&text))
                || (is_python(name) && text.starts_with('-') && text.ends_with('c'))
                || (matches!(name, "perl" | "ruby")
                    && text.starts_with('-')
                    && text.ends_with('e'));
            let attached = ["--eval=", "--print=", "-c", "-e", "-r"]
                .iter()
                .find_map(|option| text.strip_prefix(option))
                .filter(|code| !code.is_empty() && text.contains([' ', '(', ';']));
            let code = match attached {
                Some(code) => Some(word.with(code)),
                None if takes_code => arguments.get(at + 1).cloned(),
                None if is_awk && !is_flag(word) && !has_program => Some(word.clone()),
                None => None,
            };
            if let Some(code) = code {
                if code.known == Known::No && code.text.trim().is_empty() && self.texts.is_empty() {
                    return stop(format!(
                        "`{name}` runs text that comes from another command"
                    ));
                }
                if let Some(why) = scan_program(&code.text, code.known == Known::Exactly) {
                    return stop(why);
                }
                has_program = true;
            }
        }
        if has_program {
            // `perl -pi -e … file` writes to the file.
            let in_place = |word: &Word| {
                let letters = word.text.strip_prefix('-').unwrap_or("-");
                !letters.starts_with('-') && letters.len() < 8 && letters.contains('i')
            };
            if matches!(name, "perl" | "ruby") && arguments.iter().any(in_place) {
                let last = arguments.iter().rposition(is_flag).map_or(0, |at| at + 2);
                for file in arguments.get(last..).unwrap_or_default() {
                    self.writes(file, name)?;
                }
            }
            return Ok(());
        }
        match operands(arguments).first() {
            Some(file) if !matches!(file.text.as_str(), "-" | "/dev/stdin" | "/dev/fd/0") => {
                if file.known == Known::No && file.text.is_empty() {
                    return stop(format!("it cannot be told in advance what `{name}` runs"));
                }
                publish::telling(&file.text)?;
                let at = arguments.iter().position(|word| word.text == file.text);
                if is_judged(&plain_name(&file.text)) {
                    // `node node_modules/.bin/vercel --prod`.
                    return self.program(&arguments[at.unwrap_or(0)..], None).map(drop);
                }
                publishes(name, arguments)
            }
            _ => match input {
                Some(Feed::Text(text)) => scan_program(text, true).map_or(Ok(()), stop),
                Some(_) => stop(format!(
                    "`{name}` runs text that comes from another command"
                )),
                None => Ok(()),
            },
        }
    }

    /// `fd`, which leaves out what is hidden unless it is told otherwise.
    fn fd(&mut self, name: &str, arguments: &[Word]) -> Result<Feed, Halt> {
        let texts = texts(arguments);
        let runs = ["-x", "-X", "--exec", "--exec-batch"];
        let hidden = ["-H", "-u", "-uu", "-HI", "--hidden", "--unrestricted"];
        let own = texts
            .iter()
            .position(|text| runs.contains(text))
            .unwrap_or(texts.len());
        let folders = operands(&arguments[..own]);
        let stays = self.is_in_project()
            && !texts.iter().any(|text| hidden.contains(text))
            && folders
                .iter()
                .skip(1)
                .all(|word| self.stays(word, name, true).is_ok() || self.is_root(word));
        if let Some(at) = texts.iter().position(|text| runs.contains(text)) {
            let known = if stays { Known::Listed } else { Known::No };
            let listed = Word::unsure("{}", known);
            self.program(&arguments[at + 1..], None)?;
            let mut command = arguments[at + 1..].to_vec();
            command.push(listed);
            self.program(&command, None)?;
        }
        Ok(if stays { Feed::Listed } else { Feed::Unknown })
    }

    fn find(&mut self, name: &str, arguments: &[Word]) -> Result<Feed, Halt> {
        let texts = texts(arguments);
        if name != "find" {
            return self.fd(name, arguments);
        }
        let is_test = |word: &Word| word.text.starts_with(['-', '(', '!']);
        let skipped = arguments
            .iter()
            .take_while(|word| matches!(word.text.as_str(), "-L" | "-H" | "-P"))
            .count();
        let count = arguments[skipped..]
            .iter()
            .take_while(|word| !is_test(word))
            .count();
        let here = [Word::plain(".")];
        let roots = match &arguments[skipped..skipped + count] {
            [] => &here[..],
            roots => roots,
        };
        let inside = roots
            .iter()
            .all(|root| self.stays(root, name, true).is_ok());
        // Right in the project, a name has to be asked for that no file of git's has.
        let own = [
            "config", "HEAD", "index", "refs", "objects", "hooks", "logs", "main", "pack", ".git",
        ];
        let names = ["-name", "-iname", "-path", "-ipath", "-wholename"];
        let narrows = |at: usize| {
            let reversed = at > 0 && matches!(texts[at - 1], "-not" | "!");
            let pattern = texts.get(at + 1).copied().unwrap_or("*");
            let hits = |own: &str| {
                super::fits(pattern, own) || super::fits(pattern, &format!("./.git/{own}"))
            };
            names.contains(&texts[at]) && !reversed && !own.iter().any(|name| hits(name))
        };
        let narrowed = (0..texts.len()).any(narrows)
            && !texts.iter().any(|text| matches!(*text, "-o" | "-or" | ","));
        let project = roots
            .iter()
            .all(|root| root.is_exact() && self.holds_free(&root.text));
        let known = if inside || (narrowed && project) {
            Known::Listed
        } else {
            Known::No
        };
        let mut at = 0;
        while let Some(text) = texts.get(at) {
            match *text {
                "-delete" if known != Known::Listed => {
                    return stop("`find -delete` may reach more than files of the project");
                }
                "-exec" | "-execdir" | "-ok" | "-okdir" => {
                    let rest = &arguments[at + 1..];
                    let end = rest
                        .iter()
                        .position(|word| matches!(word.text.as_str(), ";" | "+"));
                    let command = &rest[..end.unwrap_or(rest.len())];
                    let put = |word: &Word| {
                        if word.text.starts_with("{}") && !word.text.contains("..") {
                            Word::unsure(&word.text, known)
                        } else if word.text.contains("{}") {
                            Word::unsure(&word.text, Known::No)
                        } else {
                            word.clone()
                        }
                    };
                    let command: Vec<Word> = command.iter().map(put).collect();
                    self.program(&command, None)?;
                    at += command.len();
                }
                text if text.starts_with("-fprint") || text == "-fls" => {
                    if let Some(file) = arguments.get(at + 1) {
                        self.writes(file, name)?;
                    }
                }
                _ => {}
            }
            at += 1;
        }
        Ok(if known == Known::Listed {
            Feed::Listed
        } else {
            Feed::Unknown
        })
    }

    fn sed(&mut self, arguments: &[Word]) -> Outcome {
        let in_place = arguments.iter().any(|word| {
            is_option(&word.text, "--in-place", None)
                || (word.text.starts_with('-')
                    && !word.text.starts_with("--")
                    && word.text.contains('i'))
        });
        let scripts = values(arguments, "--expression", "-e");
        let operands = operands(arguments);
        let with_option = !scripts.is_empty()
            || arguments
                .iter()
                .any(|word| matches!(word.text.as_str(), "-f" | "--file"));
        let first = operands
            .iter()
            .find(|word| !word.text.is_empty())
            .filter(|_| !with_option)
            .map(|word| (*word).clone());
        for script in scripts.iter().chain(&first) {
            for command in script.text.split([';', '\n', '{', '}']) {
                let command = command.trim();
                let bare = command
                    .trim_start_matches(|c: char| c.is_ascii_digit() || " ,$!~+".contains(c));
                let bare = match bare.strip_prefix('/').and_then(|rest| rest.split_once('/')) {
                    Some((_, rest)) => rest.trim_start_matches(['I', ' ', '!']),
                    None => bare,
                };
                let flags = replacement_flags(bare);
                let letters = flags.split('w').next().unwrap_or_default();
                let runs = bare == "e" || bare.starts_with("e ") || letters.contains('e');
                if runs {
                    return stop("`sed` runs a command here");
                }
                let file = bare
                    .strip_prefix("w ")
                    .or_else(|| flags.split_once("w ").map(|(_, file)| file));
                if let Some(file) = file {
                    self.writes(&Word::plain(file.trim()), "sed")?;
                }
            }
        }
        if in_place {
            let is_script = |word: &&&Word| scripts.iter().any(|script| script.text == word.text);
            let files = operands
                .iter()
                .filter(|word| !word.text.is_empty() && !is_script(word));
            for file in files.skip(usize::from(!with_option)) {
                self.writes(file, "sed")?;
            }
        }
        Ok(())
    }

    /// Programs every operand of which is deleted, moved, overwritten or gets other permissions.
    fn changes_files(&mut self, name: &str, arguments: &[Word], input: Option<&Feed>) -> Outcome {
        let windows = self.syntax == Syntax::PowerShell;
        // `del /q`, `icacls x /grant me:F` and `attrib +r`.
        let switch = |word: &Word| match name {
            "icacls" | "takeown" | "attrib" => word.text.starts_with(['/', '+']),
            "del" | "erase" | "rd" | "rmdir" => {
                windows && word.text.starts_with('/') && word.text.len() == 2
            }
            _ => false,
        };
        let files: Vec<&Word> = operands(arguments)
            .into_iter()
            .filter(|word| !switch(word))
            .collect();
        // The options of a cmdlet are found by any beginning; `-Path:x` holds the value itself.
        for word in arguments.iter().filter(|word| windows && is_flag(word)) {
            if let Some((_, value)) = word
                .text
                .split_once(':')
                .filter(|(_, value)| !value.is_empty())
            {
                self.stays(&Word::plain(value), name, false)?;
            }
        }
        let moves = matches!(name, "mv" | "move" | "move-item" | "mi");
        let target = if moves {
            files.len().checked_sub(1).filter(|at| *at > 0)
        } else {
            None
        };
        let grants = matches!(
            name,
            "chmod" | "chown" | "chgrp" | "setfacl" | "chattr" | "icacls" | "set-acl" | "xattr"
        );
        for (at, word) in files.iter().enumerate() {
            // A mode or an owner is looked at like a file here, which does no harm.
            if grants && self.is_root(word) {
                continue;
            }
            if name.starts_with("tee") {
                self.redirected(word)?;
            } else if Some(at) == target {
                self.receives(word, name)?;
            } else {
                self.stays(word, name, false)?;
            }
        }
        for folder in values(arguments, "--target-directory", "-t")
            .iter()
            .filter(|_| name == "mv")
        {
            self.receives(folder, name)?;
        }
        if files.is_empty() && !matches!(input, None | Some(Feed::Listed)) && windows {
            return stop(format!(
                "it cannot be told in advance what `{name}` acts on"
            ));
        }
        Ok(())
    }

    /// Programs that put files somewhere.
    fn puts_files(&mut self, name: &str, arguments: &[Word]) -> Outcome {
        let files = operands(arguments);
        // A copy or a link with another name would hide what it is.
        let renames = matches!(
            name,
            "cp" | "ln" | "install" | "copy" | "copy-item" | "cpi" | "mklink" | "new-item" | "ni"
        );
        if renames && files.len() > 1 {
            let source = files.iter().find(|word| {
                let known = is_judged(&plain_name(&word.text));
                known
                    && word.text.contains(['/', '\\'])
                    && !matches!(self.spot(&word.text, false), super::Spot::Free)
            });
            if let Some(source) = source {
                return stop(format!("`{}` gets another name", source.text));
            }
            if files[0].known == Known::No && name != "new-item" {
                self.runs_unseen = true;
            }
        }
        match name {
            "tar" | "bsdtar" | "unzip" | "7z" => self.unpacks(name, arguments),
            "dd" => arguments
                .iter()
                .filter_map(|word| Some((word, word.text.strip_prefix("of=")?)))
                .try_for_each(|(word, file)| self.redirected(&word.with(file))),
            "patch" => {
                let folders = values(arguments, "--directory", "-d");
                folders
                    .iter()
                    .try_for_each(|folder| self.receives(folder, name))?;
                files
                    .first()
                    .map_or(Ok(()), |file| self.receives(file, name))
            }
            "sc" if files.first().is_some_and(|word| {
                matches!(
                    word.text.as_str(),
                    "create" | "delete" | "stop" | "start" | "config" | "failure" | "sdset"
                )
            }) =>
            {
                stop("`sc` changes services of the system")
            }
            "sc" | "set-content" | "add-content" | "ac" | "out-file" | "new-item" | "ni" => {
                self.sets_content(name, arguments)
            }
            "ln" | "mklink" => self.links(name, arguments),
            "rsync" | "scp" | "sftp" => self.sends(name, arguments),
            _ => {
                let named = values(arguments, "--target-directory", "-t");
                let mut folders = named.clone();
                for (at, word) in arguments.iter().enumerate() {
                    let option = word.text.to_lowercase();
                    if let Some((_, value)) = word
                        .text
                        .split_once(':')
                        .filter(|_| option.starts_with("-dest"))
                    {
                        folders.push(Word::plain(value));
                    }
                    if self.syntax == Syntax::PowerShell
                        && option.len() > 2
                        && "-destination".starts_with(&option)
                    {
                        folders.extend(arguments.get(at + 1).cloned());
                    }
                }
                folders
                    .iter()
                    .try_for_each(|folder| self.receives(folder, name))?;
                let rest = if named.is_empty() {
                    files.get(1..).unwrap_or_default()
                } else {
                    &[]
                };
                let last = usize::from(self.syntax == Syntax::Posix) * rest.len().saturating_sub(1);
                rest[last..]
                    .iter()
                    .try_for_each(|word| self.receives(word, name))
            }
        }
    }

    /// Archives, which put files where an option says.
    fn unpacks(&mut self, name: &str, arguments: &[Word]) -> Outcome {
        let files = operands(arguments);
        let folders = match name {
            "unzip" => values(arguments, "", "-d"),
            "7z" => values(arguments, "", "-o"),
            _ => values(arguments, "--directory", "-C"),
        };
        folders
            .iter()
            .try_for_each(|folder| self.receives(folder, name))?;
        let first = arguments
            .first()
            .map(|word| word.text.as_str())
            .unwrap_or_default();
        // `tar -xC folder -f file`: which word belongs to which letter is left open.
        let letters = first.trim_start_matches('-');
        if matches!(name, "tar" | "bsdtar") && !first.starts_with("--") {
            if letters.contains('P') {
                return stop(format!("`{name}` keeps paths that lead out of the project"));
            }
            if letters.contains('C') && first != "-C" {
                files
                    .iter()
                    .try_for_each(|word| self.receives(word, name))?;
            }
        }
        let creates =
            !first.starts_with("--") && first.contains(['c', 'r', 'u']) && name != "unzip";
        if creates && name != "7z" {
            let file = arguments.get(1).filter(|_| first.ends_with('f'));
            file.map_or(Ok(()), |file| self.receives(file, name))?;
        }
        if arguments.iter().any(|word| {
            let text = word.text.as_str();
            ["-P", "--absolute-names", "--remove-files"].contains(&text)
                || text.starts_with("--to-command")
                || text.starts_with("--checkpoint-action")
                || text.starts_with("--use-compress-program")
        }) {
            return stop(format!("`{name}` is told to do more than pack or unpack"));
        }
        Ok(())
    }

    /// The cmdlets that write a text to a file.
    fn sets_content(&mut self, name: &str, arguments: &[Word]) -> Outcome {
        let files = operands(arguments);
        let mut named: Vec<Word> = Vec::new();
        for (at, word) in arguments.iter().enumerate() {
            let option = word.text.to_lowercase();
            let (option, value) = option
                .split_once(':')
                .map_or((option.as_str(), None), |(o, _)| {
                    (o, word.text.split_once(':').map(|(_, value)| value))
                });
            let is_path = option.len() > 1
                && [
                    "-path",
                    "-literalpath",
                    "-filepath",
                    "-pspath",
                    "-name",
                    "-target",
                ]
                .iter()
                .any(|name| name.starts_with(option));
            if is_path {
                named.extend(value.map(Word::plain));
                named.extend(arguments.get(at + 1).filter(|_| value.is_none()).cloned());
            }
        }
        if named.is_empty() {
            named.extend(files.first().map(|word| (*word).clone()));
        }
        if let Some(text) = arguments.iter().find(|word| word.text.contains(' ')) {
            self.texts.push(text.text.clone());
        }
        named.iter().try_for_each(|file| self.receives(file, name))
    }

    /// A link that leads out makes every later path doubtful.
    fn links(&mut self, name: &str, arguments: &[Word]) -> Outcome {
        let files = operands(arguments);
        let target = files.first();
        let leads_out = target.is_some_and(|word| {
            word.known == Known::No || !matches!(self.spot(&word.text, true), super::Spot::Free)
        });
        self.linked_out |= leads_out;
        match files.as_slice() {
            [_, .., link] => {
                let out = std::mem::take(&mut self.linked_out);
                let outcome = self.receives(link, name);
                self.linked_out = out;
                outcome
            }
            _ => Ok(()),
        }
    }

    /// Copies that may go to another machine.
    fn sends(&mut self, name: &str, arguments: &[Word]) -> Outcome {
        let files = operands(arguments);
        if arguments
            .iter()
            .any(|word| word.text == "--remove-source-files")
        {
            files
                .iter()
                .try_for_each(|word| self.stays(word, name, false))?;
        }
        let target = files.last().filter(|_| files.len() > 1);
        let empties = arguments.iter().any(|word| word.text.starts_with("--del"));
        if let Some(target) = target.filter(|word| empties && !word.text.contains(':')) {
            self.stays(target, name, true)?;
        }
        match target {
            Some(word) if word.text.contains(':') || word.known == Known::No => {
                stop(format!("`{name}` writes to another machine"))
            }
            Some(word) => self.receives(word, name),
            None => Ok(()),
        }
    }

    /// `Start-Process git -ArgumentList push`.
    fn started(&mut self, arguments: &[Word]) -> Outcome {
        let lower: Vec<String> = arguments
            .iter()
            .map(|word| word.text.to_lowercase())
            .collect();
        if lower.iter().any(|text| text == "runas") {
            return stop("`Start-Process` asks for the rights of an administrator");
        }
        let mut command = Vec::new();
        for word in arguments {
            // `-FilePath:git` holds the value itself.
            let text = match word.text.split_once(':') {
                _ if word.text.contains(char::is_whitespace) => word.text.as_str(),
                Some((_, value)) if is_flag(word) => value,
                _ if is_flag(word) => "",
                _ => word.text.as_str(),
            };
            for part in text.split_whitespace() {
                command.push(word.with(part));
            }
        }
        self.behind(&command)?;
        self.program(&command, None).map(drop)
    }

    fn package_manager(&mut self, name: &str, arguments: &[Word], input: Option<&Feed>) -> Outcome {
        let own = before_dashes(arguments);
        let words = operands(own);
        let first = words
            .first()
            .map(|word| word.text.as_str())
            .unwrap_or_default();
        if words.first().is_some_and(|word| !word.is_exact()) {
            return stop(format!(
                "it cannot be told in advance what `{name}` is to do"
            ));
        }
        let publishes = |word: &str| {
            matches!(word, "publish" | "unpublish" | "dist-tag" | "deprecate" | "owner" | "access" | "token")
                // npm takes any beginning that is clear.
                || (word.len() > 1 && "publish".starts_with(word))
                || (word.len() > 2 && "unpublish".starts_with(word))
        };
        let runs_script = matches!(first, "run" | "run-script" | "test" | "t" | "start");
        let named = |word: &&Word| matches!(word.text.as_str(), "publish" | "unpublish");
        if !runs_script && (publishes(first) || words.iter().any(named)) {
            return stop(format!(
                "`{name} publish` and its relatives change what others install"
            ));
        }
        if first == "version"
            && words.len() > 1
            && !own.iter().any(|word| word.text.starts_with("--no-git-tag"))
        {
            return stop(format!("`{name} version` records a commit and a tag"));
        }
        let is_wrapper = matches!(first, "exec" | "x" | "dlx" | "create" | "init");
        if let Some(at) = arguments
            .iter()
            .position(|word| is_wrapper && word.text == first)
        {
            for code in values(&arguments[at + 1..], "--call", "-c") {
                self.text_as_code(&[code], Syntax::Posix)?;
            }
            return self.wrapped(&arguments[at + 1..], &[], input);
        }
        if name != "npm" && publish::is_known(first) {
            // `yarn vercel` runs what was installed under that name.
            let at = arguments
                .iter()
                .position(|word| word.text == first)
                .unwrap_or(0);
            return self.program(&arguments[at..], None).map(drop);
        }
        let is_file = name == "bun"
            && (first.contains(['.', '/'])
                || own.iter().any(|w| CODE_OPTIONS.contains(&w.text.as_str())));
        if is_file {
            return self.interpreter(name, arguments, input);
        }
        for code in
            values(own, "--script-shell", "")
                .iter()
                .chain(&values(own, "--node-options", ""))
        {
            scan(&code.text).map_or(Ok(()), stop)?;
        }
        if !matches!(
            first,
            "add"
                | "i"
                | "install"
                | "remove"
                | "uninstall"
                | "why"
                | "view"
                | "info"
                | "ls"
                | "up"
                | "update"
        ) {
            for word in words.iter().take(3) {
                publish::telling(&word.text)?;
            }
        }
        // `npm pkg set scripts.x=…` writes a script.
        if first == "pkg" || first == "config" || first == "set" {
            scan(&joined(arguments)).map_or(Ok(()), stop)?;
        }
        self.runs_unseen = true;
        Ok(())
    }

    fn cargo(&mut self, arguments: &[Word]) -> Outcome {
        let own = before_dashes(arguments);
        let verbs = [
            "login",
            "owner",
            "publish",
            "release",
            "smart-release",
            "workspaces",
            "yank",
        ];
        let words = operands(own);
        let verb = words.iter().find(|word| !word.text.starts_with('+'));
        if verb.is_some_and(|word| !word.is_exact()) {
            return stop("it cannot be told in advance what `cargo` is to do");
        }
        if let Some(word) = words
            .iter()
            .take(3)
            .find(|word| verbs.contains(&word.text.as_str()))
        {
            return stop(format!("`cargo {}` can publish", word.text));
        }
        for value in values(own, "--config", "") {
            scan(&value.text).map_or(Ok(()), stop)?;
        }
        let runs = verb
            .is_some_and(|word| matches!(word.text.as_str(), "run" | "r" | "x" | "xtask" | "make"));
        if runs {
            for word in operands(arguments).iter().skip(1) {
                publish::telling(&word.text)?;
            }
        }
        self.runs_unseen = true;
        Ok(())
    }

    fn container(&mut self, name: &str, arguments: &[Word]) -> Outcome {
        let texts = texts(arguments);
        let words = operands(arguments);
        let first = words.first().copied();
        if first.is_some_and(|word| !word.is_exact()) {
            return stop(format!(
                "it cannot be told in advance what `{name}` is to do"
            ));
        }
        let verbs = [
            "push", "deploy", "publish", "run", "exec", "create", "build",
        ];
        let verb = words
            .iter()
            .find(|word| verbs.contains(&word.text.as_str()));
        let verb = verb.map(|word| word.text.as_str()).unwrap_or_default();
        let runs = matches!(verb, "run" | "exec" | "create");
        let sends = matches!(verb, "push" | "deploy" | "publish");
        let type_registry = texts
            .iter()
            .any(|text| text.contains("type=registry") || text.contains("push=true"));
        if sends
            || type_registry
            || (!runs && texts.contains(&"--push"))
            || (name == "skopeo" && texts.contains(&"copy"))
        {
            return stop(format!(
                "`{name}` sends an image or a stack to another machine"
            ));
        }
        let drops = |word: &str| texts.contains(&word);
        if drops("cp") {
            if let Some(target) = words.last().filter(|word| !word.text.contains(':')) {
                self.receives(target, name)?;
            }
        }
        let volumes = drops("down") && texts.iter().any(|text| matches!(*text, "-v" | "--volumes"));
        if !runs
            && (drops("prune") || volumes || (drops("volume") && (drops("rm") || drops("remove"))))
        {
            return stop(format!(
                "`{name}` deletes data that may belong to other projects"
            ));
        }
        if texts
            .iter()
            .any(|text| text.starts_with("--privileged") || *text == "--pid=host")
        {
            return stop(format!(
                "`{name} --privileged` has the rights of an administrator"
            ));
        }
        for mount in values(arguments, "--volume", "-v")
            .iter()
            .chain(&values(arguments, "--mount", ""))
        {
            let parts = mount.text.split(',');
            let source = parts
                .clone()
                .find_map(|part| {
                    part.strip_prefix("source=")
                        .or_else(|| part.strip_prefix("src="))
                })
                .or_else(|| mount.text.split(':').next())
                .unwrap_or_default();
            let read_only =
                mount.text.ends_with(":ro") || parts.clone().any(|part| part == "readonly");
            let folder = source.starts_with(['/', '~', '.']);
            let out =
                !matches!(self.spot(source, true), super::Spot::Free) && !self.holds_free(source);
            if mount.known != Known::Exactly {
                return stop(format!(
                    "it cannot be told in advance what `{name}` is given"
                ));
            }
            if folder && out && !read_only {
                return stop(format!("`{name}` is given `{source}`, outside the project"));
            }
        }
        if runs {
            self.behind(arguments)?;
        }
        Ok(())
    }

    /// What `ssh` runs on the other machine, where nothing is part of the project.
    fn remote(&mut self, arguments: &[Word], input: Option<&Feed>) -> Outcome {
        let mut at = 0;
        while let Some(word) = arguments.get(at).filter(|word| is_flag(word)) {
            if word.text.contains("ProxyCommand") || word.text.contains("LocalCommand") {
                return stop("`ssh` is told to run another program");
            }
            let takes_value =
                word.text.len() == 2 && "bcDEeFIiJLlmOopQRSWw".contains(&word.text[1..]);
            if let Some(value) = arguments.get(at + 1).filter(|_| takes_value) {
                if value.text.contains("Command") {
                    return stop("`ssh` is told to run another program");
                }
            }
            at += 1 + usize::from(takes_value);
        }
        let command = arguments.get(at + 1..).unwrap_or_default();
        let (here, been) = (self.here.take(), self.been.take());
        let words = joined(command);
        let mut words = words.split_whitespace();
        let feeds_shell = input.is_some() && words.any(|word| SHELLS.contains(&word));
        let outcome = if command.is_empty() || feeds_shell {
            self.standard_input("ssh", input, Syntax::Posix)
        } else {
            self.text_as_code(command, Syntax::Posix)
        };
        (self.here, self.been) = (here, been);
        outcome
    }

    /// Looks for a command behind the words of a program that may run one.
    pub(super) fn behind(&mut self, arguments: &[Word]) -> Outcome {
        for (at, word) in arguments.iter().enumerate() {
            let name = plain_name(&word.text);
            let found = word.is_exact()
                && at + 1 < arguments.len()
                && is_judged(&name)
                && !WORDLIKE.contains(&name.as_str());
            if found {
                self.program(&arguments[at..], None)?;
            }
        }
        Ok(())
    }

    fn unknown(&mut self, first: &Word, name: &str, arguments: &[Word], fed: bool) -> Outcome {
        publishes(name, arguments)?;
        let is_file = first.text.contains(['/', '\\'])
            || [".ps1", ".sh"].iter().any(|end| name.ends_with(end));
        if is_file {
            publish::telling(name)?;
        }
        if is_file || fed {
            self.runs_unseen = true;
        }
        let runs = [
            "poetry", "uv", "pipenv", "hatch", "pdm", "rye", "bundle", "mise", "asdf", "direnv",
            "rbenv", "nix", "conda",
        ];
        if runs.contains(&name) {
            let at = arguments
                .iter()
                .position(|word| matches!(word.text.as_str(), "run" | "exec" | "x"));
            if let Some(at) = at {
                self.wrapped(&arguments[at + 1..], &[], None)?;
            }
        }
        arguments_scanned(arguments)?;
        self.behind(arguments)
    }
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

fn publishes(name: &str, arguments: &[Word]) -> Outcome {
    let hit = arguments.iter().find(|word| {
        matches!(
            word.text.as_str(),
            "publish" | "unpublish" | "deploy" | "undeploy" | "upload" | "push"
        )
    });
    match hit {
        _ if name.starts_with("publish-") => stop(format!("`{name}` publishes")),
        Some(word) => stop(format!("`{name} {}` can publish or deploy", word.text)),
        None => Ok(()),
    }
}

/// Looks into arguments that hold more than one word.
fn arguments_scanned(arguments: &[Word]) -> Outcome {
    let spaced = arguments.iter().filter(|word| {
        word.text
            .contains(|c: char| c.is_whitespace() || ";|&(`".contains(c))
    });
    for word in spaced {
        scan(&word.text).map_or(Ok(()), stop)?;
    }
    Ok(())
}
