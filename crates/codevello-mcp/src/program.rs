//! Finds the program behind a bare command such as `npx`. An editor started from the desktop
//! often does not know the search path of the user's shell, and asking that shell would run
//! whatever its startup files say. So this looks where the usual installers put programs.

use std::collections::BTreeMap;
use std::env;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};

/// How often one nvm alias may stand for another.
const MAX_ALIASES: usize = 5;

/// What a command starts, and the search path that goes with it.
#[derive(Debug, PartialEq, Eq)]
pub struct Program {
    pub file: PathBuf,
    pub(crate) search_path: OsString,
}

/// The program `command` starts for a server with the variables `configured`. `None` if there is
/// none. The project is never searched: a repository could bring its own `npx`.
pub fn find_program(command: &str, configured: &BTreeMap<String, String>) -> Option<Program> {
    let same = |name: &str, wanted: &str| {
        name == wanted || (cfg!(windows) && name.eq_ignore_ascii_case(wanted))
    };
    let variable = |wanted: &str| {
        let own = configured.iter().find(|(name, _)| same(name, wanted));
        own.map(|(_, value)| value.into())
            .or_else(|| env::var_os(wanted))
    };
    let search_path = variable("PATH").unwrap_or_default();
    find(command, search_path, &installed_dirs(&variable))
}

fn find(command: &str, search_path: OsString, installed: &[PathBuf]) -> Option<Program> {
    let named = Path::new(command);
    if named.components().count() != 1 || named.is_absolute() {
        let file = launchable(named)?;
        return Some(Program { file, search_path });
    }
    let known: Vec<PathBuf> = env::split_paths(&search_path).collect();
    // A relative entry would find a program in whatever directory the client was started in.
    let absolute = known.iter().filter(|dir| dir.is_absolute());
    let in_known = absolute
        .into_iter()
        .find_map(|dir| launchable(&dir.join(command)));
    // `npx` is a script for the `node` beside it, so that directory has to come first.
    let (file, first) = match in_known {
        Some(file) => (file, None),
        None => installed
            .iter()
            .find_map(|dir| Some((launchable(&dir.join(command))?, Some(dir))))?,
    };
    let rest = installed
        .iter()
        .filter(|dir| !known.contains(dir) && Some(*dir) != first);
    let dirs = first.into_iter().chain(&known).chain(rest);
    let search_path = env::join_paths(dirs).unwrap_or(search_path);
    Some(Program { file, search_path })
}

/// The file that is started for a path: on Windows with the ending that is left out, elsewhere
/// only a file that may be run.
fn launchable(path: &Path) -> Option<PathBuf> {
    if cfg!(windows) {
        return with_ending(path);
    }
    may_run(path).then(|| path.to_owned())
}

/// `CreateProcess` only tries `.exe`, so a bare `npx` would not find `npx.cmd`, and the `npx`
/// beside it is a script for another shell.
fn with_ending(path: &Path) -> Option<PathBuf> {
    let endings = ["exe", "cmd", "bat"];
    let ending = path.extension().and_then(OsStr::to_str);
    if ending.is_some_and(|ending| {
        endings
            .iter()
            .any(|known| ending.eq_ignore_ascii_case(known))
    }) {
        return path.is_file().then(|| path.to_owned());
    }
    let mut candidates = endings.iter().map(|ending| {
        let mut file = path.as_os_str().to_owned();
        file.push(".");
        file.push(ending);
        PathBuf::from(file)
    });
    candidates.find(|file| file.is_file())
}

#[cfg(unix)]
fn may_run(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path).is_ok_and(|file| file.is_file() && file.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn may_run(path: &Path) -> bool {
    path.is_file()
}

/// Where version managers and installers put programs, as far as these directories exist.
fn installed_dirs(variable: &dyn Fn(&str) -> Option<OsString>) -> Vec<PathBuf> {
    let place = |name: &str| {
        variable(name)
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute())
    };
    let dirs = if cfg!(windows) {
        windows_dirs(&place)
    } else {
        unix_dirs(&place)
    };
    dirs.into_iter().filter(|dir| dir.is_dir()).collect()
}

fn unix_dirs(place: &dyn Fn(&str) -> Option<PathBuf>) -> Vec<PathBuf> {
    let home = place("HOME");
    let at_home = |path: &str| home.as_ref().map(|home| home.join(path));
    let manager = |name: &str, usual: &str| place(name).or_else(|| at_home(usual));
    let nvm = manager("NVM_DIR", ".nvm");
    let asdf = manager("ASDF_DATA_DIR", ".asdf");
    let mut dirs = vec![
        nvm.and_then(|nvm| nvm_default(&nvm)),
        manager("VOLTA_HOME", ".volta").map(|volta| volta.join("bin")),
        at_home(".local/share/fnm/aliases/default/bin"),
        at_home("Library/Application Support/fnm/aliases/default/bin"),
        asdf.as_ref().map(|asdf| asdf.join("shims")),
        // The shims look for `asdf` itself.
        asdf.map(|asdf| asdf.join("bin")),
        manager("MISE_DATA_DIR", ".local/share/mise").map(|mise| mise.join("shims")),
    ];
    let own = [
        ".local/bin",
        ".cargo/bin",
        ".bun/bin",
        ".deno/bin",
        ".docker/bin",
    ];
    dirs.extend(own.map(at_home));
    let shared = [
        "/opt/homebrew/bin",
        "/usr/local/bin",
        "/home/linuxbrew/.linuxbrew/bin",
        "/snap/bin",
        "/Applications/Docker.app/Contents/Resources/bin",
    ];
    dirs.extend(shared.map(|dir| Some(dir.into())));
    dirs.into_iter().flatten().collect()
}

fn windows_dirs(place: &dyn Fn(&str) -> Option<PathBuf>) -> Vec<PathBuf> {
    let dirs = [
        ("NVM_SYMLINK", ""),
        ("PROGRAMFILES", "nodejs"),
        ("LOCALAPPDATA", "Volta\\bin"),
        ("PROGRAMFILES", "Volta"),
        ("APPDATA", "npm"),
        ("USERPROFILE", ".local\\bin"),
        ("USERPROFILE", ".cargo\\bin"),
        ("USERPROFILE", ".bun\\bin"),
        ("USERPROFILE", ".deno\\bin"),
        ("USERPROFILE", "scoop\\shims"),
        ("LOCALAPPDATA", "Microsoft\\WinGet\\Links"),
        ("PROGRAMDATA", "chocolatey\\bin"),
        ("PROGRAMFILES", "Docker\\Docker\\resources\\bin"),
    ];
    dirs.into_iter()
        .filter_map(|(base, below)| Some(place(base)?.join(below)))
        .collect()
}

/// The programs of the Node version nvm uses in a new shell, or of the newest one.
fn nvm_default(nvm: &Path) -> Option<PathBuf> {
    let versions = nvm.join("versions/node");
    let installed: Vec<[u64; 3]> = fs::read_dir(&versions)
        .ok()?
        .filter_map(|entry| version(entry.ok()?.file_name().to_str()?))
        .collect();
    let newest = |like: &[u64]| installed.iter().filter(|v| v.starts_with(like)).max();
    let mut alias = "default".to_owned();
    let mut chosen = None;
    for _ in 0..MAX_ALIASES {
        if let Some(like) = numbers(&alias) {
            chosen = newest(&like);
            break;
        }
        if alias.contains("..") {
            break;
        }
        let Ok(next) = fs::read_to_string(nvm.join("alias").join(&alias)) else {
            break;
        };
        next.trim().clone_into(&mut alias);
    }
    let [major, minor, patch] = chosen.or_else(|| newest(&[]))?;
    Some(versions.join(format!("v{major}.{minor}.{patch}/bin")))
}

fn version(name: &str) -> Option<[u64; 3]> {
    numbers(name)?.try_into().ok()
}

/// The numbers of a version or its beginning, such as `v22.4` or `22`.
fn numbers(text: &str) -> Option<Vec<u64>> {
    let text = text.strip_prefix('v').unwrap_or(text);
    text.split('.').map(|part| part.parse().ok()).collect()
}

#[cfg(test)]
mod tests;
