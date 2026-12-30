use super::*;
use crate::policy::{PermissionMode, ToolAction, ToolRisk};
use std::fs;
use tempfile::TempDir;
use PermissionMode::{AskOnWrite, Auto, ReadOnly};

struct Machine {
    _dir: TempDir,
    home: PathBuf,
    policy: PolicyEngine,
}

/// A home directory with the project `work/app`, the repository `work/sdk` and other things.
fn machine(mode: PermissionMode) -> Machine {
    let dir = tempfile::tempdir().unwrap();
    let home = dunce::canonicalize(dir.path())
        .unwrap()
        .join("home/someone");
    for file in [
        "notes.txt",
        ".ssh/config",
        ".config/gh/hosts.yml",
        ".config/editor/.git/HEAD",
        ".config/editor/init.lua",
        "work/app/src/main.rs",
        "work/sdk/.git/config",
        "work/sdk/src/lib.rs",
        "work/sdk/.env",
        "work/sdk/.env.example",
        "work/sdk/deploy/server.pem",
        "work/other/.git/config",
        "work/other/secret.txt",
        "work/plain/notes/a.md",
    ] {
        let path = home.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "x\n").unwrap();
    }
    let mut policy = PolicyEngine::new(home.join("work/app"), mode, true, false);
    policy.set_home(&home);
    policy.set_allow_other_repositories(true);
    if mode == Auto {
        policy.set_allow_auto_mode(true);
        policy.set_mode(Auto).unwrap();
    }
    Machine {
        _dir: dir,
        home,
        policy,
    }
}

impl Machine {
    /// What the policy says to a call that names `path` below the home directory.
    fn says(&self, risk: ToolRisk, path: &str) -> &'static str {
        self.says_to(risk, &self.home.join(path))
    }

    fn says_to(&self, risk: ToolRisk, path: &Path) -> &'static str {
        let action = ToolAction {
            tool_name: "tool".into(),
            risk,
            target_path: Some(path.to_path_buf()),
            command: None,
            summary: String::new(),
        };
        match self.policy.evaluate(&action) {
            PolicyDecision::Allow => "allow",
            PolicyDecision::RequireApproval { .. } => "ask",
            PolicyDecision::Deny { .. } => "deny",
        }
    }

    fn reads(&self, path: &str) -> &'static str {
        let said = self.says(ToolRisk::Read, path);
        let resolved = self.policy.resolve_readable(&self.home.join(path));
        assert!(
            said == "allow" || resolved.is_err(),
            "{path}: {said}, and the tools would read it"
        );
        said
    }

    fn sdk(&self) -> Place {
        Place {
            root: self.home.join("work/sdk"),
            is_repository: true,
        }
    }
}

#[test]
fn the_question_is_about_the_repository_or_else_the_folder() {
    let machine = machine(AskOnWrite);
    let ask = |path: &str| machine.policy.place_to_ask(&machine.home.join(path));
    let place = |root: &str, is_repository| {
        let root = machine.home.join(root);
        Ok(Some(Place {
            root,
            is_repository,
        }))
    };

    assert_eq!(ask("work/sdk/src/lib.rs"), place("work/sdk", true));
    assert_eq!(ask("work/sdk"), place("work/sdk", true));
    assert_eq!(ask("work/sdk/not/there.rs"), place("work/sdk", true));
    assert_eq!(
        ask("work/plain/notes/a.md"),
        place("work/plain/notes", false)
    );
    assert_eq!(ask("work/plain"), place("work/plain", false));
    assert_eq!(ask("work/app/src/main.rs"), Ok(None));
    let relative = machine.policy.place_to_ask(Path::new("../sdk/src/lib.rs"));
    assert_eq!(relative, place("work/sdk", true));
    assert_eq!(machine.sdk().name(), "sdk");
}

#[test]
fn an_answer_opens_the_place_it_names_and_nothing_else() {
    for mode in [ReadOnly, AskOnWrite, Auto] {
        let mut machine = machine(mode);
        assert_eq!(machine.reads("work/sdk/src/lib.rs"), "ask", "{mode:?}");
        assert_eq!(machine.policy.readable_elsewhere(), Some(vec![]));

        let sdk = machine.sdk();
        machine.policy.allow_reading(&sdk);

        assert_eq!(machine.reads("work/sdk/src/lib.rs"), "allow", "{mode:?}");
        assert_eq!(machine.reads("work/sdk"), "allow");
        assert_eq!(machine.reads("work/other/secret.txt"), "ask");
        assert_eq!(machine.reads("work/sdk/../other/secret.txt"), "ask");
        assert_eq!(machine.reads("work"), "ask");
        let named = with_slashes(&sdk.root);
        assert_eq!(machine.policy.readable_elsewhere(), Some(vec![named]));
    }
}

#[test]
fn a_name_that_only_begins_alike_is_another_place() {
    let mut machine = machine(AskOnWrite);
    let twin = machine.home.join("work/sdk-private/.git");
    fs::create_dir_all(&twin).unwrap();
    machine.policy.allow_reading(&machine.sdk());
    assert_eq!(machine.reads("work/sdk-private/a.rs"), "ask");
}

#[test]
fn nothing_outside_is_written_in_any_mode_however_it_was_opened() {
    for mode in [ReadOnly, AskOnWrite, Auto] {
        let mut machine = machine(mode);
        let sdk = machine.sdk();
        machine.policy.allow_reading(&sdk);
        machine
            .policy
            .set_open_folders(std::slice::from_ref(&sdk.root));
        machine
            .policy
            .set_readable_folders(&[sdk.root.to_string_lossy().into_owned()]);
        machine.policy.allow_for_session("tool");

        for path in ["work/sdk/src/lib.rs", "work/sdk/new.rs", "work/sdk"] {
            let said = machine.says(ToolRisk::Write, path);
            assert_eq!(said, "deny", "{path} in {mode:?}");
            // What the tools that write go by, and commands.
            let resolved = machine.policy.resolve_path(&machine.home.join(path));
            assert!(resolved.is_err(), "{path} in {mode:?}");
        }
        let relative = Path::new("../sdk/src/lib.rs");
        assert_eq!(machine.says_to(ToolRisk::Write, relative), "deny");
    }
}

#[test]
fn whoever_wants_to_write_there_learns_where_that_belongs() {
    let machine = machine(Auto);
    let action = ToolAction {
        tool_name: "edit_file".into(),
        risk: ToolRisk::Write,
        target_path: Some("../sdk/src/lib.rs".into()),
        command: None,
        summary: String::new(),
    };
    let PolicyDecision::Deny { reason } = machine.policy.evaluate(&action) else {
        panic!("a change outside the project was not refused");
    };
    assert!(reason.contains("../sdk/src/lib.rs"), "{reason}");
    assert!(
        reason.contains("a chat opened in that repository"),
        "{reason}"
    );
}

#[test]
fn credentials_stay_closed_also_in_an_open_place() {
    let mut machine = machine(AskOnWrite);
    let closed = [
        "work/sdk/.env",
        "work/sdk/.ENV",
        "work/sdk/.env.",
        "work/sdk/.env::$DATA",
        "work/sdk/deploy/server.pem",
        "work/sdk/.git/config",
        "work/sdk/.git",
        ".ssh/config",
        ".ssh",
        ".config/gh/hosts.yml",
        ".config/editor/init.lua",
        ".CONFIG/gh/hosts.yml",
    ];
    for path in closed {
        assert_eq!(machine.reads(path), "deny", "{path} before");
    }
    let sdk = machine.sdk();
    machine.policy.allow_reading(&sdk);
    // As a folder of folders in the settings.
    let work = machine.home.join("work").to_string_lossy().into_owned();
    machine.policy.set_readable_folders(&[work]);
    for path in closed {
        assert_eq!(machine.reads(path), "deny", "{path} after");
    }
    assert_eq!(machine.reads("work/sdk/.env.example"), "allow");
}

#[test]
fn a_folder_the_user_opened_among_settings_of_programs_is_open() {
    let mut machine = machine(AskOnWrite);
    let editor = machine.home.join(".config/editor");
    machine.policy.set_open_folders(&[editor]);
    assert_eq!(machine.reads(".config/editor/init.lua"), "allow");
    assert_eq!(machine.reads(".config/gh/hosts.yml"), "deny");
}

#[cfg(unix)]
#[test]
fn links_lead_no_further_than_the_place_they_are_in() {
    use std::os::unix::fs::symlink;
    let mut machine = machine(AskOnWrite);
    let at = |path: &str| machine.home.join(path);
    symlink(at("work/other"), at("work/sdk/linked")).unwrap();
    symlink(at(".ssh/config"), at("work/sdk/harmless.txt")).unwrap();
    symlink(at("work/sdk/.env"), at("work/sdk/env.txt")).unwrap();
    symlink(at("work/sdk"), at("work/app/vendored")).unwrap();
    symlink(at("notes.txt"), at("work/app/note.txt")).unwrap();

    // A link in the project opens nothing: the question is about where it leads.
    let vendored = machine
        .policy
        .place_to_ask(Path::new("vendored/src/lib.rs"));
    assert_eq!(vendored, Ok(Some(machine.sdk())));
    assert_eq!(machine.reads("work/app/note.txt"), "deny");

    machine.policy.allow_reading(&machine.sdk());
    assert_eq!(machine.reads("work/app/vendored/src/lib.rs"), "allow");
    assert_eq!(machine.reads("work/sdk/linked/secret.txt"), "ask");
    assert_eq!(machine.reads("work/sdk/harmless.txt"), "deny");
    assert_eq!(machine.reads("work/sdk/env.txt"), "deny");
    let written = machine.says(ToolRisk::Write, "work/app/vendored/src/lib.rs");
    assert_eq!(written, "deny");
}

#[test]
fn a_home_directory_or_a_disk_is_never_opened_as_a_whole() {
    let mut machine = machine(AskOnWrite);
    let top = machine.home.ancestors().last().unwrap().to_path_buf();
    for path in ["", "..", "notes.txt", "missing/file.txt"] {
        assert_eq!(machine.reads(path), "deny", "{path:?}");
    }
    assert_eq!(machine.says_to(ToolRisk::Read, &top), "deny");
    // Nor if the home directory is a repository, as some keep their settings.
    fs::create_dir(machine.home.join(".git")).unwrap();
    assert_eq!(machine.reads("notes.txt"), "deny");
    assert_eq!(machine.reads("work/plain/notes/a.md"), "ask");

    let holder = machine.home.parent().unwrap().to_path_buf();
    let too_much = [machine.home.clone(), holder, top];
    machine.policy.set_open_folders(&too_much);
    let written = too_much.map(|dir| dir.to_string_lossy().into_owned());
    machine.policy.set_readable_folders(&written);
    assert_eq!(machine.policy.readable_elsewhere(), Some(vec![]));
    assert_eq!(machine.reads("work/sdk/src/lib.rs"), "ask");

    let home = directories::BaseDirs::new().unwrap();
    let home = home.home_dir().to_string_lossy().into_owned();
    for refused in [home.as_str(), "~", "/", "../sdk", "sdk", "/no/such/folder"] {
        assert!(PolicyEngine::readable_folder(refused).is_err(), "{refused}");
    }
}

#[test]
fn tops_of_a_machine_are_known_by_their_names() {
    let names = |path: &str| -> Vec<String> {
        let parts = path.split(['/', '\\']).filter(|part| !part.is_empty());
        let parts = parts.filter(|part| !part.ends_with(':'));
        parts.map(str::to_lowercase).collect()
    };
    // (folder, too much if only asked about, too much if it was named)
    let cases = [
        ("/", true, true),
        ("C:\\", true, true),
        ("/home", true, true),
        ("/home/other", true, true),
        ("C:\\Users", true, true),
        ("C:\\Users\\Other", true, true),
        ("/mnt/c", true, true),
        ("/mnt/c/Users/Other", true, true),
        ("/Volumes/Backup", true, true),
        ("/etc", true, false),
        ("D:\\repos", true, false),
        ("/workspace", true, false),
        ("/mnt/d/repos", true, false),
        ("D:\\repos\\sdk", false, false),
        ("C:\\Users\\Other\\sdk", false, false),
        ("/srv/sdk", false, false),
        ("/mnt/c/Users/Other/sdk", false, false),
    ];
    for (folder, asked, named) in cases {
        let names = names(folder);
        assert_eq!(is_a_top(&names, false), asked, "{folder}, asked about");
        assert_eq!(is_a_top(&names, true), named, "{folder}, named");
    }
}

#[test]
fn turned_off_nothing_outside_is_read_whoever_opened_it() {
    let mut machine = machine(AskOnWrite);
    let sdk = machine.sdk();
    machine.policy.allow_reading(&sdk);
    machine
        .policy
        .set_open_folders(std::slice::from_ref(&sdk.root));
    machine
        .policy
        .set_readable_folders(&[sdk.root.to_string_lossy().into_owned()]);
    machine.policy.set_allow_other_repositories(false);

    assert_eq!(machine.reads("work/sdk/src/lib.rs"), "deny");
    assert_eq!(machine.policy.readable_elsewhere(), None);
    assert_eq!(machine.reads("work/app/src/main.rs"), "allow");
}

#[test]
fn a_folder_taken_out_of_the_settings_or_the_editor_is_closed_again() {
    let mut machine = machine(AskOnWrite);
    let sdk = machine.sdk();
    machine.policy.note_readable(&sdk);
    assert_eq!(machine.reads("work/sdk/src/lib.rs"), "allow");
    machine.policy.set_readable_folders(&[]);
    assert_eq!(machine.reads("work/sdk/src/lib.rs"), "ask");

    machine.policy.set_open_folders(&[sdk.root]);
    assert_eq!(machine.reads("work/sdk/src/lib.rs"), "allow");
    machine.policy.set_open_folders(&[]);
    assert_eq!(machine.reads("work/sdk/src/lib.rs"), "ask");
}

#[test]
fn an_editor_is_asked_only_about_the_folders_it_has_open() {
    let mut machine = machine(AskOnWrite);
    let file = machine.home.join("work/sdk/src/lib.rs");
    machine.policy.allow_reading(&machine.sdk());
    machine.policy.note_readable(&machine.sdk());
    assert!(!machine.policy.is_in_the_editor(&file));
    machine.policy.set_open_folders(&[machine.sdk().root]);
    assert!(machine.policy.is_in_the_editor(&file));
    let own = machine.home.join("work/app/src/main.rs");
    assert!(machine.policy.is_in_the_editor(&own));
}

#[test]
fn a_folder_that_depends_on_the_project_opens_nothing() {
    let mut machine = machine(AskOnWrite);
    let relative = ["../sdk", "sdk", ".", ""].map(str::to_owned);
    machine.policy.set_readable_folders(&relative);
    assert_eq!(machine.policy.readable_elsewhere(), Some(vec![]));
}

#[test]
fn a_file_of_another_repository_goes_by_its_whole_path() {
    let machine = machine(AskOnWrite);
    let shown = |path: &str| machine.policy.shown_path(&machine.home.join(path));
    assert_eq!(shown("work/app/src/main.rs"), "src/main.rs");
    let elsewhere = shown("work/sdk/src/lib.rs");
    assert!(Path::new(&elsewhere).is_absolute(), "{elsewhere}");
    assert!(elsewhere.ends_with("/work/sdk/src/lib.rs"), "{elsewhere}");
}

/// Commands are judged as if no other repository was open: neither what an approval of a
/// beginning covers nor what the auto mode runs grows with what may be read.
#[test]
fn commands_gain_nothing_from_an_open_place() {
    let run = |command: String| ToolAction {
        tool_name: "run_shell".into(),
        risk: ToolRisk::Shell,
        target_path: None,
        command: Some(command),
        summary: String::new(),
    };
    for mode in [ReadOnly, AskOnWrite, Auto] {
        let closed = machine(mode);
        let mut open = closed.policy.clone();
        let sdk = closed.sdk();
        // Temporary folders are free in the auto mode, and the machine of a test lies in one.
        let mut closed_policy = closed.policy.clone();
        closed_policy.set_temporary_dirs(Vec::new());
        open.set_temporary_dirs(Vec::new());
        open.allow_reading(&sdk);
        open.set_open_folders(std::slice::from_ref(&sdk.root));
        for policy in [&mut closed_policy, &mut open] {
            policy.allow_commands_like("cat src/main.rs");
        }
        let root = with_slashes(&sdk.root);
        for (command, asks) in [
            (format!("cat {root}/src/lib.rs"), mode != Auto),
            (format!("cat {root}/.env"), true),
            (format!("rm {root}/src/lib.rs"), true),
            (format!("cp src/main.rs {root}/src/lib.rs"), true),
            (format!("echo x > {root}/src/lib.rs"), true),
            (format!("sed -i s/x/y/ {root}/src/lib.rs"), true),
            (format!("git -C {root} commit -am x"), true),
            (format!("cd {root} && rm src/lib.rs"), true),
        ] {
            let action = run(command.clone());
            let before = closed_policy.evaluate(&action);
            assert_eq!(open.evaluate(&action), before, "{command} in {mode:?}");
            let asked = matches!(before, PolicyDecision::RequireApproval { .. });
            assert_eq!(asked, asks, "{command} in {mode:?}: {before:?}");
        }
    }
}

#[cfg(windows)]
mod windows {
    use super::*;

    #[test]
    fn a_share_is_refused_before_anything_reaches_for_it() {
        let mut machine = machine(AskOnWrite);
        machine.policy.allow_reading(&machine.sdk());
        for path in [
            r"\\server\share\a.txt",
            r"//server/share/a.txt",
            r"\\?\UNC\server\share\a.txt",
            r"\\.\pipe\name",
        ] {
            assert_eq!(machine.says_to(ToolRisk::Read, Path::new(path)), "deny");
        }
        assert!(is_on_another_share(
            Path::new(r"\\server\other\a"),
            Path::new(r"\\server\share\app")
        ));
        assert!(!is_on_another_share(
            Path::new(r"\\server\share\sdk"),
            Path::new(r"\\server\share\app")
        ));
    }

    #[test]
    fn spellings_of_a_windows_path_meet_the_same_rules() {
        let mut machine = machine(AskOnWrite);
        let sdk = machine.sdk();
        machine.policy.allow_reading(&sdk);
        let root = sdk.root.to_string_lossy().into_owned();
        for path in [
            root.to_uppercase(),
            root.replace('\\', "/"),
            format!(r"\\?\{root}"),
        ] {
            assert_eq!(machine.says_to(ToolRisk::Read, Path::new(&path)), "allow");
            let env = format!(r"{path}\.env::$DATA");
            assert_eq!(machine.says_to(ToolRisk::Read, Path::new(&env)), "deny");
            assert_eq!(machine.says_to(ToolRisk::Write, Path::new(&path)), "deny");
        }
    }
}
