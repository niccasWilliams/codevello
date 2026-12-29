//! Which uses of git the auto mode stops for.
//!
//! This one is a list of what may run: a name git does not know can be an alias for anything.

use super::line::{Known, Word};
use super::scan::scan;
use super::{stop, Outcome, State};
use crate::command::rules::is_option;

/// Commands that send nothing and lose nothing, however they are used.
const PLAIN: &[&str] = &[
    "add",
    "annotate",
    "apply",
    "archive",
    "bisect",
    "blame",
    "bundle",
    "cat-file",
    "check-attr",
    "check-ignore",
    "check-ref-format",
    "cherry",
    "clone",
    "column",
    "count-objects",
    "describe",
    "diff",
    "diff-files",
    "diff-index",
    "diff-tree",
    "difftool",
    "for-each-ref",
    "format-patch",
    "fsck",
    "gc",
    "grep",
    "hash-object",
    "help",
    "init",
    "log",
    "ls-files",
    "ls-remote",
    "ls-tree",
    "maintenance",
    "merge-base",
    "merge-file",
    "merge-tree",
    "mergetool",
    "name-rev",
    "patch-id",
    "range-diff",
    "rev-list",
    "rev-parse",
    "shortlog",
    "show",
    "show-branch",
    "show-ref",
    "sparse-checkout",
    "status",
    "stripspace",
    "var",
    "verify-commit",
    "verify-tag",
    "version",
    "whatchanged",
    "write-tree",
];
/// Settings that name something git runs, or where it sends to.
const RUNNING_SETTINGS: &[&str] = &[
    "alias.",
    "command",
    "core.askpass",
    "core.editor",
    "core.fsmonitor",
    "core.gitproxy",
    "core.hookspath",
    "core.pager",
    "core.sshcommand",
    "credential",
    "driver",
    "external",
    "filter.",
    "gpg",
    "include",
    "pager.",
    "program",
    "sequence.editor",
    "textconv",
    "url.",
];

impl State<'_> {
    pub(super) fn git(&mut self, arguments: &[Word]) -> Outcome {
        let mut rest = arguments;
        let verb = loop {
            let Some((word, behind)) = rest.split_first() else {
                return Ok(());
            };
            let text = word.text.as_str();
            let setting = match text {
                _ if !word.is_exact() => {
                    return stop("it cannot be told in advance what `git` is to do");
                }
                "-C" | "--git-dir" | "--work-tree" | "--namespace" => {
                    rest = behind.get(1..).unwrap_or_default();
                    continue;
                }
                "-c" | "--config-env" => {
                    rest = behind.get(1..).unwrap_or_default();
                    behind.first()
                }
                "-p"
                | "-P"
                | "--paginate"
                | "--no-pager"
                | "--bare"
                | "--no-replace-objects"
                | "--no-optional-locks"
                | "--literal-pathspecs"
                | "--glob-pathspecs"
                | "--no-advice"
                | "--icase-pathspecs" => {
                    rest = behind;
                    continue;
                }
                "--version" | "--help" | "-v" | "-h" | "--exec-path" | "--html-path"
                | "--man-path" => return Ok(()),
                _ if text.starts_with("--git-dir=") || text.starts_with("--work-tree=") => {
                    rest = behind;
                    continue;
                }
                _ if text.starts_with('-') => {
                    return stop(format!("`git {text}` can change what git runs"));
                }
                _ => {
                    rest = behind;
                    break text.to_owned();
                }
            };
            if setting.is_none_or(|word| !word.is_exact() || runs(&word.text)) {
                return stop("`git -c` can change what git runs");
            }
        };
        self.git_verb(&verb, rest)
    }

    #[allow(
        clippy::too_many_lines,
        clippy::match_same_arms,
        reason = "one table, a line for each command of git"
    )]
    fn git_verb(&mut self, verb: &str, rest: &[Word]) -> Outcome {
        let texts: Vec<&str> = rest.iter().map(|word| word.text.as_str()).collect();
        let options: Vec<&str> = texts
            .iter()
            .copied()
            .take_while(|text| *text != "--")
            .filter(|text| text.starts_with('-') && *text != "-")
            .collect();
        let has =
            |long: &str, short: Option<char>| options.iter().any(|t| is_option(t, long, short));
        let only = |known: &[&str]| options.iter().all(|option| known.contains(option));
        let operands: Vec<&Word> = rest
            .iter()
            .filter(|word| !options.contains(&word.text.as_str()))
            .collect();
        let first = texts.first().copied().unwrap_or_default();
        let discards = || {
            stop(format!(
                "`git {verb}` can discard work that is not committed"
            ))
        };
        let rewrites = || stop(format!("`git {verb}` can rewrite or drop history"));
        let commits = || stop(format!("`git {verb}` records a commit"));
        let unsure = rest.iter().any(|word| word.known != Known::Exactly);
        let runs_another = [
            "--upload-pack",
            "--receive-pack",
            "--extcmd",
            "--open-files-in-pager",
        ];
        if texts.iter().any(|text| text.starts_with("ext::"))
            || options.iter().any(|option| {
                runs_another.iter().any(|long| option.starts_with(long)) || option.starts_with("-O")
            })
        {
            return stop(format!("`git {verb}` is told to run another program"));
        }
        // From here on, what a variable holds could be the option that makes the difference.
        let loses = [
            "branch",
            "checkout",
            "clean",
            "config",
            "fetch",
            "reflog",
            "remote",
            "reset",
            "restore",
            "rm",
            "stash",
            "submodule",
            "switch",
            "tag",
            "worktree",
        ];
        if unsure && loses.contains(&verb) {
            return stop(format!(
                "it cannot be told in advance what `git {verb}` acts on"
            ));
        }
        match verb {
            "push" | "send-email" | "send-pack" | "http-push" | "svn" | "p4" => {
                stop(format!("`git {verb}` sends commits to another machine"))
            }
            // Only in the first place: behind an option it could be the message.
            "commit" if first == "--dry-run" => Ok(()),
            "commit" if has("--amend", None) => {
                stop("`git commit --amend` rewrites the last commit")
            }
            "merge" | "pull" if matches!(first, "--ff-only" | "--no-commit") => Ok(()),
            "cherry-pick" | "revert" if matches!(first, "-n" | "--no-commit") => Ok(()),
            "commit" | "commit-tree" | "am" | "merge" | "pull" | "cherry-pick" | "revert"
            | "subtree" => commits(),
            "clean" if first == "--dry-run" || lists_only(first) => Ok(()),
            "reset" => {
                let harmless = only(&["-q", "--quiet", "--mixed", "-N", "--intent-to-add"]);
                let paths = texts.iter().position(|text| *text == "--");
                let before = paths.map_or(operands.as_slice(), |_| {
                    let count = texts.iter().take_while(|text| **text != "--");
                    &operands[..count.filter(|text| !text.starts_with('-')).count()]
                });
                let mut before = before.iter().map(|word| word.text.as_str());
                if !harmless {
                    discards()
                } else if before.all(|text| text == "HEAD" || self.is_there(text)) {
                    Ok(())
                } else {
                    rewrites()
                }
            }
            "checkout" => {
                let harmless = only(&[
                    "-b",
                    "-q",
                    "-t",
                    "-d",
                    "-l",
                    "--quiet",
                    "--track",
                    "--no-track",
                    "--detach",
                    "--orphan",
                    "--progress",
                    "--guess",
                ]);
                let creates = has("--orphan", Some('b'));
                let names_branch = match operands.as_slice() {
                    [] => true,
                    [one] => {
                        let text = one.text.as_str();
                        !text.contains(['*', '?', '['])
                            && !text.starts_with([':', '.'])
                            && !self.is_there(text)
                    }
                    [_, start] => creates && start.text != "--",
                    _ => false,
                };
                if harmless && names_branch && !texts.contains(&"--") {
                    Ok(())
                } else {
                    discards()
                }
            }
            "switch" => {
                if only(&[
                    "-c",
                    "-d",
                    "-q",
                    "-t",
                    "--create",
                    "--detach",
                    "--guess",
                    "--no-guess",
                    "--no-track",
                    "--orphan",
                    "--quiet",
                    "--track",
                ]) {
                    Ok(())
                } else {
                    discards()
                }
            }
            "restore" => {
                let staged = options
                    .iter()
                    .any(|option| matches!(*option, "--staged" | "-S"));
                if staged && only(&["--staged", "-S", "-q", "--quiet"]) {
                    Ok(())
                } else {
                    discards()
                }
            }
            "branch" => {
                let forced = options.iter().any(|option| {
                    !option.starts_with("--") && option.contains(['D', 'M', 'C', 'f'])
                });
                if forced
                    || options
                        .iter()
                        .any(|option| option.starts_with("--fo") && !option.starts_with("--format"))
                {
                    stop("`git branch` can drop commits when it is forced")
                } else {
                    Ok(())
                }
            }
            "stash" if !matches!(first, "drop" | "clear") => Ok(()),
            "clean" | "stash" => discards(),
            "tag" if has("--delete", Some('d')) || has("--force", Some('f')) => {
                stop("`git tag` deletes or replaces a tag")
            }
            "tag" => Ok(()),
            "fetch" => {
                let forced =
                    has("--force", Some('f')) || texts.iter().any(|text| text.starts_with('+'));
                if forced || has("--update-head-ok", Some('u')) {
                    rewrites()
                } else {
                    Ok(())
                }
            }
            "rm" | "mv" if has("--force", Some('f')) => discards(),
            "rm" | "mv" => operands
                .iter()
                .filter(|word| word.text != "--")
                .try_for_each(|word| self.stays(word, &format!("git {verb}"), false)),
            "reflog" if matches!(first, "" | "show" | "exists") || first.starts_with('-') => Ok(()),
            "gc" if options.iter().any(|option| option.starts_with("--prune")) => rewrites(),
            "worktree"
                if matches!(first, "add")
                    && !has("--force", Some('f'))
                    && !has("-B", Some('B')) =>
            {
                Ok(())
            }
            "worktree" if matches!(first, "list" | "prune" | "lock" | "unlock") => Ok(()),
            "worktree" => discards(),
            "submodule" if first == "foreach" => {
                let code: Vec<&str> = texts[1..]
                    .iter()
                    .copied()
                    .filter(|t| *t != "--recursive")
                    .collect();
                self.code(&code.join(" "), super::Syntax::Posix)
            }
            "submodule" if has("--force", Some('f')) || matches!(first, "deinit") => discards(),
            "submodule" | "remote" => Ok(()),
            "bisect" if first == "run" => self.wrapped(&rest[1..], &[], None),
            "notes" if matches!(first, "" | "list" | "show") => Ok(()),
            "symbolic-ref" if operands.len() == 1 && !has("--delete", Some('d')) => Ok(()),
            "lfs"
                if matches!(
                    first,
                    "fetch"
                        | "pull"
                        | "ls-files"
                        | "status"
                        | "track"
                        | "install"
                        | "env"
                        | "version"
                ) =>
            {
                Ok(())
            }
            "config" => git_config(&texts, &options, operands.len()),
            "rebase" | "filter-branch" | "filter-repo" | "update-ref" | "replace" | "reflog"
            | "prune" | "fast-import" | "symbolic-ref" | "notes" => rewrites(),
            "read-tree" | "checkout-index" => discards(),
            _ if PLAIN.contains(&verb) => {
                let runs = has("--exec", Some('x'));
                self.outputs(rest, &format!("git {verb}"))?;
                match scan(&texts.join(" ")) {
                    Some(why) if runs && verb == "difftool" => stop(why),
                    _ => Ok(()),
                }
            }
            _ => stop(format!("`git {verb}` may be an alias for something else")),
        }
    }

    /// Whether a word that could be a branch is a file here, which git would then take.
    fn is_there(&self, text: &str) -> bool {
        let dirs = self.here.iter().flatten();
        let mut paths = dirs.filter_map(|dir| self.absolute(dir, text));
        self.here.is_none() || paths.any(|path| path.symlink_metadata().is_ok())
    }
}

/// `git clean -nd`: any letters that take no value, with the one for a rehearsal among them.
fn lists_only(option: &str) -> bool {
    let letters = option.strip_prefix('-').unwrap_or_default();
    letters.contains('n') && letters.chars().all(|c| "ndxXq".contains(c))
}

fn runs(setting: &str) -> bool {
    let name = setting.split('=').next().unwrap_or(setting).to_lowercase();
    RUNNING_SETTINGS.iter().any(|part| name.contains(part))
}

fn git_config(texts: &[&str], options: &[&str], operands: usize) -> Outcome {
    let reads = options
        .iter()
        .any(|option| option.starts_with("--get") || matches!(*option, "--list" | "-l"));
    let verb = matches!(texts.first(), Some(&("get" | "list")));
    let ways = ["--unset", "--re", "--add", "--e", "-e"];
    let changes = operands > 1
        || texts.first() == Some(&"edit")
        || options
            .iter()
            .any(|option| ways.iter().any(|way| option.starts_with(way)));
    if reads || verb || !changes {
        return Ok(());
    }
    if options.iter().any(|option| {
        ["--gl", "--sy", "--f", "-f"]
            .iter()
            .any(|part| option.starts_with(part))
    }) {
        return stop("`git config` changes settings outside the project");
    }
    if texts.iter().any(|text| runs(text)) {
        return stop("`git config` can change what git runs");
    }
    Ok(())
}
