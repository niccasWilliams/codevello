//! Release metadata lives in files that no compiler ties together: the Cargo workspace, the npm
//! launcher package, the VS Code extension, both installers, the README and the publish workflow. A release cut from
//! files that disagree installs the wrong binary or none at all, so these tests fail as soon as
//! versions, package names or download addresses drift apart.
//!
//! `scripts/check-version.mjs` repeats the version check in the publish workflow, where the
//! release tag is known.

use serde_json::Value;
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

/// Inherited from `[workspace.package]`, see `every_crate_inherits_the_workspace_version`.
const VERSION: &str = env!("CARGO_PKG_VERSION");
const CLI_CRATE: &str = env!("CARGO_PKG_NAME");
const BINARY: &str = "codevello";
/// The scope of the npm account the platform packages belong to; the launcher has none.
const NPM_SCOPE: &str = "@niccaswilliams";
const GITHUB_HOSTS: [&str; 2] = ["github.com/", "raw.githubusercontent.com/"];

fn read(path: &str) -> String {
    let file = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(path);
    let content =
        fs::read_to_string(&file).unwrap_or_else(|error| panic!("cannot read {path}: {error}"));
    // A Windows checkout may carry CRLF line endings.
    content.replace("\r\n", "\n")
}

fn package_json() -> Value {
    serde_json::from_str(&read("package.json")).expect("package.json is valid JSON")
}

const EXTENSION: &str = "editors/vscode";

fn extension_json() -> Value {
    serde_json::from_str(&read(&format!("{EXTENSION}/package.json")))
        .expect("the extension's package.json is valid JSON")
}

fn text<'a>(manifest: &'a Value, pointer: &str) -> &'a str {
    manifest
        .pointer(pointer)
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("package.json has no string at {pointer}"))
}

/// `owner/name` of the repository releases are published from, as npm records it.
fn repository(manifest: &Value) -> &str {
    text(manifest, "/repository/url")
        .strip_prefix("git+https://github.com/")
        .and_then(|url| url.strip_suffix(".git"))
        .expect("repository.url has the form git+https://github.com/<owner>/<name>.git")
}

/// One platform a release is built for, from `scripts/release-targets.mjs`.
struct Target {
    rust: String,
    npm: String,
    /// A second processor whose systems run this build through emulation.
    emulated_on: Option<String>,
}

impl Target {
    fn is_windows(&self) -> bool {
        self.rust.contains("windows")
    }
}

fn release_targets() -> Vec<Target> {
    let quoted = |line: &str, key: &str| {
        let value = line.split_once(key)?.1.split_once('\'')?.0;
        Some(value.to_owned())
    };
    let targets: Vec<Target> = read("scripts/release-targets.mjs")
        .lines()
        .filter_map(|line| {
            Some(Target {
                rust: quoted(line, "rust: '")?,
                npm: quoted(line, "npm: '")?,
                emulated_on: quoted(line, "emulatedOn: ['"),
            })
        })
        .collect();
    assert!(!targets.is_empty(), "no targets in release-targets.mjs");
    targets
}

/// The words that follow `marker` on any line, up to the next blank or comma.
fn values_after(haystack: &str, marker: &str) -> BTreeSet<String> {
    haystack
        .lines()
        .filter_map(|line| line.split_once(marker))
        .map(|(_, rest)| {
            let end = rest.find([' ', ',']).unwrap_or(rest.len());
            rest[..end].to_owned()
        })
        .collect()
}

/// Every `owner/name` that follows a GitHub host name.
fn github_repositories(haystack: &str) -> Vec<String> {
    let mut found = Vec::new();
    for host in GITHUB_HOSTS {
        for (start, _) in haystack.match_indices(host) {
            let path: String = haystack[start + host.len()..]
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || "-_./".contains(*c))
                .collect();
            let mut segments = path.split('/');
            if let (Some(owner), Some(name)) = (segments.next(), segments.next()) {
                let name = name.trim_end_matches('.').trim_end_matches(".git");
                found.push(format!("{owner}/{name}"));
            }
        }
    }
    found
}

#[track_caller]
fn assert_contains(path: &str, needle: &str) {
    assert!(read(path).contains(needle), "{path} lacks `{needle}`");
}

#[test]
fn every_crate_inherits_the_workspace_version() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    for entry in fs::read_dir(crates).expect("crates directory") {
        let directory = entry.expect("directory entry").path();
        if !directory.is_dir() {
            continue;
        }
        let manifest = directory.join("Cargo.toml");
        let content = fs::read_to_string(&manifest).expect("crate manifest");
        // The whole line: `rust-version.workspace = true` contains the same words.
        assert!(
            content
                .lines()
                .any(|line| line.trim() == "version.workspace = true"),
            "{} sets its own version",
            manifest.display()
        );
    }
}

#[test]
fn npm_versions_match_the_workspace() {
    let manifest = package_json();
    assert_eq!(text(&manifest, "/version"), VERSION, "package.json version");

    let pinned = manifest["optionalDependencies"]
        .as_object()
        .expect("optionalDependencies");
    for (name, version) in pinned {
        assert_eq!(version, VERSION, "optionalDependencies[{name}]");
    }
}

#[test]
fn npm_packages_match_the_release_targets() {
    let manifest = package_json();
    let name = text(&manifest, "/name");
    let launcher = text(&manifest, &format!("/bin/{BINARY}"));
    let scoped = format!("{NPM_SCOPE}/{name}");
    assert_contains(
        "scripts/release-targets.mjs",
        &format!("`{scoped}-${{target.npm}}`"),
    );

    let expected: BTreeSet<String> = release_targets()
        .iter()
        .map(|target| format!("{scoped}-{}", target.npm))
        .collect();
    let listed: BTreeSet<String> = manifest["optionalDependencies"]
        .as_object()
        .expect("optionalDependencies")
        .keys()
        .cloned()
        .collect();
    assert_eq!(listed, expected, "optionalDependencies of package.json");

    // The launcher derives the platform package from what Node reports at run time, and
    // knows the same emulated platforms as the packages that declare them.
    assert_contains(launcher, "`${process.platform}-${process.arch}`");
    assert_contains(
        launcher,
        &format!("`{scoped}-${{EMULATED[platform] ?? platform}}`"),
    );
    for target in release_targets() {
        let Some(processor) = &target.emulated_on else {
            continue;
        };
        let (os, _) = target.npm.split_once('-').expect("<os>-<cpu>");
        assert_contains(launcher, &format!("'{os}-{processor}': '{}'", target.npm));
    }
    // Not on the registry yet: a command for a free name would install whatever takes it.
    assert!(!read("README.md").contains(&format!("npm install -g {name}")));
}

/// npm says nothing about an optional dependency it cannot find, so a launcher without all of its
/// packages would install and then not start. That the script waits for them has tests beside it.
#[test]
fn the_launcher_is_published_after_all_platform_packages() {
    assert!(publish_job("npm").contains("node scripts/publish-npm-packages.mjs npm-dist"));
    let script = read("scripts/publish-npm-packages.mjs");
    // A scoped package is private unless told otherwise.
    assert!(script.contains("'--access', 'public'"));
    let platforms = script.find("await publish(entry)").expect("platforms");
    let waits = script.find("missing.map(isServed)").expect("waits");
    let launcher = script.find("await publish(launcher)").expect("launcher");
    assert!(platforms < waits && waits < launcher);
}

#[test]
fn the_publish_workflow_builds_every_release_target() {
    let workflow = read(".github/workflows/publish.yml");
    let expected: BTreeSet<String> = release_targets()
        .into_iter()
        .map(|target| target.rust)
        .collect();
    assert_eq!(
        values_after(&workflow, "- { target: "),
        expected,
        "build matrix"
    );

    assert!(workflow.contains(&format!("--bin {BINARY}")));
    assert_contains(
        "crates/codevello-cli/Cargo.toml",
        &format!("[[bin]]\nname = \"{BINARY}\""),
    );
}

#[test]
fn every_archive_and_platform_package_carries_the_licences() {
    let workflow = read(".github/workflows/publish.yml");
    assert!(workflow.contains("scripts/third-party-licenses.sh licenses"));
    assert!(
        workflow.contains("cp README.md LICENSE-MIT LICENSE-APACHE licenses/* \"dist/$target/\"")
    );
    for file in [
        "THIRD-PARTY-LICENSES.txt",
        "RUST-STANDARD-LIBRARY-LICENSES.html",
    ] {
        assert_contains(
            "scripts/third-party-licenses.sh",
            &format!("$output/{file}"),
        );
        assert_contains("scripts/build-npm-packages.mjs", &format!("'{file}'"));
    }
}

#[test]
fn licences_are_checked_and_collected_for_what_is_released() {
    for path in ["deny.toml", "about.toml"] {
        let config = read(path);
        let (_, list) = config.split_once("\ntargets = [").expect("targets");
        let (list, _) = list.split_once(']').expect("end of targets");
        let listed: BTreeSet<String> = list
            .split(',')
            .map(|target| target.trim().trim_matches('"').to_owned())
            .filter(|target| !target.is_empty())
            .collect();
        let released = release_targets().into_iter().map(|target| target.rust);
        assert_eq!(listed, released.collect(), "targets of {path}");
    }
}

#[test]
fn installers_download_what_the_publish_workflow_uploads() {
    let workflow = read(".github/workflows/publish.yml");
    let unix_archive = format!("{BINARY}-$target.tar.gz");
    assert!(workflow.contains(&format!("\"dist/{unix_archive}\"")));
    assert!(workflow.contains(&format!("\"../{BINARY}-$target.zip\"")));
    assert!(workflow.contains("> SHA256SUMS"));

    let (windows, unix): (Vec<Target>, Vec<Target>) =
        release_targets().into_iter().partition(Target::is_windows);

    let shell = read("install.sh");
    assert!(shell.contains(&format!("archive=\"{unix_archive}\"")));
    assert!(shell.contains("\"$base/SHA256SUMS\""));
    assert!(shell.contains(&format!("\"$tmp/{BINARY}\"")));
    let unix: BTreeSet<String> = unix.into_iter().map(|target| target.rust).collect();
    assert_eq!(
        values_after(&shell, ") target="),
        unix,
        "targets of install.sh"
    );

    let powershell = read("install.ps1");
    let [windows] = windows.as_slice() else {
        panic!("install.ps1 offers one Windows build, the release targets name another number");
    };
    assert!(powershell.contains(&format!("$archive = '{BINARY}-{}.zip'", windows.rust)));
    assert!(powershell.contains("Get-ReleaseFile $archive"));
    assert!(powershell.contains("Get-ReleaseFile 'SHA256SUMS'"));
    assert!(powershell.contains(&format!("'{BINARY}.exe'")));

    for (installer, version) in [(&shell, "v${version#v}"), (&powershell, "v$($version.")] {
        assert!(installer.contains("https://github.com/$repo/releases/latest/download"));
        assert!(installer.contains(&format!(
            "https://github.com/$repo/releases/download/{version}"
        )));
    }
}

#[test]
fn every_address_points_at_the_repository() {
    let manifest = package_json();
    let repository = repository(&manifest);
    let (_, name) = repository.split_once('/').expect("owner/name");

    assert_contains("install.sh", &format!("repo=\"{repository}\""));
    assert_contains("install.ps1", &format!("$repo = '{repository}'"));
    for installer in ["install.sh", "install.ps1"] {
        let address = format!("https://raw.githubusercontent.com/{repository}/main/{installer}");
        assert_contains("README.md", &address);
        assert_contains(installer, &address);
    }
    assert_contains(
        "README.md",
        &format!("cargo install --locked --git https://github.com/{repository} {CLI_CRATE}"),
    );

    // Everything else that links to this project must name the same owner.
    for path in [
        "README.md",
        "SECURITY.md",
        "CONTRIBUTING.md",
        "install.sh",
        "install.ps1",
        "package.json",
        "npm/bin/codevello.js",
        ".github/ISSUE_TEMPLATE/bug_report.yml",
        ".github/ISSUE_TEMPLATE/config.yml",
        ".github/ISSUE_TEMPLATE/feature_request.yml",
        ".github/PULL_REQUEST_TEMPLATE.md",
    ] {
        for linked in github_repositories(&read(path)) {
            let same_project = linked
                .rsplit('/')
                .next()
                .is_some_and(|linked_name| linked_name.eq_ignore_ascii_case(name));
            assert!(
                !same_project || linked == repository,
                "{path} links to {linked}, the repository is {repository}"
            );
        }
    }
}

#[test]
fn the_extension_is_released_with_the_program_it_contains() {
    let extension = extension_json();
    assert_eq!(text(&extension, "/version"), VERSION, "extension version");
    assert_eq!(text(&extension, "/name"), BINARY);
    assert_eq!(
        text(&extension, "/repository/url"),
        text(&package_json(), "/repository/url")
    );
    assert_eq!(text(&extension, "/repository/directory"), EXTENSION);
    assert_contains("scripts/check-version.mjs", "editors/vscode/package.json");

    // It looks for the program under the name every release target gives it.
    let locate = read(&format!("{EXTENSION}/src/agent/locate.ts"));
    for name in [format!("'{BINARY}.exe'"), format!("'{BINARY}'")] {
        assert!(locate.contains(&name), "locate.ts lacks {name}");
    }
    assert_contains(&format!("{EXTENSION}/.vscodeignore"), "!bin/**");
}

/// The lines of one job of the publish workflow, up to the next job.
fn publish_job(name: &str) -> String {
    let workflow = read(".github/workflows/publish.yml");
    let starts_job = |line: &str| {
        let name = line
            .strip_prefix("  ")
            .and_then(|rest| rest.strip_suffix(':'));
        name.is_some_and(|name| !name.starts_with([' ', '#']))
    };
    let mut lines = workflow
        .lines()
        .skip_while(|line| *line != format!("  {name}:"));
    assert!(lines.next().is_some(), "publish.yml has no job {name}");
    let body: Vec<&str> = lines.take_while(|line| !starts_job(line)).collect();
    body.join("\n")
}

/// The Marketplace compares identifiers without regard to case, and so does this.
#[test]
fn the_publisher_is_named_in_the_extension_manifest_and_nowhere_else() {
    let extension = extension_json();
    let id = format!(
        "{}.{}",
        text(&extension, "/publisher"),
        text(&extension, "/name")
    )
    .to_lowercase();

    let readme = read("README.md").to_lowercase();
    let linked: Vec<&str> = readme
        .split("itemname=")
        .skip(1)
        .map(|rest| {
            let end = rest
                .find(|c: char| !(c.is_ascii_alphanumeric() || "-_.".contains(c)))
                .unwrap_or(rest.len());
            &rest[..end]
        })
        .collect();
    assert_eq!(linked, [id.as_str()], "Marketplace links in README.md");

    for path in [
        ".github/workflows/publish.yml",
        ".github/workflows/ci.yml",
        "scripts/build-vscode-packages.mjs",
    ] {
        assert!(
            !read(path).to_lowercase().contains(&id),
            "{path} repeats the extension's identifier"
        );
    }
}

#[test]
fn every_extension_package_carries_the_program_and_the_licences() {
    let script = read("scripts/build-vscode-packages.mjs");
    let ignore = read(&format!("{EXTENSION}/.vscodeignore"));
    for file in [
        "LICENSE-MIT",
        "LICENSE-APACHE",
        "THIRD-PARTY-LICENSES.txt",
        "RUST-STANDARD-LIBRARY-LICENSES.html",
    ] {
        assert!(script.contains(&format!("'{file}'")), "script lacks {file}");
        assert!(
            ignore.lines().any(|line| line == format!("!{file}")),
            ".vscodeignore keeps {file} out of the package"
        );
    }
    // Platforms and binaries come from the list the npm packages are built from.
    assert!(script.contains("from './release-targets.mjs'"));
    assert!(script.contains("target.emulatedOn"));
}

#[test]
fn the_extension_is_published_apart_from_the_release_and_npm() {
    let package = publish_job("vscode-package");
    assert!(package.contains("node scripts/build-vscode-packages.mjs dist vscode-dist"));
    assert!(package.contains("runs-on: ubuntu-"), "packed on Linux");

    let marketplace = publish_job("vscode-marketplace");
    // The tag alone decides: no setting outside the repository has to be made first.
    assert!(!marketplace.contains("vars."));
    assert!(marketplace.contains("!contains(github.ref_name, '-')"));
    assert!(marketplace.contains("environment: vscode-marketplace"));
    assert!(marketplace.contains("id-token: write"));
    // `vsce` alone reports packages as published that the Marketplace loses.
    assert!(marketplace.contains("scripts/publish-vscode-packages.mjs ../../vscode-dist"));
    let script = read("scripts/publish-vscode-packages.mjs");
    assert!(script.contains("'vsce', 'publish', '--oidc', '--skip-duplicate'"));
    assert!(marketplace.contains("require('./package.json').preview"));
    for secret in ["secrets.", "--pat", "VSCE_PAT"] {
        assert!(!marketplace.contains(secret), "no stored token: {secret}");
        assert!(!script.contains(secret), "no stored token: {secret}");
    }

    let open_vsx = publish_job("open-vsx");
    assert!(open_vsx.contains("vars.PUBLISH_OPEN_VSX == 'true'"));
    assert!(open_vsx.contains("environment: open-vsx"));

    // A failure of the extension must leave the release and npm alone.
    for name in ["release", "npm"] {
        let needs = publish_job(name);
        let needs = needs.lines().find(|line| line.contains("needs:"));
        assert!(
            needs.is_some_and(|line| !line.contains("vscode") && !line.contains("open-vsx")),
            "{name} waits for the extension"
        );
    }
    // Every package installs its tools from the lockfile, without running install scripts.
    for name in ["vscode-package", "vscode-marketplace", "open-vsx"] {
        assert!(
            publish_job(name).contains("npm ci --ignore-scripts"),
            "{name}"
        );
    }
}

/// Started by hand on a branch, the publish workflow builds everything and publishes nothing.
#[test]
fn a_rehearsal_of_the_release_publishes_nothing() {
    assert_contains(".github/workflows/publish.yml", "\n  workflow_dispatch:\n");
    assert!(publish_job("release").contains("\n    if: github.ref_type == 'tag'\n"));
    for name in ["npm", "vscode-marketplace", "open-vsx"] {
        let job = publish_job(name);
        let needs = job.lines().find(|line| line.starts_with("    needs:"));
        assert!(
            needs.is_some_and(|line| line.contains("release")),
            "{name} runs without the release"
        );
        assert!(
            !job.contains("always()"),
            "{name} ignores a skipped release"
        );
    }
}
