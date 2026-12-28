use super::*;
use tempfile::TempDir;

fn put(root: &TempDir, file: &str, text: &str) -> PathBuf {
    let path = root.path().join(file);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, text).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    path
}

fn joined(dirs: &[&Path]) -> OsString {
    env::join_paths(dirs).unwrap()
}

/// The name of a program file as this system wants it.
fn exe(name: &str) -> String {
    if cfg!(windows) {
        format!("{name}.cmd")
    } else {
        name.to_owned()
    }
}

#[test]
fn the_search_path_comes_before_the_places_of_installers() {
    let root = tempfile::tempdir().unwrap();
    let dir = |name: &str| root.path().join(name);
    let (known, managed, other) = (dir("known"), dir("managed"), dir("other"));
    let node = put(&root, &format!("known/{}", exe("node")), "");
    put(&root, &format!("managed/{}", exe("node")), "");
    let npx = put(&root, &format!("managed/{}", exe("npx")), "");
    put(&root, &format!("other/{}", exe("npx")), "");
    let installed = [other.clone(), managed.clone()];
    let start = |command| find(command, joined(&[&known]), &installed[1..]);

    let found = start("node").unwrap();
    assert_eq!(found.file, node);
    assert_eq!(found.search_path, joined(&[&known, &managed]));

    // Its own `node` is the one `npx` has to find.
    let found = start("npx").unwrap();
    assert_eq!(found.file, npx);
    assert_eq!(found.search_path, joined(&[&managed, &known]));

    assert_eq!(start("uvx"), None);
    let by_path = find(npx.to_str().unwrap(), joined(&[&known]), &installed).unwrap();
    assert_eq!(by_path.file, npx);
    assert_eq!(by_path.search_path, joined(&[&known]));
}

#[cfg(unix)]
#[test]
fn what_may_not_be_run_or_lies_in_a_relative_directory_is_not_found() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    let file = put(&root, "bin/npx", "");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
    let bin = root.path().join("bin");
    assert_eq!(find("npx", joined(&[&bin]), &[]), None);

    put(&root, "bin/npx", "");
    assert!(find("npx", joined(&[&bin]), &[]).is_some());
    let depth = env::current_dir().unwrap().components().count() - 1;
    let up: PathBuf = std::iter::repeat_n("..", depth).collect();
    let relative = up.join(bin.strip_prefix("/").unwrap());
    assert!(relative.join("npx").is_file());
    assert_eq!(find("npx", joined(&[&relative]), &[]), None);
}

#[test]
fn windows_programs_are_found_without_their_ending() {
    let root = tempfile::tempdir().unwrap();
    // The one without an ending is a script for another shell.
    for file in ["npx", "npx.cmd", "node.exe", "node.cmd", "python3.11.exe"] {
        put(&root, file, "");
    }
    let found = |name: &str| {
        let file = with_ending(&root.path().join(name))?;
        Some(file.file_name()?.to_str()?.to_owned())
    };
    assert_eq!(found("npx").as_deref(), Some("npx.cmd"));
    assert_eq!(found("npx.cmd").as_deref(), Some("npx.cmd"));
    assert_eq!(found("node").as_deref(), Some("node.exe"));
    assert_eq!(found("python3.11").as_deref(), Some("python3.11.exe"));
    assert_eq!(found("uvx"), None);
}

#[test]
fn nvm_gives_the_version_of_a_new_shell() {
    let root = tempfile::tempdir().unwrap();
    for version in ["v9.11.2", "v20.3.0", "v20.11.1", "v22.4.0"] {
        put(&root, &format!("versions/node/{version}/bin/node"), "");
    }
    put(&root, "alias/lts/iron", "v20.11.1\n");
    put(&root, "alias/lts/star", "lts/iron\n");
    let default = |alias: Option<&str>| {
        if let Some(alias) = alias {
            put(&root, "alias/default", alias);
        }
        let dir = nvm_default(root.path())?;
        let version = dir.parent()?.file_name()?.to_str()?;
        Some(version.to_owned())
    };
    // (the alias `default`, the version)
    let cases = [
        (None, "v22.4.0"),
        (Some("20\n"), "v20.11.1"),
        (Some("v20.3.0"), "v20.3.0"),
        (Some("lts/star"), "v20.11.1"),
        (Some("node"), "v22.4.0"),
        (Some("default"), "v22.4.0"),
        (Some("../../elsewhere"), "v22.4.0"),
        (Some("18"), "v22.4.0"),
    ];
    for (alias, version) in cases {
        assert_eq!(default(alias).as_deref(), Some(version), "{alias:?}");
    }
}

#[test]
fn managers_are_found_where_they_say_they_are() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().to_owned();
    put(&root, "elsewhere/bin/node", "");
    put(&root, ".asdf/shims/node", "");
    put(&root, "scoop/shims/node.exe", "");
    let variables = |name: &str| match name {
        "HOME" | "USERPROFILE" => Some(home.clone().into_os_string()),
        "VOLTA_HOME" => Some(home.join("elsewhere").into_os_string()),
        "ASDF_DATA_DIR" => Some("relative".into()),
        _ => None,
    };
    let dirs = installed_dirs(&variables);
    let expected = if cfg!(windows) {
        vec![home.join("scoop\\shims")]
    } else {
        vec![home.join("elsewhere/bin"), home.join(".asdf/shims")]
    };
    // Whatever this machine has beside them is not the test's.
    let own: Vec<PathBuf> = dirs
        .into_iter()
        .filter(|dir| dir.starts_with(&home))
        .collect();
    assert_eq!(own, expected);
}
