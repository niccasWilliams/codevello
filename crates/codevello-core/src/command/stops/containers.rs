//! Containers: what is sent to a registry, what is run in them, and what they see of this
//! machine.

use super::line::{Feed, Known, Word};
use super::options::{before_dashes, front, is_flag, operands, plain_name, texts, values, Shape};
use super::{publish, stop, Outcome, Place, Spot, State};

pub(super) const CONTAINERS: &[&str] = &[
    "buildah",
    "crane",
    "docker",
    "docker-compose",
    "nerdctl",
    "podman",
    "podman-compose",
    "skopeo",
];

/// Options in front of the command.
const OWN: Shape = Shape {
    letters: "cHlfp",
    longs: &[
        "--config",
        "--context",
        "--host",
        "--log-level",
        "--tlscacert",
        "--tlscert",
        "--tlskey",
        "--file",
        "--project-name",
        "--project-directory",
        "--profile",
        "--env-file",
        "--namespace",
        "--url",
        "--connection",
        "--ansi",
        "--parallel",
        "--progress",
    ],
};
/// Options of `run`, `create` and `exec` that take a value.
#[rustfmt::skip]
const RUN: Shape = Shape {
    letters: "acehlmpuvw",
    longs: &[
        "--add-host", "--annotation", "--arch", "--attach", "--blkio-weight", "--cap-add", "--cap-drop",
        "--cgroup-parent", "--cgroupns", "--cidfile", "--cpu-period", "--cpu-quota", "--cpu-shares", "--cpus",
        "--cpuset-cpus", "--cpuset-mems", "--detach-keys", "--device", "--device-cgroup-rule", "--dns",
        "--dns-option", "--dns-search", "--domainname", "--entrypoint", "--env", "--env-file", "--expose", "--gpus",
        "--group-add", "--health-cmd", "--health-interval", "--health-retries", "--health-start-period",
        "--health-timeout", "--hostname", "--index", "--ip", "--ip6", "--ipc", "--isolation", "--kernel-memory",
        "--label", "--label-file", "--link", "--link-local-ip", "--log-driver", "--log-opt", "--mac-address",
        "--memory", "--memory-reservation", "--memory-swap", "--memory-swappiness", "--mount", "--name",
        "--network", "--net", "--network-alias", "--oom-score-adj", "--os", "--pid", "--pids-limit", "--platform",
        "--publish", "--pull", "--requirepass", "--restart", "--runtime", "--security-opt", "--shm-size",
        "--stop-signal", "--stop-timeout", "--storage-opt", "--sysctl", "--tmpfs", "--ulimit", "--user", "--userns",
        "--uts", "--variant", "--volume", "--volume-driver", "--volumes-from", "--workdir",
    ],
};
/// Those that stand alone.
#[rustfmt::skip]
const ALONE: &[&str] = &[
    "--build", "--detach", "--help", "--init", "--interactive", "--no-TTY", "--no-deps", "--no-healthcheck",
    "--oom-kill-disable", "--privileged", "--publish-all", "--quiet", "--quiet-build", "--quiet-pull",
    "--read-only", "--remove-orphans", "--replace", "--rm", "--rmi", "--service-ports", "--sig-proxy", "--tty",
    "--use-aliases", "--all", "--disable-content-trust",
];
/// Commands that only look, also at the containers of another machine.
#[rustfmt::skip]
const LOOKS: &[&str] = &[
    "", "config", "df", "diff", "digest", "events", "help", "history", "images", "info", "inspect", "list",
    "list-tags", "logs", "ls", "manifest", "port", "ps", "search", "stats", "tags", "top", "version",
];
/// Words behind which the command stands.
#[rustfmt::skip]
const GROUPS: &[&str] = &[
    "builder", "buildx", "compose", "config", "container", "context", "image", "manifest", "machine", "network",
    "node", "plugin", "pod", "scout", "secret", "service", "stack", "swarm", "system", "trust", "volume",
];

impl State<'_> {
    pub(super) fn container(
        &mut self,
        name: &str,
        arguments: &[Word],
        input: Option<&Feed>,
    ) -> Outcome {
        let takes = |option: &str| takes_value(OWN, option);
        let (own, at) = front(arguments, &takes);
        let mut rest = &arguments[at..];
        let mut group = if name.ends_with("compose") {
            "compose"
        } else {
            ""
        };
        let hosts = own.values(if group.is_empty() {
            &["--context", "-c", "--host", "-H", "--url", "--connection"]
        } else {
            &["--context", "--host", "-H"]
        });
        let is_here = |word: &Word| {
            word.is_exact()
                && (word.text.starts_with("unix://")
                    || matches!(word.text.as_str(), "default" | "desktop-linux" | "rootless"))
        };
        let away = self.other_docker || self.place == Place::Away || !hosts.iter().all(is_here);
        if let Some(word) = rest
            .first()
            .filter(|word| GROUPS.contains(&word.text.as_str()))
        {
            // `docker config ls`, but `docker compose config`.
            if group.is_empty() {
                group = word.text.as_str();
                rest = &rest[1..];
            }
        }
        if group == "compose" {
            rest = &rest[front(rest, &takes).1..];
        }
        if rest.first().is_some_and(|word| !word.is_exact()) {
            return stop(format!(
                "it cannot be told in advance what `{name}` is to do"
            ));
        }
        let verb = rest
            .first()
            .map(|word| word.text.as_str())
            .unwrap_or_default();
        let behind = rest.get(1..).unwrap_or_default();
        let is_rename = group == "context" && matches!(verb, "ls" | "inspect" | "show");
        if away && !LOOKS.contains(&verb) && !is_flag_only(verb) && !is_rename {
            return stop(format!("`{name} {verb}` may change another machine"));
        }
        self.sends_image(name, group, verb, behind)?;
        self.deletes_data(name, group, verb, behind)?;
        match verb {
            "run" | "exec" | "create" if matches!(group, "" | "container" | "compose") => {
                self.runs_in(name, (group, verb), behind, input)
            }
            "cp" => {
                let target = operands(behind).last().copied().cloned();
                match target.filter(|word| !word.text.contains(':')) {
                    Some(target) => self.receives(&target, name),
                    None => Ok(()),
                }
            }
            "build" | "bake" | "buildx" => {
                for output in values(behind, "--output", "-o") {
                    let parts = output.text.split(',');
                    let folder = parts.clone().find_map(|part| part.strip_prefix("dest="));
                    let plain = (!output.text.contains('=')).then_some(output.text.as_str());
                    if let Some(folder) = folder.or(plain) {
                        self.puts(&output.with(folder), name)?;
                    }
                }
                self.runs_unseen = true;
                Ok(())
            }
            "up" | "start" | "restart" => {
                self.runs_unseen = true;
                Ok(())
            }
            _ => Ok(()),
        }
    }

    #[allow(
        clippy::unused_self,
        reason = "reads like its neighbours, which need the state"
    )]
    fn sends_image(&self, name: &str, group: &str, verb: &str, behind: &[Word]) -> Outcome {
        let texts = texts(before_dashes(behind));
        let sends = match (name, group) {
            ("skopeo" | "crane", _) => {
                !LOOKS.contains(&verb) && !matches!(verb, "login" | "logout" | "export" | "pull")
            }
            (_, "stack" | "swarm" | "service" | "secret" | "config" | "node") => {
                !LOOKS.contains(&verb)
            }
            (_, "trust") => verb != "inspect",
            (_, "plugin") => !LOOKS.contains(&verb),
            (_, "context") => !matches!(verb, "ls" | "list" | "inspect" | "show" | ""),
            (_, "buildx") if verb == "imagetools" => !texts.starts_with(&["inspect"]),
            _ => matches!(verb, "push" | "deploy" | "publish"),
        };
        // Behind the name of an image, `--push` belongs to what runs in it.
        let runs = matches!(verb, "run" | "exec" | "create");
        let registry = texts.iter().any(|text| {
            text.contains("type=registry")
                || text.contains("push=true")
                || (!runs && matches!(*text, "--push" | "--push=true"))
        });
        if sends || (registry && !runs) {
            let what = [name, group, verb].join(" ").replace("  ", " ");
            return stop(format!("`{what}` changes a registry or another machine"));
        }
        Ok(())
    }

    #[allow(
        clippy::unused_self,
        reason = "reads like its neighbours, which need the state"
    )]
    fn deletes_data(&self, name: &str, group: &str, verb: &str, behind: &[Word]) -> Outcome {
        let texts = texts(behind);
        let has = |letter: char, long: &str| {
            texts.iter().any(|text| {
                *text == long
                    || (text.starts_with('-') && !text.starts_with("--") && text.contains(letter))
            })
        };
        let deletes = match (group, verb) {
            // An image without a name is a leftover, and so is what a build kept.
            ("image" | "builder" | "buildx", "prune") => has('a', "--all"),
            ("volume", "rm" | "remove") | ("system", "reset") | ("machine", "rm" | "reset") => true,
            (_, "prune") => group != "network",
            ("compose", "down" | "rm") | ("" | "container", "rm") => has('v', "--volumes"),
            _ => false,
        };
        if deletes {
            return stop(format!(
                "`{name} {verb}` deletes data that nothing brings back"
            ));
        }
        Ok(())
    }

    /// `docker run` and its relatives: the options, then the image, then the command.
    /// What comes in is for that command.
    fn runs_in(
        &mut self,
        name: &str,
        (group, verb): (&str, &str),
        words: &[Word],
        input: Option<&Feed>,
    ) -> Outcome {
        let takes = |option: &str| takes_value(RUN, option);
        let (given, at) = front(words, &takes);
        for word in words[..at]
            .iter()
            .filter(|word| word.text.starts_with("--"))
        {
            let option = word.text.split('=').next().unwrap_or_default();
            if !RUN.longs.contains(&option) && !ALONE.contains(&option) && option != "--" {
                return stop(format!(
                    "`{name}` is given `{option}`, which nobody checked"
                ));
            }
        }
        self.gives_rights(name, &given)?;
        let mut place = if verb == "exec" {
            Place::Shared
        } else {
            Place::Alone
        };
        if given.has(&["--volumes-from"]) || name.ends_with("compose") {
            place = Place::Shared;
        }
        for mount in given.values(&["--volume", "-v", "--mount"]) {
            if self.mounts(name, &mount)? {
                place = Place::Shared;
            }
        }
        let Some((image, command)) = words[at..].split_first() else {
            return Ok(());
        };
        let entry = given.values(&["--entrypoint"]);
        if group == "compose" && verb == "run" {
            // The name of a service often says what it is there for.
            publish::telling(&image.text)?;
        }
        if let (Some(Feed::Text(text)), []) = (input, command) {
            // What the image makes of it, nobody can say.
            super::scan::scan(text).map_or(Ok(()), stop)?;
        }
        let input = input.cloned();
        self.elsewhere(place, |state| {
            (state.here, state.been) = (None, None);
            if let Some(entry) = entry.first() {
                let mut whole = vec![entry.clone()];
                whole.extend_from_slice(command);
                return state.program(&whole, input);
            }
            if image.known == Known::OneOf {
                // `"node:$v"` in a loop: each of these words is the image once.
                let more = command.iter().take_while(|word| word.known == Known::OneOf);
                return state.program(&command[more.count()..], input);
            }
            if !image.is_exact() {
                return state.program(command, input);
            }
            // The image of a tool runs that tool with the words behind it.
            let tool = image.text.split('@').next().unwrap_or_default();
            let tool = tool.rsplit('/').next().unwrap_or_default();
            let tool = plain_name(tool.split(':').next().unwrap_or_default());
            let tool = tool.trim_end_matches("-cli");
            if verb != "exec" && (publish::is_known(tool) || tool == "git") {
                let mut whole = vec![Word::plain(tool)];
                whole.extend_from_slice(command);
                state.program(&whole, input.clone())?;
                if !super::programs::is_judged(
                    &command
                        .first()
                        .map(|word| plain_name(&word.text))
                        .unwrap_or_default(),
                ) {
                    return Ok(Feed::Unknown);
                }
            }
            state.program(command, input)
        })
        .map(drop)
    }

    #[allow(
        clippy::unused_self,
        reason = "reads like its neighbours, which need the state"
    )]
    fn gives_rights(&self, name: &str, given: &super::options::Read) -> Outcome {
        let strong = |word: &Word| {
            let right = word.text.to_uppercase();
            let right = right.trim_start_matches("CAP_");
            !matches!(
                right,
                "NET_ADMIN"
                    | "NET_RAW"
                    | "NET_BIND_SERVICE"
                    | "SYS_PTRACE"
                    | "SYS_NICE"
                    | "CHOWN"
                    | "SYS_TIME"
                    | "IPC_LOCK"
                    | "SYS_RESOURCE"
                    | "SETUID"
                    | "SETGID"
                    | "KILL"
                    | "FOWNER"
                    | "DAC_OVERRIDE"
            ) || !word.is_exact()
        };
        let device = |word: &Word| {
            let known = [
                "/dev/dri",
                "/dev/kvm",
                "/dev/nvidia",
                "/dev/snd",
                "/dev/video",
                "/dev/tty",
                "/dev/fuse",
            ];
            !known.iter().any(|known| word.text.starts_with(known))
        };
        let host = |word: &Word| word.text == "host";
        let rights = given.has(&["--privileged"])
            || given.values(&["--cap-add"]).iter().any(strong)
            || given.values(&["--device"]).iter().any(device)
            || given
                .values(&["--pid", "--userns", "--ipc"])
                .iter()
                .any(host);
        if rights {
            return stop(format!(
                "`{name}` gives a container rights over this machine"
            ));
        }
        Ok(())
    }

    /// Whether the container may write to files of the project through a mount. Stops for one
    /// that shows it more.
    fn mounts(&self, name: &str, mount: &Word) -> Result<bool, super::Halt> {
        if mount.known != Known::Exactly {
            return stop(format!(
                "it cannot be told in advance what `{name}` is given"
            ));
        }
        let parts = mount.text.split(',');
        let named = parts.clone().find_map(|part| {
            part.strip_prefix("source=")
                .or_else(|| part.strip_prefix("src="))
        });
        let is_list = mount.text.contains("type=") || named.is_some();
        // `C:\x:/y` begins with a drive.
        let drive = mount.text.as_bytes().get(1) == Some(&b':') && mount.text.contains('\\');
        let short = if drive {
            mount
                .text
                .match_indices(':')
                .nth(1)
                .map_or(mount.text.as_str(), |(at, _)| &mount.text[..at])
        } else {
            mount.text.split(':').next().unwrap_or_default()
        };
        let source = named.unwrap_or(if is_list { "" } else { short });
        let bare = !is_list && !mount.text[source.len()..].starts_with(':');
        if source.is_empty() || bare {
            // A folder of the container alone.
            return Ok(false);
        }
        if source.ends_with("docker.sock") || source.ends_with("podman.sock") {
            return stop(format!(
                "`{name}` gives a container rights over this machine"
            ));
        }
        let home = directories::BaseDirs::new();
        let holds_home = self
            .absolute(self.policy.workspace_root(), source)
            .is_some_and(|path| home.is_some_and(|home| home.home_dir().starts_with(path)));
        if holds_home {
            return stop(format!("`{name}` shows a container the home directory"));
        }
        let read_only = parts
            .clone()
            .any(|part| matches!(part, "readonly" | "ro" | "readonly=true"))
            || mount.text.ends_with(":ro");
        let is_folder = source.starts_with(['/', '~', '.']) || source.contains(['/', '\\']);
        if !is_folder {
            // The name of a volume, whose data would be lost just the same.
            return Ok(!read_only);
        }
        self.protected(&mount.with(source))?;
        // What tools keep for the next time is filled again when it is gone.
        let caches = [
            "~/.cache",
            "~/.cargo/registry",
            "~/.gradle/caches",
            "~/.ivy2/cache",
            "~/.m2",
            "~/.npm",
            "~/.nuget/packages",
            "~/go/pkg/mod",
        ];
        let is_cache =
            caches.contains(&source.trim_end_matches('/').replace("$HOME", "~").as_str());
        let free = matches!(self.spot(source, true), Spot::Free) || self.holds_free(source);
        if !free && !read_only && !is_cache {
            return stop(format!("`{name}` is given `{source}`, outside the project"));
        }
        Ok(free && !read_only)
    }
}

fn is_flag_only(verb: &str) -> bool {
    is_flag(&Word::plain(verb))
}

fn takes_value(shape: Shape, option: &str) -> bool {
    shape.longs.contains(&option)
        || option
            .strip_prefix('-')
            .is_some_and(|letter| letter.len() == 1 && shape.letters.contains(letter))
}
