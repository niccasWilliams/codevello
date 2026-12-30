//! What a tool is set to, said in a sentence. Only names and numbers that the file holds are
//! told; what a tool would do without a setting is not guessed.

use crate::model::tidy;
use crate::packages::Value;
use toml::de::{DeTable, DeValue};

const MAX_NAMED: usize = 6;
const MAX_WORD: usize = 60;

/// What is said about one table below `tool`.
pub(crate) struct Said {
    /// As the tool calls itself, or `None` for one that is not known here.
    pub name: Option<&'static str>,
    /// What it is for, in a few words.
    pub does: Option<&'static str>,
    pub clauses: Vec<String>,
    /// The settings the clauses are about, by their dotted name: a setting below one of them
    /// is told as well.
    pub told: Vec<String>,
}

const KNOWN: &[(&str, &str, &str)] = &[
    ("ruff", "Ruff", "finds mistakes and formats"),
    ("black", "Black", "formats"),
    ("isort", "isort", "sorts imports"),
    ("autopep8", "autopep8", "formats"),
    ("yapf", "YAPF", "formats"),
    ("mypy", "mypy", "checks types"),
    ("pyright", "Pyright", "checks types"),
    ("basedpyright", "basedpyright", "checks types"),
    ("ty", "ty", "checks types"),
    ("pytest", "pytest", "runs tests"),
    ("coverage", "Coverage.py", "measures what the tests reach"),
    ("pylint", "Pylint", "finds mistakes"),
    ("flake8", "Flake8", "finds mistakes"),
    ("bandit", "Bandit", "looks for known weaknesses"),
    ("codespell", "codespell", "checks spelling"),
    ("pydocstyle", "pydocstyle", "checks docstrings"),
    ("vulture", "Vulture", "finds code nobody uses"),
    ("deptry", "deptry", "compares imports with dependencies"),
    ("uv", "uv", "installs and locks"),
    ("poetry", "Poetry", "installs, locks and builds"),
    ("pdm", "PDM", "installs, locks and builds"),
    ("hatch", "Hatch", "builds and runs environments"),
    ("setuptools", "setuptools", "builds the package"),
    (
        "setuptools_scm",
        "setuptools-scm",
        "takes the version from Git",
    ),
    ("flit", "Flit", "builds the package"),
    ("maturin", "Maturin", "builds a package with Rust in it"),
    (
        "cibuildwheel",
        "cibuildwheel",
        "builds wheels for many systems",
    ),
    ("tox", "tox", "runs checks in environments of their own"),
    ("nox", "Nox", "runs checks in environments of their own"),
    ("poe", "Poe the Poet", "runs named tasks"),
    ("taskipy", "taskipy", "runs named tasks"),
    (
        "commitizen",
        "Commitizen",
        "counts versions from commit messages",
    ),
    (
        "semantic_release",
        "semantic-release",
        "makes releases from commit messages",
    ),
    ("bumpversion", "bump2version", "raises the version"),
    ("bumpver", "bumpver", "raises the version"),
    ("towncrier", "towncrier", "writes the changelog"),
    ("git-cliff", "git-cliff", "writes the changelog"),
    ("pip-tools", "pip-tools", "locks dependencies"),
    ("django-stubs", "django-stubs", "types for Django"),
    ("pydantic-mypy", "pydantic", "types for pydantic"),
];

struct Look<'t, 'a> {
    table: &'t DeTable<'a>,
    clauses: Vec<String>,
    told: Vec<String>,
}

fn plain(value: &DeValue) -> Option<String> {
    let text = match value {
        DeValue::String(text) => text.to_string(),
        DeValue::Integer(number) => number.to_string(),
        DeValue::Float(number) => number.to_string(),
        DeValue::Boolean(is) => is.to_string(),
        DeValue::Datetime(time) => time.to_string(),
        _ => return None,
    };
    Some(tidy(&text, MAX_WORD).replace('`', "'"))
}

/// `a`, `b` and 3 more.
pub(crate) fn some(names: &[String], quoted: bool) -> String {
    let shown = names.iter().take(MAX_NAMED).map(|name| {
        if quoted {
            format!("`{name}`")
        } else {
            name.clone()
        }
    });
    let mut text = shown.collect::<Vec<_>>().join(", ");
    if names.len() > MAX_NAMED {
        text = format!("{text} and {} more", names.len() - MAX_NAMED);
    }
    text
}

fn groups_word(groups: &[String]) -> &'static str {
    if groups.len() == 1 {
        "the group"
    } else {
        "the groups"
    }
}

fn count(number: usize, one: &str, many: &str) -> String {
    if number == 1 {
        format!("1 {one}")
    } else {
        format!("{number} {many}")
    }
}

/// `py311` as `3.11`.
fn python(target: &str) -> String {
    let digits = target.trim_start_matches("py");
    let is_short = digits.len() > 1 && digits.bytes().all(|byte| byte.is_ascii_digit());
    if target.starts_with("py") && is_short {
        format!("{}.{}", &digits[..1], &digits[1..])
    } else {
        target.to_owned()
    }
}

impl<'t, 'a> Look<'t, 'a> {
    /// The value at a dotted path. Looking at it counts as telling it.
    fn value(&mut self, path: &str) -> Option<&'t DeValue<'a>> {
        let mut table = self.table;
        let mut parts = path.split('.').peekable();
        while let Some(part) = parts.next() {
            let value: &'t Value<'a> = table.get(part)?;
            if parts.peek().is_none() {
                self.told.push(path.to_owned());
                return Some(value.get_ref());
            }
            table = value.get_ref().as_table()?;
        }
        None
    }

    /// The first of `paths` that is set.
    fn first(&mut self, paths: &[&str]) -> Option<&'t DeValue<'a>> {
        paths.iter().find_map(|path| self.value(path))
    }

    fn word(&mut self, paths: &[&str]) -> Option<String> {
        self.first(paths).and_then(plain)
    }

    fn is(&mut self, paths: &[&str]) -> bool {
        self.first(paths).and_then(DeValue::as_bool) == Some(true)
    }

    /// The entries of a list in the order they are written. One word alone is a list of one.
    fn list(&mut self, paths: &[&str]) -> Vec<String> {
        let mut all = Vec::new();
        for path in paths {
            match self.value(path) {
                Some(DeValue::Array(items)) => {
                    all.extend(items.iter().filter_map(|item| plain(item.get_ref())));
                }
                Some(value) => all.extend(plain(value)),
                None => {}
            }
        }
        all
    }

    /// How many entries a list or a table has.
    fn size(&mut self, paths: &[&str]) -> usize {
        let sizes = paths.iter().map(|path| match self.value(path) {
            Some(DeValue::Array(items)) => items.len(),
            Some(DeValue::Table(table)) => table.len(),
            _ => 0,
        });
        sizes.sum()
    }

    fn keys(&mut self, path: &str) -> Vec<String> {
        let table = self.value(path).and_then(DeValue::as_table);
        let mut keys: Vec<_> = (table.into_iter().flatten())
            .map(|(key, _)| (key.span().start, tidy(key.get_ref(), MAX_WORD)))
            .collect();
        keys.sort();
        keys.into_iter().map(|(_, key)| key).collect()
    }

    fn say(&mut self, clause: impl Into<String>) {
        self.clauses.push(clause.into());
    }
}

fn ruff(look: &mut Look) {
    if let Some(length) = look.word(&["line-length"]) {
        look.say(format!("lines up to {length} characters"));
    }
    if let Some(target) = look.word(&["target-version"]) {
        look.say(format!("written for Python {}", python(&target)));
    }
    let checked = look.list(&[
        "lint.select",
        "select",
        "lint.extend-select",
        "extend-select",
    ]);
    if checked.iter().any(|rule| rule == "ALL") {
        look.say("checks every rule");
    } else if !checked.is_empty() {
        look.say(format!("checks the rules {}", some(&checked, false)));
    }
    let left_out = look.list(&[
        "lint.ignore",
        "ignore",
        "lint.extend-ignore",
        "extend-ignore",
    ]);
    if !left_out.is_empty() {
        look.say(format!("leaves out {}", some(&left_out, false)));
    }
    let exceptions = look.size(&["lint.per-file-ignores", "per-file-ignores"]);
    if exceptions > 0 {
        look.say(format!(
            "{} with exceptions",
            count(exceptions, "path", "paths")
        ));
    }
    if let Some(quotes) = look.word(&["format.quote-style"]) {
        look.say(format!("formats with {quotes} quotes"));
    }
    if let Some(style) = look.word(&["lint.pydocstyle.convention"]) {
        look.say(format!("docstrings in the {style} style"));
    }
    let skipped = look.list(&["exclude", "extend-exclude"]);
    if !skipped.is_empty() {
        look.say(format!("skips {}", some(&skipped, true)));
    }
    if look.is(&["fix"]) {
        look.say("fixes what it can by itself");
    }
}

fn black(look: &mut Look) {
    if let Some(length) = look.word(&["line-length"]) {
        look.say(format!("lines up to {length} characters"));
    }
    let targets: Vec<_> = look.list(&["target-version"]);
    if !targets.is_empty() {
        let targets: Vec<_> = targets.iter().map(|target| python(target)).collect();
        look.say(format!("written for Python {}", some(&targets, false)));
    }
    if look.is(&["skip-string-normalization"]) {
        look.say("leaves quotes as they are");
    }
    if look.is(&["preview"]) {
        look.say("with the style that is still tried out");
    }
}

fn isort(look: &mut Look) {
    if let Some(profile) = look.word(&["profile"]) {
        look.say(format!("in the way of `{profile}`"));
    }
    if let Some(length) = look.word(&["line_length", "line-length"]) {
        look.say(format!("lines up to {length} characters"));
    }
    let own = look.list(&["known_first_party", "known-first-party"]);
    if !own.is_empty() {
        look.say(format!("takes {} for the project's own", some(&own, true)));
    }
}

fn mypy(look: &mut Look) {
    if look.is(&["strict"]) {
        look.say("strict");
    }
    if let Some(version) = look.word(&["python_version"]) {
        look.say(format!("for Python {version}"));
    }
    let checked = look.list(&["files", "packages", "modules"]);
    if !checked.is_empty() {
        look.say(format!("checks {}", some(&checked, true)));
    }
    if look.is(&["disallow_untyped_defs"]) {
        look.say("every function needs types");
    }
    if look.is(&["ignore_missing_imports"]) {
        look.say("imports without types are let through");
    }
    let plugins = look.list(&["plugins"]);
    if !plugins.is_empty() {
        look.say(format!("with the plugins {}", some(&plugins, true)));
    }
    let exceptions = look.size(&["overrides"]);
    if exceptions > 0 {
        look.say(format!(
            "{} for single modules",
            count(exceptions, "exception", "exceptions")
        ));
    }
}

fn pyright(look: &mut Look) {
    if let Some(mode) = look.word(&["typeCheckingMode"]) {
        look.say(format!("in the mode `{mode}`"));
    }
    if let Some(version) = look.word(&["pythonVersion"]) {
        look.say(format!("for Python {version}"));
    }
    let checked = look.list(&["include"]);
    if !checked.is_empty() {
        look.say(format!("checks {}", some(&checked, true)));
    }
    let skipped = look.list(&["exclude", "ignore"]);
    if !skipped.is_empty() {
        look.say(format!("skips {}", some(&skipped, true)));
    }
    let rules = look.table.iter().filter(|(key, _)| {
        let name: &str = key.get_ref();
        name.starts_with("report")
    });
    let rules = rules.count();
    if rules > 0 {
        look.say(format!("{} set one by one", count(rules, "rule", "rules")));
        look.told.push("report".to_owned());
    }
}

fn pytest(look: &mut Look) {
    // Older versions keep everything one table further in.
    let within = if look.table.contains_key("ini_options") {
        "ini_options."
    } else {
        ""
    };
    let at = |name: &str| format!("{within}{name}");
    let paths = look.list(&[at("testpaths").as_str()]);
    if !paths.is_empty() {
        look.say(format!("looks for tests in {}", some(&paths, true)));
    }
    let always = look.list(&[at("addopts").as_str()]);
    if !always.is_empty() {
        look.say(format!("always runs with `{}`", always.join(" ")));
    }
    if let Some(version) = look.word(&[at("minversion").as_str()]) {
        look.say(format!("needs pytest {version} or newer"));
    }
    let markers = look.size(&[at("markers").as_str()]);
    if markers > 0 {
        look.say(format!("names {}", count(markers, "marker", "markers")));
    }
    if let Some(mode) = look.word(&[at("asyncio_mode").as_str()]) {
        look.say(format!("async tests in the mode `{mode}`"));
    }
    let warnings = look.list(&[at("filterwarnings").as_str()]);
    if warnings.iter().any(|rule| rule == "error") {
        look.say("a warning counts as a failure");
    } else if !warnings.is_empty() {
        look.say(format!(
            "{} for warnings",
            count(warnings.len(), "rule", "rules")
        ));
    }
    let added = look.list(&[at("pythonpath").as_str()]);
    if !added.is_empty() {
        look.say(format!("imports from {} as well", some(&added, true)));
    }
    if look.is(&[at("xfail_strict").as_str()]) {
        look.say("a test that passes against expectation fails");
    }
}

fn coverage(look: &mut Look) {
    let measured = look.list(&["run.source", "run.source_pkgs"]);
    if !measured.is_empty() {
        look.say(format!("measures {}", some(&measured, true)));
    }
    if look.is(&["run.branch"]) {
        look.say("counts branches too");
    }
    let skipped = look.size(&["run.omit", "report.omit"]);
    if skipped > 0 {
        look.say(format!("leaves out {}", count(skipped, "path", "paths")));
    }
    if let Some(least) = look.word(&["report.fail_under"]) {
        look.say(format!("fails below {least} percent"));
    }
    let excused = look.size(&["report.exclude_lines", "report.exclude_also"]);
    if excused > 0 {
        look.say(format!(
            "{} of lines that need no test",
            count(excused, "kind", "kinds")
        ));
    }
}

fn uv(look: &mut Look) {
    if look.first(&["package"]).and_then(DeValue::as_bool) == Some(false) {
        look.say("the project itself is not installed as a package");
    }
    if let Some(version) = look.word(&["required-version"]) {
        look.say(format!("needs uv `{version}`"));
    }
    let groups = look.list(&["default-groups"]);
    if !groups.is_empty() {
        look.say(format!(
            "installs {} {} without being asked",
            groups_word(&groups),
            some(&groups, true)
        ));
    }
    let members = look.list(&["workspace.members"]);
    if !members.is_empty() {
        look.say(format!("a workspace of {}", some(&members, true)));
    }
    let elsewhere = look.size(&["sources"]);
    if elsewhere > 0 {
        look.say(format!(
            "{} from a place of {} own",
            count(elsewhere, "package", "packages"),
            if elsewhere == 1 { "its" } else { "their" }
        ));
    }
    let indexes = look.size(&["index"]);
    if indexes > 0 {
        look.say(count(indexes, "index", "indexes"));
    }
    if let Some(resolution) = look.word(&["resolution"]) {
        look.say(format!("resolves to `{resolution}`"));
    }
    if let Some(day) = look.word(&["exclude-newer"]) {
        look.say(format!("takes nothing released after {day}"));
    }
    let narrowed = look.size(&["constraint-dependencies"]);
    if narrowed > 0 {
        look.say(format!(
            "{} for what others bring along",
            count(narrowed, "constraint", "constraints")
        ));
    }
    let replaced = look.size(&["override-dependencies"]);
    if replaced > 0 {
        look.say(format!(
            "{} overruled",
            count(replaced, "version", "versions")
        ));
    }
    // Told with the dependencies and the sources.
    look.told
        .extend(["dev-dependencies", "index-url", "extra-index-url"].map(str::to_owned));
}

fn poetry(look: &mut Look) {
    if look.first(&["package-mode"]).and_then(DeValue::as_bool) == Some(false) {
        look.say("the project itself is not installed as a package");
    }
    if let Some(version) = look.word(&["requires-poetry"]) {
        look.say(format!("needs Poetry `{version}`"));
    }
    let packed = look.size(&["packages"]);
    if packed > 0 {
        look.say(format!(
            "packs {}",
            count(packed, "named folder", "named folders")
        ));
    }
    let groups = look.keys("group");
    if !groups.is_empty() {
        look.say(format!("{} {}", groups_word(&groups), some(&groups, true)));
    }
    let sources = look.size(&["source"]);
    if sources > 0 {
        look.say(count(sources, "source", "sources"));
    }
    let told = [
        "name",
        "version",
        "description",
        "authors",
        "maintainers",
        "license",
        "readme",
        "homepage",
        "repository",
        "documentation",
        "keywords",
        "classifiers",
        "dependencies",
        "dev-dependencies",
        "extras",
        "scripts",
        "plugins",
        "urls",
    ];
    look.told.extend(told.map(str::to_owned));
}

fn hatch(look: &mut Look) {
    if let Some(path) = look.word(&["version.path"]) {
        look.say(format!("reads the version from `{path}`"));
    } else if let Some(source) = look.word(&["version.source"]) {
        look.say(format!("takes the version from `{source}`"));
    }
    let packed = look.list(&[
        "build.targets.wheel.packages",
        "build.targets.wheel.include",
    ]);
    if !packed.is_empty() {
        look.say(format!("the wheel holds {}", some(&packed, true)));
    }
    let shipped = look.list(&["build.targets.sdist.include"]);
    if !shipped.is_empty() {
        look.say(format!("the source archive holds {}", some(&shipped, true)));
    }
    let environments = look.keys("envs");
    if !environments.is_empty() {
        look.say(format!("the environments {}", some(&environments, true)));
    }
    if look.is(&["metadata.allow-direct-references"]) {
        look.say("dependencies may name an address");
    }
}

fn pdm(look: &mut Look) {
    match look.word(&["version.source"]).as_deref() {
        Some("scm") => look.say("takes the version from Git tags"),
        Some("file") => {
            if let Some(path) = look.word(&["version.path"]) {
                look.say(format!("reads the version from `{path}`"));
            }
        }
        _ => {}
    }
    if look.first(&["distribution"]).and_then(DeValue::as_bool) == Some(false) {
        look.say("the project itself is not installed as a package");
    }
    let packed = look.list(&["build.includes"]);
    if !packed.is_empty() {
        look.say(format!("packs {}", some(&packed, true)));
    }
    let groups = look.keys("dev-dependencies");
    if !groups.is_empty() {
        look.say(format!("{} {}", groups_word(&groups), some(&groups, true)));
    }
    let sources = look.size(&["source"]);
    if sources > 0 {
        look.say(count(sources, "source", "sources"));
    }
    look.told.push("scripts".to_owned());
}

fn setuptools(look: &mut Look) {
    let found = look.list(&["packages.find.where"]);
    let named = look.list(&["packages", "py-modules"]);
    if !found.is_empty() {
        look.say(format!("looks for packages in {}", some(&found, true)));
    } else if !named.is_empty() {
        look.say(format!("packs {}", some(&named, true)));
    }
    if let Some(attribute) = look.word(&["dynamic.version.attr"]) {
        look.say(format!("reads the version from `{attribute}`"));
    } else if let Some(file) = look.word(&["dynamic.version.file"]) {
        look.say(format!("reads the version from `{file}`"));
    }
    let data = look.size(&["package-data"]);
    if data > 0 {
        look.say(format!(
            "{} with data files",
            count(data, "package", "packages")
        ));
    }
}

fn setuptools_scm(look: &mut Look) {
    look.say("the version comes from Git tags");
    if let Some(file) = look.word(&["version_file", "write_to"]) {
        look.say(format!("and is written to `{file}`"));
    }
    if let Some(version) = look.word(&["fallback_version"]) {
        look.say(format!("`{version}` where there is no Git"));
    }
}

fn tox(look: &mut Look) {
    let environments = look.list(&["env_list", "envlist"]);
    if !environments.is_empty() {
        look.say(format!("the environments {}", some(&environments, true)));
    }
    if look.first(&["legacy_tox_ini"]).is_some() {
        look.say("kept as one text in the form of `tox.ini`");
    }
}

fn commitizen(look: &mut Look) {
    if let Some(rules) = look.word(&["name"]) {
        look.say(format!("by the rules `{rules}`"));
    }
    if let Some(provider) = look.word(&["version_provider"]) {
        look.say(format!("the version is kept by `{provider}`"));
    } else if let Some(version) = look.word(&["version"]) {
        look.say(format!("the version is {version}"));
    }
    if let Some(form) = look.word(&["tag_format"]) {
        look.say(format!("tags are written `{form}`"));
    }
    if look.is(&["update_changelog_on_bump"]) {
        look.say("writes the changelog with every version");
    }
}

/// Named tasks are told as commands, so here only their number is.
fn tasks(look: &mut Look) {
    let tasks = look.size(&["tasks"]);
    if tasks > 0 {
        look.say(count(tasks, "task", "tasks"));
    }
}

/// What `table`, the one below `tool.<key>`, says.
pub(crate) fn said(key: &str, table: &DeTable) -> Said {
    let known = KNOWN.iter().find(|(known, ..)| *known == key);
    let mut look = Look {
        table,
        clauses: Vec::new(),
        told: Vec::new(),
    };
    match key {
        "ruff" => ruff(&mut look),
        "black" => black(&mut look),
        "isort" => isort(&mut look),
        "mypy" => mypy(&mut look),
        "pyright" | "basedpyright" => pyright(&mut look),
        "pytest" => pytest(&mut look),
        "coverage" => coverage(&mut look),
        "uv" => uv(&mut look),
        "poetry" => poetry(&mut look),
        "hatch" => hatch(&mut look),
        "pdm" => pdm(&mut look),
        "setuptools" => setuptools(&mut look),
        "setuptools_scm" => setuptools_scm(&mut look),
        "tox" => tox(&mut look),
        "commitizen" => commitizen(&mut look),
        "poe" | "taskipy" => tasks(&mut look),
        _ => {}
    }
    Said {
        name: known.map(|(_, name, _)| *name),
        does: known.map(|(_, _, does)| *does),
        clauses: look.clauses,
        told: look.told,
    }
}

/// The clauses as one sentence.
pub(crate) fn sentence(clauses: &[String]) -> String {
    let mut text = clauses.join("; ");
    if let Some(first) = text.chars().next() {
        text.replace_range(..first.len_utf8(), &first.to_uppercase().to_string());
        text.push('.');
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(key: &str, text: &str) -> (String, Vec<String>) {
        let document = DeTable::parse(text).unwrap();
        let said = said(key, document.get_ref());
        (sentence(&said.clauses), said.told)
    }

    #[test]
    fn the_settings_of_a_tool_are_one_sentence() {
        let (ruff, told) = of(
            "ruff",
            "line-length = 120\ntarget-version = 'py311'\nsrc = ['src']\n[lint]\nselect = ['E', 'F', 'I']\nignore = ['E501']\n[lint.per-file-ignores]\n'tests/*' = ['S101']\n[format]\nquote-style = 'double'\n",
        );
        assert_eq!(
            ruff,
            "Lines up to 120 characters; written for Python 3.11; checks the rules E, F, I; leaves out E501; 1 path with exceptions; formats with double quotes."
        );
        assert!(!told.contains(&"src".to_owned()), "not told: {told:?}");
        let (pytest, _) = of(
            "pytest",
            "[ini_options]\ntestpaths = ['tests']\naddopts = '-q --strict-markers'\nminversion = '8.0'\nmarkers = ['slow: takes long', 'db']\nfilterwarnings = ['error']\n",
        );
        assert_eq!(
            pytest,
            "Looks for tests in `tests`; always runs with `-q --strict-markers`; needs pytest 8.0 or newer; names 2 markers; a warning counts as a failure."
        );
        let (mypy, _) = of(
            "mypy",
            "strict = true\npython_version = '3.11'\nfiles = ['src']\n[[overrides]]\nmodule = 'x.*'\nignore_missing_imports = true\n",
        );
        assert_eq!(
            mypy,
            "Strict; for Python 3.11; checks `src`; 1 exception for single modules."
        );
        let (coverage, _) = of(
            "coverage",
            "[run]\nsource = ['src']\nbranch = true\n[report]\nfail_under = 85\n",
        );
        assert_eq!(
            coverage,
            "Measures `src`; counts branches too; fails below 85 percent."
        );
        let (hatch, _) = of(
            "hatch",
            "[version]\npath = 'src/shop/__about__.py'\n[build.targets.wheel]\npackages = ['src/shop']\n[envs.docs]\ndependencies = ['mkdocs']\n",
        );
        assert_eq!(
            hatch,
            "Reads the version from `src/shop/__about__.py`; the wheel holds `src/shop`; the environments `docs`."
        );
    }

    #[test]
    fn a_tool_nobody_knows_says_nothing_it_was_not_told() {
        let document = DeTable::parse("level = 3\n").unwrap();
        let said = said("acme", document.get_ref());
        assert!(said.name.is_none() && said.clauses.is_empty() && said.told.is_empty());
        assert_eq!(sentence(&said.clauses), "");
    }
}
