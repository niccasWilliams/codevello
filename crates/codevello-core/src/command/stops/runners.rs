//! Package managers and builders, which run what the project defines under a name.

use super::languages::CODE_OPTIONS;
use super::line::{Feed, Known, Word};
use super::options::{
    base_name, before_dashes, commands, is_flag, joined, operands, plain_name, read, rehearses,
    texts, values, Shape,
};
use super::programs::{arguments_scanned, is_judged, WORDLIKE};
use super::scan::scan;
use super::{publish, stop, Outcome, State};
use crate::command::rules::DEV_TOOLS;
use crate::command::Syntax;

/// The runners of scripts that come with a package manager for JavaScript.
pub(super) const SCRIPT_RUNNERS: &[&str] = &["bun", "npm", "pnpm", "yarn"];
#[rustfmt::skip]
pub(super) const BUILDERS: &[&str] = &[
    "ant", "bazel", "bazelisk", "buck2", "cake", "cmake", "doit", "fab", "gmake", "gradle", "gradlew", "grunt", "gulp", "inv", "invoke",
    "just", "lein", "make", "mage", "meson", "mix", "moon", "nuke", "mvn", "mvnw", "ninja", "nox", "nx", "rake", "sbt", "task",
    "tox", "turbo",
];

/// Options of the package managers that take a value. The short ones differ.
#[rustfmt::skip]
const MANAGER: Shape = Shape {
    letters: "CFw",
    longs: &[
        "--cache", "--config", "--cwd", "--dir", "--filter", "--filter-prod", "--loglevel", "--modules-dir",
        "--node-options", "--package", "--prefix", "--registry", "--reporter", "--script-shell", "--store-dir",
        "--tag", "--test-pattern", "--userconfig", "--workspace", "--workspace-concurrency",
    ],
};
#[rustfmt::skip]
const MANAGER_ALONE: &[&str] = &[
    "--bun", "--color", "--frozen-lockfile", "--global", "--if-present", "--ignore-scripts",
    "--include-workspace-root", "--no-audit", "--no-color", "--no-fund", "--no-save", "--offline", "--parallel",
    "--prefer-offline", "--production", "--recursive", "--stream", "--workspace-root", "--workspaces", "-D", "-g",
    "-r", "-s", "-ws",
];

impl State<'_> {
    pub(super) fn package_manager(
        &mut self,
        name: &str,
        arguments: &[Word],
        input: Option<&Feed>,
    ) -> Outcome {
        for option in ["--script-shell", "--node-options"] {
            for code in values(before_dashes(arguments), option, "") {
                scan(&code.text).map_or(Ok(()), stop)?;
            }
        }
        // `pnpm -w` means the root, and takes no value.
        let alone: Vec<&str> = if name == "pnpm" {
            MANAGER_ALONE.iter().copied().chain(["-w"]).collect()
        } else {
            MANAGER_ALONE.to_vec()
        };
        let shape = Shape {
            letters: if name == "pnpm" {
                "CF"
            } else {
                MANAGER.letters
            },
            ..MANAGER
        };
        for at in commands(arguments, shape, &alone) {
            self.manages(name, &arguments[at..], input)?;
        }
        self.runs_unseen = true;
        Ok(())
    }

    /// What a package manager does, with its command in the first word.
    fn manages(&mut self, name: &str, words: &[Word], input: Option<&Feed>) -> Outcome {
        let Some((verb, rest)) = words.split_first() else {
            return Ok(());
        };
        if !verb.is_exact() {
            return stop(format!(
                "it cannot be told in advance what `{name}` is to do"
            ));
        }
        let own = before_dashes(words);
        let text = verb.text.as_str();
        // npm takes any beginning that is clear.
        let begins = |long: &str, least: usize| {
            text == long || (name == "npm" && text.len() >= least && long.starts_with(text))
        };
        let sends = begins("publish", 2)
            || begins("unpublish", 3)
            || matches!(
                text,
                "dist-tag" | "deprecate" | "undeprecate" | "owner" | "access" | "token" | "stage"
            )
            || (name == "yarn"
                && text == "npm"
                && rest.first().is_some_and(|w| w.text == "publish"));
        if sends && !rehearses(own) {
            return stop(format!("`{name} {text}` changes what others install"));
        }
        match text {
            "pm" if name == "bun" && rest.first().is_some_and(|word| word.text == "version") => {
                stop("`bun pm version` records a commit and a tag")
            }
            "version" if name != "bun" => {
                let shows = rest.iter().all(|word| word.text == "--json");
                let plain = own.iter().any(|word| word.text.starts_with("--no-git-tag"));
                if shows || plain {
                    Ok(())
                } else {
                    stop(format!("`{name} version` records a commit and a tag"))
                }
            }
            "exec" | "x" | "dlx" | "create" | "init" | "innit" => {
                for code in values(rest, "--call", "-c") {
                    self.text_as_code(&[code], Syntax::Posix)?;
                }
                self.wrapped(rest, &[], input)
            }
            "workspace" if name == "yarn" => {
                let mut words = vec![Word::plain(name)];
                words.extend_from_slice(rest.get(1..).unwrap_or_default());
                self.program(&words, None).map(drop)
            }
            "workspaces" if name == "yarn" => self.each_workspace(rest),
            "run" | "run-script" | "rum" | "urn" => self.scripts(name, rest, input),
            "test" | "t" | "tst" | "start" | "stop" | "restart" | "add" | "i" | "install"
            | "ci" | "remove" | "uninstall" | "rm" | "why" | "view" | "info" | "ls" | "list"
            | "up" | "update" | "outdated" | "audit" | "link" | "pack" | "dedupe" | "prune"
            | "cache" => Ok(()),
            // These write scripts and settings.
            "config" | "c"
                if rest.first().is_some_and(|word| word.text == "set")
                    && !joined(own).contains("--location=project")
                    && !joined(own).contains("--location project")
                    && name == "npm" =>
            {
                stop("`npm config set` changes settings outside the project")
            }
            "pkg" | "config" | "set" | "set-script" | "c" => {
                scan(&joined(words)).map_or(Ok(()), stop)
            }
            _ if name != "npm" => self.scripts(name, words, input),
            _ => Ok(()),
        }
    }

    /// `yarn workspaces foreach -A run build`.
    fn each_workspace(&mut self, rest: &[Word]) -> Outcome {
        let Some((_, rest)) = rest.split_first() else {
            return Ok(());
        };
        let shape = Shape {
            letters: "j",
            longs: &["--include", "--exclude", "--from", "--jobs", "--since"],
        };
        for at in commands(
            rest,
            shape,
            &["-A", "-p", "-t", "-i", "-R", "-W", "-pt", "-Apt"],
        ) {
            let mut words = vec![Word::plain("yarn")];
            words.extend_from_slice(&rest[at..]);
            self.program(&words, None)?;
        }
        Ok(())
    }

    /// Runs a script by its name. Without `run`, some also take the name of a program that the
    /// project has installed.
    fn scripts(&mut self, name: &str, words: &[Word], input: Option<&Feed>) -> Outcome {
        let given = read(words, MANAGER);
        let Some(script) = given.operands.first() else {
            return Ok(());
        };
        if script.known == Known::OneOf && !script.glob && !script.guessed {
            // `npm run "$t"` in a loop: each of the names is written down.
            return given.operands.iter().try_for_each(|word| {
                let tool = plain_name(&word.text);
                if word.known != Known::OneOf || (name != "npm" && is_judged(&tool)) {
                    return stop(format!(
                        "it cannot be told in advance what `{name}` is to do"
                    ));
                }
                publish::telling(&word.text)
            });
        }
        if !script.is_exact() {
            return stop(format!(
                "it cannot be told in advance what `{name}` is to do"
            ));
        }
        let at = words.iter().position(|word| word.text == script.text);
        let command = &words[at.unwrap_or(0)..];
        let is_file = name == "bun"
            && (script.text.contains(['.', '/'])
                || words
                    .iter()
                    .any(|w| CODE_OPTIONS.contains(&w.text.as_str())));
        if is_file {
            return self.interpreter(name, words, input);
        }
        let tool = plain_name(&script.text);
        let is_tool = is_judged(&tool) && !WORDLIKE.contains(&tool.as_str());
        if name != "npm" && is_tool {
            // `yarn vercel` runs what was installed under that name.
            return self.program(command, None).map(drop);
        }
        publish::telling(&script.text)?;
        let passed = given.operands.iter().skip(1);
        let mut passed = passed.filter(|word| publish::is_telling(&word.text));
        let harmless = publish::is_check(&script.text) || DEV_TOOLS.contains(&tool.as_str());
        match passed.next().filter(|_| !harmless) {
            Some(word) => stop(format!(
                "`{} {}` sounds like publishing or deploying",
                script.text, word.text
            )),
            None => Ok(()),
        }
    }

    pub(super) fn cargo(&mut self, arguments: &[Word]) -> Outcome {
        #[rustfmt::skip]
        let shape = Shape {
            letters: "ZCpFj",
            longs: &[
                "--bench", "--bin", "--color", "--config", "--example", "--exclude", "--features", "--index",
                "--jobs", "--lockfile-path", "--manifest-path", "--message-format", "--package", "--profile",
                "--registry", "--root", "--target", "--target-dir", "--test", "--token",
            ],
        };
        let own = before_dashes(arguments);
        let given = read(own, shape);
        let verb = given
            .operands
            .iter()
            .find(|word| !word.text.starts_with('+'));
        self.runs_unseen = true;
        for value in given.values(&["--config"]) {
            scan(&value.text).map_or(Ok(()), stop)?;
        }
        let Some(verb) = verb else {
            return Ok(());
        };
        let text = verb.text.as_str();
        if !verb.is_exact() {
            return stop("it cannot be told in advance what `cargo` is to do");
        }
        let sends = matches!(
            text,
            "login"
                | "logout"
                | "owner"
                | "publish"
                | "release"
                | "smart-release"
                | "workspaces"
                | "ws"
                | "yank"
                | "dist"
        );
        let looks = matches!(text, "workspaces" | "ws" | "dist")
            && !given
                .operands
                .iter()
                .any(|w| matches!(w.text.as_str(), "publish" | "version" | "host" | "release"));
        if sends && !looks && !rehearses(own) {
            return stop(format!("`cargo {text}` can publish"));
        }
        if matches!(text, "run" | "r" | "x" | "xtask" | "make") {
            let at = arguments.iter().position(|word| word.text == text);
            let all = read(&arguments[at.map_or(0, |at| at + 1)..], shape);
            let named = all.values(&["--bin", "--example", "--package", "-p"]);
            let passed: Vec<&Word> = all.operands.iter().filter(|word| !is_flag(word)).collect();
            for word in named.iter().chain(passed.first().copied()) {
                publish::telling(&word.text)?;
            }
        }
        if matches!(text, "fmt" | "fix" | "update" | "add" | "remove" | "clean") {
            for file in given.values(&["--manifest-path"]) {
                self.stays(&file, &format!("cargo {text}"), true)?;
            }
        }
        if text == "install" {
            for folder in given.values(&["--root"]) {
                self.receives(&folder, "cargo install")?;
            }
        }
        Ok(())
    }

    pub(super) fn dotnet(&mut self, arguments: &[Word]) -> Outcome {
        let words = operands(before_dashes(arguments));
        let words: Vec<&str> = words.iter().map(|word| word.text.as_str()).collect();
        let sends = matches!(
            words.as_slice(),
            ["nuget", "push" | "delete", ..] | ["workload" | "sdk", "install", ..]
        );
        let targets = arguments.iter().filter_map(|word| {
            let lower = word.text.to_lowercase();
            let is_target = ["--target=", "/t:", "-t:", "/target:"]
                .iter()
                .any(|sign| lower.starts_with(sign));
            is_target.then_some(lower)
        });
        for target in targets {
            let name = target.split(['=', ':']).nth(1).unwrap_or_default();
            // This one builds into a folder, unless a profile says more.
            if name != "publish" || words.first() == Some(&"cake") {
                publish::telling(name)?;
            }
        }
        // `dotnet publish` builds into a folder, unless it is told to go further.
        let further = [
            "publishprofile",
            "publishcontainer",
            "containerregistry",
            "webpublishmethod",
            "deployonbuild",
        ];
        let lower: Vec<String> = texts(arguments)
            .iter()
            .map(|text| text.to_lowercase())
            .collect();
        let further = lower
            .iter()
            .any(|text| further.iter().any(|sign| text.contains(sign)));
        if sends || further {
            return stop(format!("`dotnet {}` can publish", words.join(" ")));
        }
        if words.first() == Some(&"run") {
            let passed = arguments.iter().skip_while(|word| word.text != "--").nth(1);
            passed.map_or(Ok(()), |word| publish::telling(&word.text))?;
        }
        self.runs_unseen = true;
        Ok(())
    }

    pub(super) fn builder(
        &mut self,
        name: &str,
        arguments: &[Word],
        input: Option<&Feed>,
    ) -> Outcome {
        let shape = builder_shape(name);
        let given = read(arguments, shape);
        let first = given.operands.first().map(|word| word.text.as_str());
        if first == Some("exec") && matches!(name, "nx" | "moon" | "lerna") {
            let at = arguments.iter().position(|word| word.text == "exec");
            return self.each_package(&arguments[at.map_or(0, |at| at + 1)..]);
        }
        // `./gradlew bootBuildImage --publishImage`, `-Dspring-boot.build-image.publish=true`.
        let sends = |word: &&Word| {
            let text = word.text.to_lowercase();
            matches!(text.as_str(), "--publishimage" | "--push" | "--publish")
                || text.ends_with("publish=true")
        };
        if let Some(word) = arguments.iter().find(sends) {
            return stop(format!("`{name} {}` sends something elsewhere", word.text));
        }
        // These only say what they would do.
        let rehearses = rehearses(arguments)
            || (matches!(name, "make" | "gmake" | "just")
                && arguments
                    .iter()
                    .any(|word| matches!(word.text.as_str(), "-n" | "--just-print" | "--recon")));
        for file in given.values(&[
            "--file",
            "-f",
            "--makefile",
            "--justfile",
            "--build-file",
            "-b",
        ]) {
            let from_input = matches!(file.text.as_str(), "-" | "/dev/stdin");
            let seen = matches!(input, None | Some(Feed::Text(_)));
            if file.known == Known::No || (from_input && !seen) {
                return stop(format!(
                    "`{name}` runs text that comes from another command"
                ));
            }
        }
        let named = given.values(&["-t", "--target", "--targets", "-s", "--session", "-e"]);
        let targets: Vec<&Word> = given
            .operands
            .iter()
            .chain(&named)
            .filter(|word| !is_setting(word))
            .collect();
        for target in &targets {
            let text = target.text.as_str();
            // `nx run app:deploy`, `//app:push`, `//app:api.apply`, `+deploy`.
            let last = text.rsplit(':').next().unwrap_or(text);
            if last.rsplit_once('.').is_some_and(|(_, end)| end == "apply") {
                return stop(format!(
                    "`{name} {text}` sounds like publishing or deploying"
                ));
            }
            if !rehearses {
                publish::telling(last)?;
                publish::telling(text)?;
            }
            if matches!(text, "jib" | "jib:build" | "bootBuildImage--publishImage")
                || text.ends_with(":jib")
            {
                return stop(format!("`{name} {text}` sends an image to another machine"));
            }
        }
        self.installs(name, arguments, &targets)?;
        arguments_scanned(arguments)?;
        self.runs_unseen = true;
        Ok(())
    }

    /// `lerna exec -- …` and its relatives: a command, or the text of one, for each package.
    pub(super) fn each_package(&mut self, words: &[Word]) -> Outcome {
        let dashes = words.iter().position(|word| word.text == "--");
        let words = dashes.map_or(words, |at| &words[at + 1..]);
        for word in words.iter().filter(|word| word.text.contains(' ')) {
            self.text_as_code(std::slice::from_ref(word), Syntax::Posix)?;
        }
        // Where it runs is one folder of many.
        self.beside(|state| {
            (state.here, state.been) = (None, None);
            state.wrapped(words, &[], None)
        })
    }

    /// `make install` writes to the folders of the system unless it is told another one.
    fn installs(&self, name: &str, arguments: &[Word], targets: &[&Word]) -> Outcome {
        if !matches!(name, "make" | "gmake" | "ninja" | "meson" | "cmake") {
            return Ok(());
        }
        let is_target = |word: &&&Word| {
            matches!(
                word.text.as_str(),
                "install" | "uninstall" | "install/strip" | "install-strip"
            )
        };
        let told = name == "cmake"
            && arguments
                .first()
                .is_some_and(|word| word.text == "--install");
        if !told && targets.iter().find(is_target).is_none() {
            return Ok(());
        }
        let folders = arguments.iter().filter_map(|word| {
            let (name, value) = word.text.split_once('=')?;
            let sets = matches!(
                name,
                "DESTDIR" | "PREFIX" | "prefix" | "--prefix" | "--destdir"
            );
            sets.then(|| word.with(value))
        });
        let mut folders: Vec<Word> = folders.collect();
        for option in ["--prefix", "--destdir"] {
            let at = arguments.iter().position(|word| word.text == option);
            folders.extend(at.and_then(|at| arguments.get(at + 1)).cloned());
        }
        let inside = folders
            .iter()
            .any(|folder| self.receives(folder, name).is_ok());
        if inside {
            return Ok(());
        }
        stop(format!("`{name} install` puts files outside the project"))
    }

    /// Checkers and formatters, which may write to the files they are given.
    pub(super) fn formats(&mut self, name: &str, arguments: &[Word]) -> Outcome {
        self.runs_unseen = true;
        for word in operands(arguments) {
            let text = word.text.as_str();
            let leads_out =
                text.starts_with(['/', '~']) || text.starts_with("..") || text.contains(":\\");
            if leads_out && !self.is_root(word) {
                self.stays(word, name, true)?;
            }
        }
        Ok(())
    }
}

fn is_setting(word: &Word) -> bool {
    word.text
        .split_once('=')
        .is_some_and(|(name, _)| !is_flag(word) && !name.is_empty())
}

#[rustfmt::skip]
fn builder_shape(name: &str) -> Shape {
    match base_name(name) {
        "gradle" | "gradlew" => Shape {
            letters: "bcgIpxPD",
            longs: &["--build-file", "--console", "--exclude-task", "--gradle-user-home", "--include-build",
                "--init-script", "--max-workers", "--project-cache-dir", "--project-dir", "--tests", "--warning-mode"],
        },
        "mvn" | "mvnw" => Shape {
            letters: "bDfglPsTr",
            longs: &["--activate-profiles", "--define", "--file", "--projects", "--settings", "--threads", "-pl", "-rf"],
        },
        "nx" | "turbo" => Shape {
            letters: "tpcF",
            longs: &["--base", "--concurrency", "--configuration", "--cwd", "--exclude", "--filter", "--head",
                "--parallel", "--project", "--projects", "--target", "--targets", "--team", "--token"],
        },
        "cmake" => Shape {
            letters: "BDGSTAjt",
            longs: &["--build", "--config", "--install", "--parallel", "--preset", "--target", "--prefix"],
        },
        "ninja" => Shape { letters: "Cfjkld", longs: &[] },
        "meson" => Shape { letters: "CDj", longs: &["--destdir", "--prefix", "--buildtype"] },
        "just" => Shape { letters: "fd", longs: &["--justfile", "--working-directory", "--shell", "--dotenv-path"] },
        "nox" | "tox" => Shape { letters: "efskpc", longs: &["--session", "--sessions", "--keywords", "--noxfile"] },
        "bazel" | "bazelisk" => Shape { letters: "cj", longs: &["--config", "--test_filter"] },
        _ => Shape {
            letters: "CfIjlodtW",
            longs: &["--directory", "--dir", "--file", "--include-dir", "--jobs", "--makefile", "--taskfile",
                "--rakefile"],
        },
    }
}
