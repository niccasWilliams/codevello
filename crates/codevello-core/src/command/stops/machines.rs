//! Tools that change the system itself: its rights, services, software, disks and settings.

use super::line::Word;
use super::options::{is_flag, operands};
use super::{publish, stop, Outcome};
use crate::brand::DEFAULT_APP_ID;

/// Tools that do the same kind of thing, with what each of them may do unasked: the commands
/// that only look, and the options that do. A `*` at the end takes any ending. An empty command
/// stands for the tool alone.
struct Tool {
    names: &'static [&'static str],
    changes: &'static str,
    looks: &'static [&'static str],
}

const ADMINISTRATOR: &str = "runs with the rights of an administrator";
const SYSTEM: &str = "changes the system";
const SERVICES: &str = "changes services of the system";
const SOFTWARE: &str = "changes the software of the system";
const DISKS: &str = "changes disks";

#[rustfmt::skip]
const TOOLS: &[Tool] = &[
    Tool { names: &["sudo", "su", "doas", "pkexec", "runas", "run0", "gsudo", "sudoedit", "visudo", "nsenter",
        "chroot"], changes: ADMINISTRATOR, looks: &[] },
    Tool { names: &["useradd", "userdel", "usermod", "groupadd", "groupdel", "adduser", "deluser", "chpasswd",
        "gpasswd", "vipw", "modprobe", "insmod", "rmmod", "setcap", "setenforce", "regedit", "telinit", "init",
        "shutdown", "reboot", "poweroff", "halt", "setx", "enable-psremoting", "set-itemproperty",
        "new-itemproperty", "remove-itemproperty", "clear-itemproperty", "rename-itemproperty", "sp", "rp",
        "set-executionpolicy", "regsvr32", "enable-windowsoptionalfeature", "install-windowsfeature",
        "ip6tables", "iptables", "nft", "clear-recyclebin", "dseditgroup", "sysadminctl", "add-type", "gpupdate",
        "import-certificate", "import-pfxcertificate",
        "iisreset", "logoff", "mshta", "powercfg", "psexec", "rundll32", "set-date", "sfc", "winrs"],
        changes: SYSTEM, looks: &[] },
    Tool { names: &["passwd"], changes: SYSTEM, looks: &["-S", "--status"] },
    Tool { names: &["chsh"], changes: SYSTEM, looks: &["-l", "--list-shells"] },
    Tool { names: &["ufw"], changes: SYSTEM, looks: &["status", "show", "version"] },
    Tool { names: &["firewall-cmd"], changes: SYSTEM, looks: &["--state", "--list-*", "--get-*"] },
    Tool { names: &["bcdedit"], changes: SYSTEM, looks: &["", "/enum"] },
    Tool { names: &["csrutil"], changes: SYSTEM, looks: &["status"] },
    Tool { names: &["nvram"], changes: SYSTEM, looks: &["-p"] },
    Tool { names: &["fsutil"], changes: SYSTEM, looks: &["fsinfo", "volume"] },
    Tool { names: &["pnputil"], changes: SYSTEM, looks: &["/enum-*", "-e"] },
    Tool { names: &["tzutil"], changes: SYSTEM, looks: &["/g", "/l"] },
    Tool { names: &["wevtutil"], changes: SYSTEM, looks: &["qe", "el", "gl", "gp", "ep"] },
    Tool { names: &["reg"], changes: SYSTEM, looks: &["query"] },
    Tool { names: &["netsh"], changes: SYSTEM, looks: &["show"] },
    Tool { names: &["net"], changes: SYSTEM, looks: &["", "view", "statistics", "config", "help"] },
    Tool { names: &["wmic"], changes: SYSTEM, looks: &[] },
    Tool { names: &["dism"], changes: SYSTEM, looks: &[] },
    Tool { names: &["vssadmin"], changes: SYSTEM, looks: &["list"] },
    Tool { names: &["defaults"], changes: SYSTEM, looks: &["read", "read-type", "domains", "find", "help"] },
    Tool { names: &["certutil"], changes: SYSTEM, looks: &["-hashfile", "-dump"] },
    Tool { names: &["hostnamectl"], changes: SYSTEM, looks: &["", "status", "--static", "--pretty"] },
    Tool { names: &["localectl"], changes: SYSTEM, looks: &["", "status", "list-*"] },
    Tool { names: &["timedatectl"], changes: SYSTEM, looks: &["", "status", "show", "list-timezones",
        "timesync-status"] },
    Tool { names: &["update-alternatives", "alternatives"], changes: SYSTEM, looks: &["--display", "--list",
        "--query", "--get-selections"] },
    Tool { names: &["gsettings"], changes: SYSTEM, looks: &["get", "range", "describe", "writable", "monitor",
        "help", "list-*"] },
    Tool { names: &["dconf"], changes: SYSTEM, looks: &["read", "list", "dump", "watch", "help"] },
    Tool { names: &["networksetup"], changes: SYSTEM, looks: &["-get*", "-list*", "-show*", "-version"] },
    Tool { names: &["scutil"], changes: SYSTEM, looks: &["--get", "--dns", "--proxy", "--nwi", "-r"] },
    Tool { names: &["nmcli"], changes: SYSTEM, looks: &["", "-t", "-f", "general"] },
    Tool { names: &["spctl"], changes: SYSTEM, looks: &["--status", "--assess", "-a"] },
    Tool { names: &["xcode-select"], changes: SYSTEM, looks: &["-p", "--print-path", "-v"] },
    Tool { names: &["pmset"], changes: SYSTEM, looks: &["-g"] },
    Tool { names: &["mkcert"], changes: SYSTEM, looks: &["-CAROOT", "-help", "-version"] },
    Tool { names: &["tccutil", "launchservices", "profiles"], changes: SYSTEM, looks: &[] },

    Tool { names: &["systemctl"], changes: SERVICES, looks: &["", "status", "show", "cat", "list-*", "is-*",
        "get-default", "help"] },
    Tool { names: &["supervisorctl"], changes: SERVICES, looks: &["", "status", "tail", "avail", "version"] },
    Tool { names: &["nginx"], changes: SERVICES, looks: &["-t", "-T", "-v", "-V"] },
    Tool { names: &["launchctl"], changes: SERVICES, looks: &["list", "print", "blame", "help", "version"] },
    Tool { names: &["crontab"], changes: SERVICES, looks: &["-l"] },
    Tool { names: &["schtasks"], changes: SERVICES, looks: &["", "/query"] },
    Tool { names: &["loginctl"], changes: SERVICES, looks: &["", "list-*", "show-*", "*-status"] },
    Tool { names: &["at"], changes: SERVICES, looks: &["-l", "-c"] },
    Tool { names: &["rc-service", "rc-update", "update-rc.d", "chkconfig", "systemd-run", "batch",
        "sasv", "spsv", "suspend-service", "resume-service", "register-scheduledtask", "schedule"],
        changes: SERVICES, looks: &[] },

    Tool { names: &["apt", "apt-get", "apt-cache", "aptitude"], changes: SOFTWARE, looks: &["list", "show",
        "search", "policy", "depends", "rdepends", "changelog", "madison", "help", "moo"] },
    Tool { names: &["dpkg"], changes: SOFTWARE, looks: &["-l", "-L", "-s", "-S", "-p", "-I", "-c", "-V",
        "--list", "--listfiles", "--status", "--search", "--print-*", "--get-selections", "--info",
        "--contents", "--compare-versions", "--verify"] },
    Tool { names: &["rpm"], changes: SOFTWARE, looks: &["-q*", "--query", "-V", "--eval", "-E"] },
    Tool { names: &["dnf", "yum", "zypper"], changes: SOFTWARE, looks: &["list", "info", "search", "repolist",
        "provides", "check-update", "history", "deplist", "repoquery", "repos", "lr", "se", "packages", "help"] },
    Tool { names: &["pacman", "yay", "paru"], changes: SOFTWARE, looks: &["-Q*", "-Ss", "-Si", "-Sl", "-Sg", "-F",
        "-Fl", "--query"] },
    Tool { names: &["apk", "xbps-install", "pkg", "pkgin", "emerge", "port", "slackpkg"],
        changes: SOFTWARE, looks: &["info", "list", "search", "policy", "version", "query", "installed",
        "contents", "which", "help"] },
    Tool { names: &["nix-env"], changes: SOFTWARE, looks: &["-q", "-qa", "--query"] },
    Tool { names: &["snap", "flatpak"], changes: SOFTWARE, looks: &["list", "info", "search", "find",
        "connections", "changes", "remotes", "version", "help", "history", "ps", "logs"] },
    Tool { names: &["brew"], changes: SOFTWARE, looks: &["", "list", "ls", "info", "search", "config", "doctor",
        "outdated", "deps", "leaves", "uses", "log", "desc", "cat", "home", "shellenv", "help", "missing",
        "--prefix", "--version", "--cellar", "--repository", "--cache", "--caskroom", "--env"] },
    Tool { names: &["choco", "winget", "scoop"], changes: SOFTWARE, looks: &["list", "search", "info", "show",
        "outdated", "status", "which", "help", "home", "prefix", "cat", "find", "--info"] },
    Tool { names: &["softwareupdate"], changes: SOFTWARE, looks: &["-l", "--list", "--history"] },
    Tool { names: &["msiexec", "install-package", "uninstall-package", "installer", "do-release-upgrade",
        "add-apt-repository", "add-appxpackage", "remove-appxpackage", "install-psresource", "mas"], changes: SOFTWARE, looks: &[] },

    Tool { names: &["mount"], changes: DISKS, looks: &["", "-l"] },
    Tool { names: &["fdisk", "sfdisk", "gdisk", "parted"], changes: DISKS, looks: &["-l", "--list", "-d",
        "--dump"] },
    Tool { names: &["diskutil"], changes: DISKS, looks: &["list", "info", "activity", "listFilesystems"] },
    Tool { names: &["hdiutil"], changes: DISKS, looks: &["info", "imageinfo", "verify", "plugins"] },
    Tool { names: &["zfs", "zpool"], changes: DISKS, looks: &["list", "get", "status", "version", "iostat",
        "history", "diff"] },
    Tool { names: &["swapon"], changes: DISKS, looks: &["", "-s", "--show"] },
    Tool { names: &["losetup"], changes: DISKS, looks: &["", "-a", "-l", "--all", "--list"] },
    Tool { names: &["sshfs", "wipefs", "mkfs", "umount", "blkdiscard", "hdparm", "cryptsetup", "lvremove", "vgremove",
        "pvremove", "lvcreate", "lvresize", "lvextend", "lvreduce", "vgcreate", "pvcreate", "swapoff",
        "mount-diskimage", "dismount-diskimage", "diskpart", "format", "format-volume", "clear-disk", "fsck", "tune2fs", "resize2fs", "mkswap", "chkdsk", "initialize-disk"],
        changes: DISKS, looks: &[] },
];

/// Options that say how something is shown, or that nobody is there to answer.
#[rustfmt::skip]
const MANNERS: &[&str] = &[
    "-q", "-qq", "--quiet", "-y", "--yes", "--user", "--system", "--no-pager", "--no-legend", "-a", "--all",
    "--json", "--plain", "--full", "--verbose", "-v", "--no-ask-password", "--installed", "--upgradable",
];

/// What the things are called that cmdlets of the system and of clouds change.
#[rustfmt::skip]
const NOUNS: &[&str] = &[
    "adcomputer", "adgroup", "adgroupmember", "adobject", "adorganizationalunit", "aduser", "appxpackage",
    "appxprovisionedpackage", "bitlocker", "computer", "disk", "dnsclientserveraddress", "eventlog",
    "executionpolicy", "iisapppool", "localgroup", "localgroupmember", "localuser", "module", "package",
    "packageprovider", "partition", "physicaldisk", "printer", "psrepository", "recyclebin", "script",
    "scheduledjob", "scheduledtask", "scheduledtaskaction", "service", "smbshare", "timezone", "vm",
    "vmswitch", "vmsnapshot", "volume", "webapppool", "website", "windowsdriver", "windowsfeature",
    "windowsoptionalfeature", "wsmaninstance", "wuinstall",
];
/// The same by their beginnings, which name the product they belong to.
#[rustfmt::skip]
const PRODUCTS: &[&str] = &[
    "ad", "az", "bits", "certificate", "cfn", "cluster", "dba", "ddb", "dnsserver", "ec2", "ecr", "ecs", "eks", "exo", "gp", "iam", "iis", "lmfunction", "mailbox", "mg", "mpp", "net", "pssession", "r53",
    "rds", "s3", "selfsignedcertificate", "sns", "sqldatabase", "sqs", "ssmp", "vm", "windowscapability",
    "windowsupdate",
];
/// What a cmdlet may do with them.
#[rustfmt::skip]
const HARMLESS_VERBS: &[&str] = &[
    "compare", "connect", "convertfrom", "convertto", "disconnect", "find", "format", "get", "import", "measure",
    "out", "read", "resolve", "search", "select", "show", "test", "wait", "write",
];

fn tool(name: &str) -> Option<&'static Tool> {
    let name = if name.starts_with("mkfs.") {
        "mkfs"
    } else {
        name
    };
    TOOLS.iter().find(|tool| tool.names.contains(&name))
}

/// What a program changes in the system, if it is one that can.
pub(super) fn rights(name: &str) -> Option<&'static str> {
    if matches!(name, DEFAULT_APP_ID | "service" | "sysctl") {
        return Some(SYSTEM);
    }
    let of_cmdlet = || cmdlet(name).then_some(SYSTEM);
    tool(name).map(|tool| tool.changes).or_else(of_cmdlet)
}

/// Whether a cmdlet changes something in the system or in a cloud.
fn cmdlet(name: &str) -> bool {
    let Some((verb, noun)) = name.split_once('-') else {
        return false;
    };
    // `Write-S3Object` sends a file there.
    let sends = verb == "write" && ["s3", "ec2", "lm"].iter().any(|to| noun.starts_with(to));
    if sends {
        return true;
    }
    if HARMLESS_VERBS.contains(&verb) || !verb.chars().all(|c| c.is_ascii_lowercase()) {
        return false;
    }
    let known_verbs = [
        "add",
        "approve",
        "checkpoint",
        "clear",
        "copy",
        "disable",
        "dismount",
        "enable",
        "enter",
        "grant",
        "initialize",
        "install",
        "invoke",
        "lock",
        "merge",
        "mount",
        "move",
        "new",
        "optimize",
        "publish",
        "push",
        "register",
        "remove",
        "rename",
        "repair",
        "reset",
        "resize",
        "restart",
        "restore",
        "resume",
        "revoke",
        "save",
        "send",
        "set",
        "start",
        "stop",
        "suspend",
        "sync",
        "uninstall",
        "unlock",
        "unregister",
        "update",
        "write",
    ];
    if !known_verbs.contains(&verb) {
        return false;
    }
    // Looking for what was started with is no change of the network.
    let product = PRODUCTS.iter().any(|product| noun.starts_with(product))
        && !matches!(noun, "netcat" | "dbaquery" | "address");
    NOUNS.contains(&noun) || product
}

/// Judges a tool of this kind; every other program is fine here.
pub(super) fn judge(name: &str, arguments: &[Word]) -> Outcome {
    let words: Vec<&str> = arguments.iter().map(|word| word.text.as_str()).collect();
    let asks_help = matches!(words.as_slice(), ["--help" | "--version"]);
    match name {
        DEFAULT_APP_ID => {
            let first = words.first().copied();
            let harmless = matches!(first, Some("gitlab")) || asks_help;
            return if harmless {
                Ok(())
            } else {
                stop(format!(
                    "`{name}` can change its own settings or start another session"
                ))
            };
        }
        "service" => {
            let looks = matches!(words.as_slice(), [_, "status"] | ["--status-all"]);
            return if looks || asks_help {
                Ok(())
            } else {
                stop(format!("`{name}` {SERVICES}"))
            };
        }
        "sysctl" => {
            let writes = |word: &&str| {
                word.contains('=')
                    || matches!(*word, "-w" | "-p" | "-f" | "--write" | "--system")
                    || word.starts_with("--load")
            };
            return if words.iter().any(writes) {
                stop(format!("`{name}` {SYSTEM}"))
            } else {
                Ok(())
            };
        }
        "code" | "code-insiders" | "codium" | "cursor"
            if words.iter().any(|word| word.contains("install-extension")) =>
        {
            return stop(format!("`{name}` changes the extensions of the editor"));
        }
        "invoke-command" | "icm" => {
            let elsewhere = |word: &&str| {
                let option = word.to_lowercase();
                option.len() > 2
                    && [
                        "-computername",
                        "-session",
                        "-hostname",
                        "-connectionuri",
                        "-vmname",
                    ]
                    .iter()
                    .any(|name| {
                        option
                            .split(':')
                            .next()
                            .is_some_and(|o| name.starts_with(o))
                    })
            };
            // `icm server { … }` names the machine first.
            let machine = operands(arguments)
                .iter()
                .any(|word| word.text != super::line::BLOCK);
            if machine || words.iter().any(elsewhere) {
                return stop(format!("`{name}` runs something on another machine"));
            }
        }
        "set-item" | "si" => {
            let registry = |word: &&str| {
                let lower = word.to_lowercase();
                lower.starts_with("hk") && lower.contains(':') || lower.starts_with("registry::")
            };
            if words.iter().any(registry) {
                return stop(format!("`{name}` {SYSTEM}"));
            }
        }
        _ => {}
    }
    let Some(tool) = tool(name) else {
        return if cmdlet(name) {
            stop(format!("`{name}` {SYSTEM}"))
        } else {
            Ok(())
        };
    };
    if looks(tool, arguments) || (asks_help && tool.changes != ADMINISTRATOR) {
        Ok(())
    } else {
        stop(format!("`{name}` {}", tool.changes))
    }
}

fn looks(tool: &Tool, arguments: &[Word]) -> bool {
    let listed = |text: &str| {
        tool.looks.iter().any(|look| match look.split_once('*') {
            Some((before, "")) => text.starts_with(before),
            Some((_, behind)) => text.ends_with(behind),
            None => *look == text,
        })
    };
    let mut first = true;
    for word in arguments {
        let text = word.text.as_str();
        let is_option = is_flag(word) || (text.starts_with('/') && text.len() > 1);
        if !word.is_exact() || (is_option && !listed(text) && !MANNERS.contains(&text)) {
            return false;
        }
        if listed(text) {
            // Behind the command, only the options of a tool that is steered by them matter.
            let steered = is_option.then(|| arguments.iter().filter(|word| is_flag(word)));
            let mut more = steered.into_iter().flatten();
            let known = more.all(|word| {
                listed(&word.text)
                    || MANNERS.contains(&word.text.as_str())
                    || word.text.starts_with("--")
            });
            return known && (tool.names[0] != "mount" || operands(arguments).is_empty());
        }
        first = false;
        if !is_option {
            return false;
        }
    }
    listed("") && (first || arguments.iter().all(is_flag))
}

/// Programs that look at another machine and leave it as it is, as long as their own rules find
/// nothing wrong with what they are told.
#[rustfmt::skip]
const READERS: &[&str] = &[
    "awk", "cd", "command", "curl", "dmesg", "docker", "docker-compose", "env", "export", "find", "free",
    "getent", "git", "groups", "host", "hostname", "dig", "ip", "journalctl", "lsb_release", "lsblk", "lscpu",
    "lsof", "netstat", "nproc", "nslookup", "nvidia-smi", "pgrep", "ping", "podman", "sar", "sed", "set", "ss",
    "time", "timeout", "top", "ulimit", "uptime", "vmstat", "w", "who", "xargs", "zcat", "zgrep", "exit",
    "bash", "sh", "nice", "exec",
];

/// Stops for a program that may change the machine it runs on, which is not this one.
pub(super) fn only_looks(name: &str, arguments: &[Word]) -> Outcome {
    let steers = |words: &[&str]| {
        arguments
            .iter()
            .any(|word| words.iter().any(|sign| word.text.starts_with(sign)))
    };
    let shell = matches!(name, "bash" | "sh") && !steers(&["-c", "-lc", "-ic"]);
    let sends =
        name == "curl" && steers(&["-X", "-d", "--data", "--request", "-F", "--form", "--json"]);
    let changes = match name {
        "ip" => operands(arguments).len() > 1 && !steers(&["show", "list", "get", "ls"]),
        "journalctl" => steers(&["--vacuum", "--rotate", "--flush"]),
        "dmesg" => steers(&["-C", "-c", "--clear", "--read-clear"]),
        "hostname" => !operands(arguments).is_empty(),
        "awk" => steers(&["-i"]) || arguments.iter().any(|word| word.text.contains(['>', '|'])),
        _ => false,
    };
    let known = READERS.contains(&name)
        || super::programs::TEXT.contains(&name)
        || (tool(name).is_some() && !matches!(name, "sudo" | "su" | "doas"))
        || matches!(name, "service" | "sysctl")
        || publish::is_known(name);
    if known && !shell && !sends && !changes {
        Ok(())
    } else {
        stop(format!("`{name}` may change another machine"))
    }
}
