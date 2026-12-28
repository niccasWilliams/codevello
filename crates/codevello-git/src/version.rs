//! Versions as tags name them, and which one comes next.

use crate::error::GitError;
use crate::repo::Repo;
use std::collections::BTreeMap;

/// Commits looked at to suggest a version.
const MAX_COMMITS: &str = "--max-count=500";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Tag {
    pub name: String,
    pub commit: String,
    /// The tag itself, which is what a server compares: for a plain tag the commit.
    pub object: String,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Version {
    pub numbers: [u64; 3],
    /// A finished version comes after its previews.
    pub is_final: bool,
    preview: Vec<Part>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Part {
    Number(u64),
    Word(String),
}

/// Splits `sdk-v1.2.0-rc.1` into what stands in front and the version.
pub(crate) fn parse(tag: &str) -> Option<(&str, Version)> {
    let bytes = tag.as_bytes();
    let mut starts = (0..bytes.len()).filter(|&at| {
        bytes[at].is_ascii_digit()
            && (at == 0 || !(bytes[at - 1].is_ascii_digit() || bytes[at - 1] == b'.'))
    });
    starts.find_map(|at| Some((&tag[..at], numbered(&tag[at..])?)))
}

fn numbered(text: &str) -> Option<Version> {
    // What follows `+` says how it was built and does not count.
    let text = text.split('+').next()?;
    let (numbers, preview) = match text.split_once('-') {
        Some((numbers, preview)) => (numbers, Some(preview)),
        None => (text, None),
    };
    let mut parts = numbers.split('.').map(|part| {
        let is_number = !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
        is_number.then(|| part.parse::<u64>().ok()).flatten()
    });
    let numbers = [parts.next()??, parts.next()??, parts.next()??];
    if parts.next().is_some() || preview == Some("") {
        return None;
    }
    let part = |part: &str| match part.parse() {
        Ok(number) => Part::Number(number),
        Err(_) => Part::Word(part.to_owned()),
    };
    Some(Version {
        numbers,
        is_final: preview.is_none(),
        preview: preview.map_or_else(Vec::new, |text| text.split('.').map(part).collect()),
    })
}

/// What stands in front of most versions, and those versions, newest first.
pub(crate) fn series(tags: &[Tag]) -> Option<(String, Vec<(Version, &Tag)>)> {
    let mut by_prefix: BTreeMap<&str, Vec<(Version, &Tag)>> = BTreeMap::new();
    for tag in tags {
        if let Some((prefix, version)) = parse(&tag.name) {
            by_prefix.entry(prefix).or_default().push((version, tag));
        }
    }
    let (prefix, mut versions) = by_prefix.into_iter().max_by_key(|(_, all)| all.len())?;
    versions.sort_by(|a, b| b.0.cmp(&a.0));
    Some((prefix.to_owned(), versions))
}

/// The part the versions behind `prefix` belong to: `sdk` for `sdk/`, `sdk-v` and `sdk@`. Empty
/// for those of the whole repository.
pub(crate) fn part_of(prefix: &str) -> &str {
    let bare = prefix.strip_suffix('v').unwrap_or(prefix);
    match bare.strip_suffix(['/', '-', '@', '_']) {
        Some(part) => part,
        // `v1.0.0` itself, or a name such as `dev1.0.0` that says nothing.
        None if bare.is_empty() => "",
        None => prefix,
    }
}

pub(crate) async fn tags(repo: &Repo) -> Result<Vec<Tag>, GitError> {
    let format = "--format=%(refname:strip=2)%00%(objectname)%00%(*objectname)";
    let text = repo.ask(&["for-each-ref", format, "refs/tags"]).await?;
    let one = |line: &str| {
        let mut fields = line.split('\0');
        let (name, object) = (fields.next()?, fields.next()?);
        let commit = fields.next().filter(|commit| !commit.is_empty());
        Some(Tag {
            name: name.to_owned(),
            commit: commit.unwrap_or(object).to_owned(),
            object: object.to_owned(),
        })
    };
    Ok(text.lines().filter_map(one).collect())
}

/// The version `commit` should get, with the reason. `None` if there are no versions to go by.
pub(crate) async fn next(
    repo: &Repo,
    tags: &[Tag],
    commit: &str,
) -> Result<Option<(String, String)>, GitError> {
    let Some((prefix, versions)) = series(tags) else {
        return Ok(None);
    };
    let Some((newest, tag)) = versions.first() else {
        return Ok(None);
    };
    let [major, minor, patch] = newest.numbers;
    let name = |[a, b, c]: [u64; 3]| format!("{prefix}{a}.{b}.{c}");
    if !newest.is_final {
        let why = format!("`{}` was a preview of it.", tag.name);
        return Ok(Some((name(newest.numbers), why)));
    }
    let not = format!("^{}", tag.commit);
    let texts = repo
        .ask(&[
            "log",
            "--no-ext-diff",
            "-z",
            MAX_COMMITS,
            "--format=%B",
            commit,
            &not,
        ])
        .await?;
    let (mut breaks, mut adds) = (false, false);
    for text in texts.split('\0') {
        let subject = text.lines().next().unwrap_or_default();
        // `feat(api)!: words`, as many projects write.
        let kind = subject.split_once(':').map_or("", |(kind, _)| kind);
        breaks |= (kind.ends_with('!') && !kind.contains(' '))
            || text
                .lines()
                .any(|line| line.starts_with("BREAKING CHANGE:"));
        adds |= kind.split('(').next() == Some("feat") || kind == "feat!";
    }
    let after = format!("after `{}`", tag.name);
    Ok(Some(match (breaks, adds, major) {
        (true, _, 1..) => {
            let why = format!("A commit {after} says it breaks what others rely on.");
            (name([major + 1, 0, 0]), why)
        }
        (true, _, 0) | (_, true, _) => {
            let why = format!("A commit {after} adds something.");
            (name([major, minor + 1, 0]), why)
        }
        _ => (
            name([major, minor, patch + 1]),
            format!("The next small step {after}. Take a larger one if something was added or changed for others."),
        ),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_part_is_told_from_the_way_it_is_written() {
        for (prefix, part) in [
            ("", ""),
            ("v", ""),
            ("sdk/", "sdk"),
            ("sdk-v", "sdk"),
            ("a/b@", "a/b"),
        ] {
            assert_eq!(part_of(prefix), part, "{prefix}");
        }
    }

    #[test]
    fn versions_are_read_and_ordered() {
        let version = |tag| parse(tag).unwrap().1;
        assert_eq!(parse("sdk-v1.2.0").unwrap().0, "sdk-v");
        assert_eq!(parse("1.2.0").unwrap().0, "");
        assert!(version("1.10.0") > version("1.9.9"));
        assert!(version("1.0.0") > version("1.0.0-rc.10"));
        assert!(version("1.0.0-rc.10") > version("1.0.0-rc.2"));
        for none in [
            "v1",
            "1.2",
            "1.2.3.4",
            "nightly",
            "2024-01-02",
            "1.2.3-",
            "",
        ] {
            assert!(parse(none).is_none(), "{none}");
        }
    }
}
