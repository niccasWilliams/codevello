//! Programs that write, move or delete files.

use super::line::{Feed, Known, Word};
use super::options::{base_name, is_flag, operands, plain_name, read, values, Shape};
use super::programs::is_judged;
use super::{stop, Halt, Outcome, Spot, State};
use crate::command::Syntax;

pub(super) const REMOVERS: &[&str] = &[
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
    "split",
];

/// Cmdlets that write to the files they are given.
pub(super) const WRITERS: &[&str] = &[
    "ac",
    "add-content",
    "copy-item",
    "cpi",
    "export-csv",
    "new-item",
    "ni",
    "out-file",
    "sc",
    "set-content",
    "tee-object",
];

/// Programs that pack one file each and put the result beside it.
const PACKERS: &[&str] = &["bunzip2", "bzip2", "gunzip", "gzip", "unxz", "xz", "zstd"];

const COPY: Shape = Shape {
    letters: "St",
    longs: &["--suffix", "--target-directory"],
};
#[rustfmt::skip]
const INSTALL: Shape = Shape {
    letters: "gmoStfBlM",
    longs: &["--mode", "--owner", "--group", "--suffix", "--target-directory"],
};
#[rustfmt::skip]
const CURL: Shape = Shape {
    letters: "AbcCdDeEFhHKmoPQrtTuUwxXyYz",
    longs: &[
        "--aws-sigv4", "--cacert", "--capath", "--cert", "--cert-type", "--ciphers", "--config", "--connect-timeout",
        "--connect-to", "--continue-at", "--cookie", "--cookie-jar", "--data", "--data-ascii", "--data-binary",
        "--data-raw", "--data-urlencode", "--dump-header", "--etag-compare", "--etag-save", "--expand-data", "--form",
        "--form-string", "--header", "--interface", "--json", "--keepalive-time", "--key", "--limit-rate",
        "--max-filesize", "--max-redirs", "--max-time", "--netrc-file", "--noproxy", "--oauth2-bearer", "--output",
        "--output-dir", "--parallel-max", "--pass", "--proxy", "--proxy-header", "--proxy-user", "--range", "--rate",
        "--referer", "--request", "--resolve", "--retry", "--retry-delay", "--retry-max-time", "--socks5",
        "--speed-limit", "--speed-time", "--stderr", "--tls-max", "--trace", "--trace-ascii", "--unix-socket",
        "--upload-file", "--url", "--user", "--user-agent", "--variable", "--write-out",
    ],
};
#[rustfmt::skip]
const WGET: Shape = Shape {
    letters: "aoOePitTwQUlADRIXB",
    longs: &[
        "--append-output", "--base", "--body-data", "--body-file", "--directory-prefix", "--execute", "--header",
        "--input-file", "--level", "--limit-rate", "--load-cookies", "--method", "--output-document",
        "--output-file", "--password", "--post-data", "--post-file", "--quota", "--referer", "--save-cookies",
        "--timeout", "--tries", "--user", "--user-agent", "--wait", "--domains", "--accept", "--reject",
    ],
};
#[rustfmt::skip]
const TAR: Shape = Shape {
    letters: "fbCTXgIKNVHLF",
    longs: &[
        "--blocking-factor", "--directory", "--exclude", "--exclude-from", "--file", "--files-from", "--format",
        "--group", "--label", "--listed-incremental", "--mode", "--mtime", "--newer", "--owner",
        "--strip-components", "--tape-length", "--to-command", "--transform", "--use-compress-program", "--xform",
        "--checkpoint-action", "--index-file",
    ],
};
#[rustfmt::skip]
const RSYNC: Shape = Shape {
    letters: "efBTM",
    longs: &[
        "--backup-dir", "--block-size", "--bwlimit", "--chmod", "--chown", "--compare-dest", "--copy-dest",
        "--exclude", "--exclude-from", "--files-from", "--filter", "--include", "--include-from", "--link-dest",
        "--log-file", "--log-file-format", "--max-delete", "--max-size", "--min-size", "--partial-dir",
        "--password-file", "--port", "--remote-option", "--rsh", "--rsync-path", "--suffix", "--temp-dir",
        "--timeout", "--write-batch",
    ],
};
const SCP: Shape = Shape {
    letters: "cDFiJloPSX",
    longs: &[],
};
/// Compilers and others whose output is named by an option, wherever it lies.
#[rustfmt::skip]
const COMPILERS: &[&str] = &[
    "c++", "cc", "clang", "clang++", "g++", "gcc", "go", "ld", "rustc", "swiftc", "zig", "nasm", "javac", "protoc",
    "tectonic", "pandoc", "esbuild", "dot", "mmdc", "genhtml",
];

impl State<'_> {
    /// Judges a program that puts files somewhere. Says whether it is one.
    pub(super) fn moves_files(&mut self, name: &str, arguments: &[Word]) -> Result<bool, Halt> {
        match name {
            "cp" | "install" | "ditto" | "copy" | "copy-item" | "cpi" | "xcopy" | "robocopy"
            | "ln" | "mklink" | "rsync" | "scp" | "sftp" | "sc" | "set-content" | "add-content"
            | "ac" | "out-file" | "new-item" | "ni" | "dd" | "tar" | "bsdtar" | "gtar"
            | "unzip" | "7z" | "7za" | "7zz" | "patch" | "set-item" | "si" => {
                self.puts_files(name, arguments)?;
            }
            "zip" => self.zips(arguments)?,
            "curl" | "curlie" => self.curls(name, arguments)?,
            "wget" | "wget2" => self.wgets(name, arguments)?,
            "aria2c" => {
                for folder in values(arguments, "--dir", "-d") {
                    self.receives(&folder, name)?;
                }
                self.lands_here(name)?;
            }
            "openssl" => {
                for option in ["-out", "-keyout", "-writerand"] {
                    for file in values(arguments, option, "") {
                        self.puts(&file, name)?;
                    }
                }
            }
            "pg_dump" | "pg_dumpall" => {
                for file in values(arguments, "--file", "-f") {
                    self.puts(&file, name)?;
                }
            }
            "mysqldump" => {
                for file in values(arguments, "--result-file", "-r") {
                    self.puts(&file, name)?;
                }
            }
            "ffmpeg" | "magick" | "convert" => {
                if let Some(file) = arguments.last().filter(|word| !is_flag(word)) {
                    self.puts(file, name)?;
                }
            }
            "xcrun" => {
                let sends =
                    |word: &Word| word.text.starts_with("--upload") || word.text == "altool";
                if arguments.iter().any(sends) {
                    return stop("`xcrun` sends an app to the store");
                }
            }
            "start-transcript" => return self.puts_files("out-file", arguments).map(|()| true),
            _ if name.starts_with("export-") || name == "epcsv" => {
                return self.puts_files("out-file", arguments).map(|()| true);
            }
            "expand-archive" | "compress-archive" | "start-bitstransfer" => {
                let at = 1;
                let named = arguments
                    .iter()
                    .any(|word| word.text.to_lowercase().starts_with("-dest"));
                let options = arguments
                    .iter()
                    .any(|word| word.text.to_lowercase().starts_with("-path"));
                let target = operands(arguments)
                    .get(at)
                    .copied()
                    .filter(|_| !named && !options);
                target.map_or(Ok(()), |target| self.receives(target, name))?;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// Stops if files put into the current folder would lie outside the project.
    fn lands_here(&self, name: &str) -> Outcome {
        self.receives(&Word::plain("."), name)
    }

    fn curls(&mut self, name: &str, arguments: &[Word]) -> Outcome {
        let given = read(arguments, CURL);
        if given.has(&["-T", "--upload-file"]) {
            return stop("`curl` sends a file to another machine");
        }
        let folders = given.values(&["--output-dir"]);
        for folder in &folders {
            self.receives(folder, name)?;
        }
        let named = [
            "-o",
            "--output",
            "-c",
            "--cookie-jar",
            "-D",
            "--dump-header",
            "--etag-save",
            "--stderr",
            "--trace",
            "--trace-ascii",
        ];
        for file in given.values(&named) {
            self.puts(&file, name)?;
        }
        for file in given.values(&["-o", "--output"]) {
            self.fetched.insert(base_name(&file.text).to_owned());
        }
        self.names_after_address(&given.operands);
        // It names the file after the address.
        if given.has(&["-O", "--remote-name", "--remote-name-all"]) && folders.is_empty() {
            self.lands_here(name)?;
        }
        Ok(())
    }

    fn wgets(&mut self, name: &str, arguments: &[Word]) -> Outcome {
        let given = read(arguments, WGET);
        if given.has(&["--post-file", "--body-file"]) {
            return stop(format!("`{name}` sends a file to another machine"));
        }
        for folder in given.values(&["-P", "--directory-prefix"]) {
            self.receives(&folder, name)?;
        }
        let files = given.values(&["-O", "--output-document"]);
        let logs = given.values(&[
            "-o",
            "--output-file",
            "-a",
            "--append-output",
            "--save-cookies",
        ]);
        for file in files.iter().chain(&logs) {
            self.puts(file, name)?;
        }
        for file in &files {
            self.fetched.insert(base_name(&file.text).to_owned());
        }
        self.names_after_address(&given.operands);
        let elsewhere = given.has(&["-P", "--directory-prefix", "--spider"]) || !files.is_empty();
        if elsewhere {
            Ok(())
        } else {
            self.lands_here(name)
        }
    }

    fn names_after_address(&mut self, addresses: &[Word]) {
        for address in addresses {
            let path = address.text.split(['?', '#']).next().unwrap_or_default();
            let name = base_name(path);
            if path.matches('/').count() > 2 && !name.is_empty() {
                self.fetched.insert(name.to_owned());
            }
        }
    }

    fn zips(&mut self, arguments: &[Word]) -> Outcome {
        let shape = Shape {
            letters: "bntxiO",
            longs: &["--temp-path", "--output-file"],
        };
        let given = read(arguments, shape);
        for file in given.values(&["-O", "--output-file"]) {
            self.puts(&file, "zip")?;
        }
        let Some((archive, files)) = given.operands.split_first() else {
            return Ok(());
        };
        self.puts(archive, "zip")?;
        if given.has(&["-m", "--move"]) {
            files
                .iter()
                .try_for_each(|file| self.stays(file, "zip -m", false))?;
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
                "-outfile" | "-destinationpath" | "-outputpath" | "-destination"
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
                let always = COMPILERS.contains(&name) || name == "sort";
                if (path || always) && !text.contains("://") {
                    self.puts(&value, name)?;
                }
            }
        }
        Ok(())
    }

    /// Whether a cmdlet takes the files it changes from what comes in, and nobody knows those.
    pub(super) fn lacks_files(&self, name: &str, arguments: &[Word], input: Option<&Feed>) -> bool {
        let takes = matches!(
            name,
            "set-content" | "sc" | "add-content" | "ac" | "set-item" | "si"
        );
        let unknown = !matches!(input, None | Some(Feed::Listed | Feed::Text(_)));
        self.syntax == Syntax::PowerShell
            && takes
            && unknown
            && operands(&without_manners(arguments)).is_empty()
    }

    /// Programs every operand of which is deleted, moved, overwritten or gets other permissions.
    pub(super) fn changes_files(
        &mut self,
        name: &str,
        arguments: &[Word],
        input: Option<&Feed>,
    ) -> Outcome {
        let windows = self.syntax == Syntax::PowerShell;
        // `del /q`, `icacls x /grant me:F` and `attrib +r`.
        let switch = |word: &Word| match name {
            "icacls" | "takeown" | "attrib" => word.text.starts_with(['/', '+']),
            "del" | "erase" | "rd" | "rmdir" => {
                windows && word.text.starts_with('/') && word.text.len() == 2
            }
            _ => false,
        };
        let own = if windows {
            without_manners(arguments)
        } else {
            arguments.to_vec()
        };
        let files: Vec<&Word> = operands(&own)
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
        // These print to the terminal, or only look.
        let shows = |word: &&Word| {
            let text = word.text.as_str();
            matches!(text, "--stdout" | "--list" | "--test")
                || (!text.starts_with("--") && text.contains(['c', 'l', 't']))
        };
        if PACKERS.contains(&name) && arguments.iter().filter(|w| is_flag(w)).any(|w| shows(&w)) {
            return Ok(());
        }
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
        if name == "mv" {
            for folder in read(arguments, COPY).values(&["--target-directory", "-t"]) {
                self.receives(&folder, name)?;
            }
        }
        // Behind a pipe, the only name is where the files go.
        let fed = files.is_empty() || (moves && files.len() == 1);
        if fed && !matches!(input, None | Some(Feed::Listed)) && windows {
            return stop(format!(
                "it cannot be told in advance what `{name}` acts on"
            ));
        }
        Ok(())
    }

    /// Programs that put files somewhere.
    pub(super) fn puts_files(&mut self, name: &str, arguments: &[Word]) -> Outcome {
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
                    && !matches!(self.spot(&word.text, false), Spot::Free)
            });
            if let Some(source) = source {
                return stop(format!("`{}` gets another name", source.text));
            }
            if files[0].known == Known::No && name != "new-item" {
                self.runs_unseen = true;
            }
        }
        match name {
            "tar" | "bsdtar" | "gtar" => self.tars(name, arguments),
            "unzip" | "7z" | "7za" | "7zz" => self.unzips(name, arguments, &files),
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
            "sc" | "set-content" | "add-content" | "ac" | "out-file" | "new-item" | "ni"
            | "set-item" | "si" => self.sets_content(name, arguments),
            "ln" | "mklink" => self.links(name, arguments),
            "sftp" if arguments.iter().any(|word| word.text.starts_with("-b")) => {
                stop("`sftp` is given commands that may change another machine")
            }
            "rsync" | "scp" | "sftp" => self.sends(name, arguments),
            "cp" | "install" if self.syntax == Syntax::Posix => {
                let given = read(arguments, if name == "cp" { COPY } else { INSTALL });
                let named = given.values(&["--target-directory", "-t"]);
                let makes = name == "install" && given.has(&["-d", "--directory"]);
                let last = match given.operands.as_slice() {
                    _ if !named.is_empty() => &[][..],
                    all if makes => all,
                    [_, .., last] => std::slice::from_ref(last),
                    _ => &[],
                };
                named
                    .iter()
                    .chain(last)
                    .try_for_each(|target| self.receives(target, name))
            }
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

    fn unzips(&mut self, name: &str, arguments: &[Word], files: &[&Word]) -> Outcome {
        match name {
            "unzip" => {
                let given = read(
                    arguments,
                    Shape {
                        letters: "dxP",
                        longs: &[],
                    },
                );
                if given.has(&["-l", "-t", "-p", "-Z", "-v", "-z"]) {
                    return Ok(());
                }
                let folders = given.values(&["-d"]);
                if folders.is_empty() {
                    self.lands_here(name)?;
                }
                folders
                    .iter()
                    .try_for_each(|folder| self.receives(folder, name))
            }
            _ => match files {
                [verb, archive, ..] if matches!(verb.text.as_str(), "a" | "d" | "u" | "rn") => {
                    self.puts(archive, name)
                }
                [verb, ..] if matches!(verb.text.as_str(), "x" | "e") => {
                    let folders = values(arguments, "", "-o");
                    if folders.is_empty() {
                        self.lands_here(name)?;
                    }
                    folders
                        .iter()
                        .try_for_each(|folder| self.receives(folder, name))
                }
                _ => Ok(()),
            },
        }
    }

    /// Archives, which put files where an option says.
    fn tars(&mut self, name: &str, arguments: &[Word]) -> Outcome {
        let given = read(&dashed(arguments), TAR);
        let has = |names: &[&str]| given.has(names);
        if has(&[
            "-P",
            "--absolute-names",
            "--remove-files",
            "--to-command",
            "--checkpoint-action",
        ]) {
            return stop(format!("`{name}` is told to do more than pack or unpack"));
        }
        for program in given.values(&["-I", "--use-compress-program"]) {
            self.text_as_code(&[program], Syntax::Posix)?;
        }
        if has(&[
            "-c", "-r", "-u", "-A", "--create", "--append", "--update", "--delete",
        ]) {
            for file in given.values(&["-f", "--file"]) {
                self.puts(&file, name)?;
            }
        }
        if has(&["-x", "--extract", "--get"]) && !has(&["-O", "--to-stdout"]) {
            let folders = given.values(&["-C", "--directory"]);
            if folders.is_empty() {
                self.lands_here(name)?;
            }
            for folder in &folders {
                self.receives(folder, name)?;
            }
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
            match named.first() {
                Some(file) if file.is_exact() => self.written.push(super::Written {
                    file: file.text.replace('\\', "/"),
                    text: text.text.clone(),
                    whole: false,
                }),
                _ => self.texts.push(text.text.clone()),
            }
        }
        named.iter().try_for_each(|file| self.receives(file, name))
    }

    /// A link that leads out makes every later path doubtful.
    fn links(&mut self, name: &str, arguments: &[Word]) -> Outcome {
        let files = operands(arguments);
        let target = files.first();
        let leads_out = target.is_some_and(|word| {
            word.known == Known::No || !matches!(self.spot(&word.text, true), Spot::Free)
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
        let given = read(arguments, if name == "rsync" { RSYNC } else { SCP });
        let files: Vec<&Word> = given.operands.iter().collect();
        for program in given.values(&["--rsh", "-e", "--rsync-path"]) {
            self.text_as_code(&[program], Syntax::Posix)?;
        }
        for file in given.values(&["--log-file", "--backup-dir", "--write-batch", "--temp-dir"]) {
            self.puts(&file, name)?;
        }
        if given.has(&["--remove-source-files"]) {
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
    pub(super) fn started(&mut self, arguments: &[Word]) -> Outcome {
        let known = arguments
            .iter()
            .any(|word| is_judged(&plain_name(&word.text)));
        if known && arguments.iter().any(|word| word.known != Known::Exactly) {
            return stop("it cannot be told in advance what `Start-Process` runs");
        }
        if arguments
            .iter()
            .any(|word| word.text.to_lowercase().ends_with(".msi"))
        {
            return stop("`Start-Process` installs a program");
        }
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
}

/// The arguments of a cmdlet without the options that name no file, and their values.
fn without_manners(arguments: &[Word]) -> Vec<Word> {
    let manners = [
        "-erroraction",
        "-errorvariable",
        "-warningaction",
        "-exclude",
        "-include",
        "-filter",
        "-newname",
        "-value",
        "-encoding",
        "-stream",
        "-credential",
        "-informationaction",
    ];
    let mut kept = Vec::new();
    let mut words = arguments.iter();
    while let Some(word) = words.next() {
        let option = word.text.to_lowercase();
        let is_manner = matches!(option.as_str(), "-ea" | "-ev" | "-wa")
            || (option.len() > 3 && manners.iter().any(|name| name.starts_with(&option)));
        if is_manner {
            words.next();
        } else {
            kept.push(word.clone());
        }
    }
    kept
}

/// `tar czf x.tgz src` in the form with dashes: each letter that takes a value takes the next
/// word, in their order.
fn dashed(arguments: &[Word]) -> Vec<Word> {
    let Some((first, rest)) = arguments.split_first() else {
        return Vec::new();
    };
    if is_flag(first) {
        return arguments.to_vec();
    }
    let mut rest = rest.iter();
    let mut words = Vec::new();
    for letter in first.text.chars() {
        words.push(Word::plain(&format!("-{letter}")));
        if TAR.letters.contains(letter) {
            words.extend(rest.next().cloned());
        }
    }
    words.extend(rest.cloned());
    words
}
