//! Changes one version where it is written, and nothing around it.

use crate::environment::Environment;
use crate::index::Snapshot;
use crate::model::{join, tidy};
use crate::pipeline::whole_name;
use crate::plan::{editable, replace, Plan, Step};
use crate::uses::{judge, listed, Edit, Raw, Target, UseKind};
use crate::version::Version;
use crate::Error;
use codevello_gitlab::git::RefKind;
use codevello_gitlab::view::redacted;

const MAX_LENGTH: usize = 300;
const MAX_SHOWN: usize = 5;

/// What to change, and into what.
#[derive(Debug, Clone)]
pub struct NewVersion {
    /// The id of a [`crate::VersionUse`].
    pub usage: String,
    pub to: To,
}

#[derive(Debug, Clone)]
pub enum To {
    Version(String),
    /// Another image altogether, with its registry and tag.
    Image(String),
}

/// Whether `text` can stand in a file as it is: nothing in it ends a value or starts another.
pub(crate) fn check(text: &str, kind: UseKind) -> Result<(), Error> {
    let more = if kind == UseKind::Image {
        "._+-/:@"
    } else {
        "._+-/~"
    };
    let is_plain = !text.is_empty()
        && text.len() <= MAX_LENGTH
        && !text.starts_with(['-', '/', ':', '@'])
        && !text.ends_with([':', '/'])
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || more.contains(c));
    if is_plain && redacted(text) == text {
        return Ok(());
    }
    let shown = tidy(text, 80);
    Err(Error::Invalid(format!(
        "`{shown}` is no version that can be written here. Use letters, digits and `.`, `-`, `_` or `/`."
    )))
}

/// Whether YAML would take the text for a number or a word of its own when it has no quotes:
/// `1.10` would become `1.1`.
pub(crate) fn needs_quotes(text: &str) -> bool {
    let words = [
        "true", "false", "yes", "no", "on", "off", "null", "~", "y", "n",
    ];
    text.parse::<f64>().is_ok()
        || text.starts_with("0x")
        || text.starts_with("0o")
        || text
            .chars()
            .all(|c| c.is_ascii_digit() || "_.+-".contains(c))
            && !is_release(text)
        || words.contains(&text.to_ascii_lowercase().as_str())
}

fn is_release(text: &str) -> bool {
    text.split('.').count() > 2
}

fn new_text(edit: &Edit, to: &str) -> String {
    if edit.quote && needs_quotes(to) {
        return format!("'{to}'");
    }
    let before = if to.starts_with("sha256:") {
        "@"
    } else {
        &edit.before
    };
    format!("{before}{to}{}", edit.after)
}

/// The lines a change touches, as they are and as they will be.
fn lines(text: &str, edit: &Edit, new: &str) -> String {
    let start = text[..edit.range.start].rfind('\n').map_or(0, |at| at + 1);
    let end = text[edit.range.end..]
        .find('\n')
        .map_or(text.len(), |at| edit.range.end + at);
    let after = format!(
        "{}{new}{}",
        &text[start..edit.range.start],
        &text[edit.range.end..end]
    );
    let marked = |sign: &str, text: &str| {
        let lines = text
            .lines()
            .map(|line| format!("{sign} {}", redacted(line)));
        lines.collect::<Vec<_>>().join("\n")
    };
    format!(
        "{}\n{}",
        marked("-", &text[start..end]),
        marked("+", &after)
    )
}

/// Whether the place still holds what was read there.
fn fits(text: &str, edit: &Edit, raw: &Raw, is_whole: bool) -> bool {
    let Some(there) = text.get(edit.range.clone()) else {
        return false;
    };
    if is_whole {
        return there == whole_name(raw);
    }
    match &raw.written {
        Some(written) => {
            let there = there.trim_start_matches([':', '@']);
            !there.is_empty() && written.contains(there)
        }
        None => there.is_empty(),
    }
}

/// What will be done, in a sentence.
fn in_words(raw: &Raw, to: &str, is_whole: bool) -> String {
    let place = format!("{}, line {}", raw.path, raw.line);
    match (&raw.written, is_whole) {
        (_, true) => format!(
            "Take the image `{to}` instead of `{}` in {place}.",
            whole_name(raw)
        ),
        (Some(written), _) => format!("Change `{written}` to `{to}` in {place}."),
        (None, _) => format!("Fix the version to `{to}` in {place}. Nothing is written there now."),
    }
}

/// The version the way a constraint has it: `~> 3.90` becomes `~> 4.12` and not `~> 4.12.0`, which
/// would admit far less than before.
fn as_written(raw: &Raw, to: &str) -> String {
    let is_constraint = matches!(raw.target, Target::Module { .. } | Target::Provider { .. });
    if !is_constraint {
        return to.to_owned();
    }
    let to = to.strip_prefix('v').unwrap_or(to);
    let written = raw.written.as_deref().unwrap_or_default();
    match written.trim().strip_prefix("~>") {
        Some(range) if !to.contains(['-', '+']) => {
            let parts = to.split('.').take(range.trim().split('.').count());
            parts.collect::<Vec<_>>().join(".")
        }
        _ => to.to_owned(),
    }
}

/// Prepares another version for one use of the repository of `snapshot`.
pub fn change_version(
    snapshot: &Snapshot,
    environment: &Environment,
    wanted: &NewVersion,
) -> Result<Plan, Error> {
    let own = &snapshot.own;
    let uses = listed(snapshot, own);
    let found = uses.iter().find(|(id, _)| *id == wanted.usage);
    let Some((_, raw)) = found.filter(|(_, raw)| raw.kind != UseKind::Trigger) else {
        return Err(Error::Changed(
            "This place is no longer as it was shown. Look at the versions again.".to_owned(),
        ));
    };
    let (edit, to) = match &wanted.to {
        To::Version(to) => (raw.edit.clone(), to),
        To::Image(_) if raw.kind != UseKind::Image => {
            return Err(Error::Invalid(
                "Only an image can become another image.".to_owned(),
            ));
        }
        To::Image(image) => (raw.whole.clone().map(Edit::replace), image),
    };
    let is_whole = matches!(wanted.to, To::Image(_));
    check(to, raw.kind)?;
    let to = &as_written(raw, to);
    let path = join(&own.root, &raw.path);
    let text = editable(&own.root, &path)?;
    let name = &raw.name;
    let place = format!("{}, line {}", raw.path, raw.line);
    let written = raw.written.clone().unwrap_or_default();
    let mut blocked = None;
    let mut changed = None;
    match edit {
        None => {
            blocked = Some(format!(
                "The version is written in a way that has to be changed by hand: {place}."
            ));
        }
        Some(edit) if !fits(&text, &edit, raw, is_whole) => {
            return Err(Error::Changed(format!(
                "{} was changed since you looked. Look at the versions again.",
                raw.path
            )));
        }
        Some(edit) => {
            let new = new_text(&edit, to);
            if text[edit.range.clone()] == new {
                blocked = Some(format!("`{to}` is written there already."));
            }
            changed = Some((edit, new));
        }
    }
    let detail = changed.as_ref().map(|(edit, new)| lines(&text, edit, new));
    let step = in_words(raw, to, is_whole);
    let warnings = if is_whole {
        image_warnings(environment, to)
    } else {
        let mut warnings = warnings(snapshot, raw, to);
        if raw.kind == UseKind::Image && environment.rules.forbids_image(name) {
            warnings.extend(image_warnings(environment, name));
        }
        warnings.extend(elsewhere(&uses, raw));
        warnings
    };
    let undo = if written.is_empty() {
        "Take the change back in Git.".to_owned()
    } else {
        format!("Change it back to `{written}`, or take the change back in Git.")
    };
    let (root, shown, to) = (own.root.clone(), raw.path.clone(), to.clone());
    Ok(Plan {
        title: if is_whole {
            format!("Replace the image {name}")
        } else {
            format!("Change the version of {name}")
        },
        steps: vec![Step { text: step, detail }],
        warnings,
        blocked,
        undo: Some(undo),
        button: format!("Change to {}", tidy(&to, 40)),
        run: Box::new(move || {
            let Some((edit, new)) = changed else {
                return Err(Error::Blocked("There is nothing to change.".to_owned()));
            };
            if editable(&root, &path)? != text {
                return Err(Error::Changed(format!(
                    "{shown} was changed since you looked. Look at the change again."
                )));
            }
            let mut after = text;
            after.replace_range(edit.range, &new);
            replace(&path, &after).map_err(|error| Error::File {
                doing: "write",
                path: path.clone(),
                error,
            })?;
            Ok(format!("{shown} now names `{to}`."))
        }),
    })
}

fn image_warnings(environment: &Environment, image: &str) -> Vec<String> {
    let mut warnings = Vec::new();
    if environment.rules.forbids_image(image) {
        warnings.push(format!(
            "`{image}` is out of reach for jobs here, as your rules have it."
        ));
    }
    warnings
}

/// The version in what is written: the `1.2.0` of `^1.2.0`.
fn version_of(raw: &Raw) -> Option<Version> {
    let written = raw.written.as_deref()?;
    let is_package = !matches!(
        raw.target,
        Target::Component { .. } | Target::Project { .. } | Target::Image { .. }
    );
    let bare = if is_package {
        written.trim_start_matches(|c: char| !c.is_ascii_digit())
    } else {
        written
    };
    Version::of_tag(bare).map(|(_, version)| version)
}

fn warnings(snapshot: &Snapshot, raw: &Raw, to: &str) -> Vec<String> {
    let own = &snapshot.own;
    let mut warnings = Vec::new();
    let target = snapshot.target(own, raw);
    let label = target.map(crate::Facts::label).unwrap_or_default();
    let judged = judge(snapshot, own, raw);
    match (&raw.target, target) {
        (Target::Image { address }, _) => {
            if !snapshot.image_tags(address).iter().any(|tag| tag == to) {
                warnings.push(format!("No repository on this machine uses `{to}` of this image, and no registry was asked whether it exists."));
            }
            if raw
                .written
                .as_ref()
                .is_some_and(|tag| tag.contains("sha256:"))
                && !to.contains("sha256:")
            {
                warnings.push(
                    "The digest goes away. From then on the image can change behind its tag."
                        .to_owned(),
                );
            }
        }
        (Target::Package { .. }, Some(_)) => {
            if !judged.available.iter().any(|known| known == to) {
                warnings.push(format!("Your local copy of `{label}` has no tag for `{to}`. Fetch there to be sure, or check the package index."));
            }
        }
        (Target::Provider { .. }, _) => {
            if !judged.available.iter().any(|known| known.starts_with(to)) {
                warnings.push(format!("No repository on this machine uses `{to}` of this provider, and no registry was asked whether it exists."));
            }
        }
        (Target::Module { .. }, Some(_)) => {
            if !judged.available.iter().any(|known| known.starts_with(to)) {
                warnings.push(format!("Your local copy of `{label}` has no tag for `{to}`. Fetch there to be sure, or look at the registry."));
            }
        }
        (_, Some(target)) => warnings.extend(reference_warning(target, raw, to, &label)),
        (_, None) => warnings.push(format!(
            "There is no local copy of `{}`, so nobody checked whether `{to}` exists.",
            raw.name
        )),
    }
    if let (Some(from), Some(to)) = (
        version_of(raw),
        Version::of_tag(to).map(|(_, version)| version),
    ) {
        if from.is_major_jump(&to) {
            warnings.push(format!(
                "From `{}` to `{}` is a major step. Read what changed there before you go on.",
                from.tag, to.tag
            ));
        } else if to < from {
            warnings.push(format!("`{}` is older than `{}`.", to.tag, from.tag));
        }
        if to.pre.is_some() && from.pre.is_none() {
            warnings.push(format!("`{}` is a pre-release.", to.tag));
        }
    }
    let folder = raw.path.rsplit_once('/').map_or("", |(folder, _)| folder);
    let beside = |lock: &&String| {
        let at = lock.rsplit_once('/').map_or("", |(folder, _)| folder);
        at.is_empty() || at == folder
    };
    if let Some(held) = raw.lock.as_ref().and_then(|lock| lock.held.as_ref()) {
        warnings.push(format!("The lock file still holds `{held}`. Run `terraform init -upgrade` in that folder afterwards, and commit the lock file."));
    }
    if raw.kind == UseKind::Package {
        if let Some(lock) = own.lock_files.iter().find(beside) {
            warnings.push(format!("`{lock}` still has the earlier version. Update it with your package manager afterwards."));
        }
    }
    warnings
}

fn reference_warning(target: &crate::Facts, raw: &Raw, to: &str, label: &str) -> Option<String> {
    let git = &target.repo.as_ref()?.git;
    let is_component = matches!(raw.target, Target::Component { .. });
    if is_component && to == "~latest" {
        return Some("`~latest` moves on with every release. Your pipeline can change without you changing it.".to_owned());
    }
    match git.resolve(to) {
        Some(found) if found.kind == RefKind::Branch => Some(format!(
            "`{to}` is a branch and moves on. Your pipeline can change without you changing it."
        )),
        Some(found) if found.kind == RefKind::Commit && git.files(&found.commit).is_err() => {
            Some(format!("Your local copy of `{label}` does not have this commit. Fetch there first to be sure."))
        }
        Some(_) => None,
        None => {
            let start: Option<Vec<u64>> = to.split('.').map(|part| part.parse().ok()).collect();
            let start = start.filter(|numbers| is_component && numbers.len() < 3);
            let mut versions = target.versions.iter();
            let known = start.is_some_and(|start| versions.any(|one| one.starts_with(&start)));
            (!known).then(|| format!("Your local copy of `{label}` has no `{to}`. Fetch there first to be sure: without it the pipeline cannot start."))
        }
    }
}

/// Other places with the same thing, which keep their version.
fn elsewhere(uses: &[(String, &Raw)], raw: &Raw) -> Option<String> {
    let project = raw.target.project();
    let others = uses.iter().filter(|(_, other)| {
        let same = other.target == raw.target
            || project.is_some() && raw.kind == other.kind && other.target.project() == project;
        same && (&other.path, other.line) != (&raw.path, raw.line)
    });
    let places: Vec<_> = others
        .map(|(_, other)| format!("{}, line {}", other.path, other.line))
        .collect();
    if places.is_empty() {
        return None;
    }
    let more = places.len().saturating_sub(MAX_SHOWN);
    let mut shown = places[..places.len().min(MAX_SHOWN)].join("; ");
    if more > 0 {
        shown = format!("{shown} and {more} more");
    }
    Some(format!(
        "The same is named elsewhere and keeps its version there: {shown}."
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_never_changes_what_is_around_it() {
        for bad in [
            "", "1 #", "1\n- x", "'1'", "a: b", "$X", "-x", "1]", "../x\\", "a,b",
        ] {
            assert!(check(bad, UseKind::Include).is_err(), "{bad:?}");
        }
        for good in ["1.2.0", "feature/x", "~latest", "1.0+b5"] {
            assert!(check(good, UseKind::Component).is_ok(), "{good}");
        }
        assert!(check("host.example.com:5000/a:1@sha256:ab", UseKind::Image).is_ok());
    }

    #[test]
    fn what_yaml_would_misread_gets_quotes() {
        for text in ["1.10", "2", "1e5", "0x10", "no", "12345678"] {
            assert!(needs_quotes(text), "{text}");
        }
        for text in ["1.2.0", "v1.10", "main", "~latest"] {
            assert!(!needs_quotes(text), "{text}");
        }
    }
}
