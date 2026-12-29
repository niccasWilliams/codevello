//! Compares versions the way people number their releases.

use codevello_gitlab::complete::version_key;
use std::cmp::Ordering;
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Version {
    pub numbers: Vec<u64>,
    /// What follows the dash of `2.0.0-rc.1`.
    pub pre: Option<String>,
    /// As the tag is written.
    pub tag: String,
    /// Bytes of the tag before the version: 4 in `sdk/1.2.0`.
    before: usize,
}

impl Version {
    /// `None` for a name that is no version, such as `nightly`.
    pub fn parse(tag: &str) -> Option<Self> {
        let plain = tag.split('+').next().unwrap_or(tag);
        let (numbers, ..) = version_key(plain);
        let pre = plain.split_once('-').map(|(_, pre)| pre.to_owned());
        (!numbers.is_empty()).then(|| Self {
            numbers,
            pre,
            tag: tag.to_owned(),
            before: 0,
        })
    }

    /// Reads the tag of a part as well, such as `sdk/1.2.0`, `sdk-v1.2.0` or `@group/sdk@1.2.0`,
    /// and says of which part it is.
    pub fn of_tag(tag: &str) -> Option<(Option<&str>, Self)> {
        if let Some(version) = Self::parse(tag) {
            return Some((None, version));
        }
        let ends = tag.char_indices().filter(|(_, c)| "/@-".contains(*c));
        for (at, _) in ends {
            let (part, rest) = (&tag[..at], &tag[at + 1..]);
            // `sdk/v1` says less than a version, and in `build-2024` there is none.
            let version = Self::parse(rest).filter(|version| version.numbers.len() > 1);
            if let Some(version) = version.filter(|_| !part.is_empty()) {
                let whole = Self {
                    tag: tag.to_owned(),
                    before: at + 1,
                    ..version
                };
                return Some((Some(part), whole));
            }
        }
        None
    }

    /// The version without the part and the `v` some tags have in front.
    pub fn bare(&self) -> &str {
        let version = &self.tag[self.before..];
        version.strip_prefix('v').unwrap_or(version)
    }

    pub fn starts_with(&self, numbers: &[u64]) -> bool {
        self.numbers.starts_with(numbers)
    }

    fn number(&self, at: usize) -> u64 {
        self.numbers.get(at).copied().unwrap_or(0)
    }

    /// Whether somebody going from here to `to` has to expect that something breaks: the first
    /// number changes, or for `0.x` the second.
    pub fn is_major_jump(&self, to: &Self) -> bool {
        self.number(0) != to.number(0) || self.number(0) == 0 && self.number(1) != to.number(1)
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        let length = self.numbers.len().max(other.numbers.len());
        let numbers = (0..length).map(|at| self.number(at).cmp(&other.number(at)));
        let numbers = numbers.fold(Ordering::Equal, Ordering::then);
        let pre = || match (&self.pre, &other.pre) {
            (None, None) => Ordering::Equal,
            (None, _) => Ordering::Greater,
            (_, None) => Ordering::Less,
            (Some(one), Some(two)) => pre_releases(one, two),
        };
        // Of `1.4` and `1.4.0` the longer one says more. The tag makes the order complete.
        let length = || self.numbers.len().cmp(&other.numbers.len());
        numbers
            .then_with(pre)
            .then_with(length)
            .then_with(|| self.tag.cmp(&other.tag))
    }
}

fn pre_releases(one: &str, two: &str) -> Ordering {
    let (mut one, mut two) = (one.split('.'), two.split('.'));
    loop {
        let (a, b) = match (one.next(), two.next()) {
            (None, None) => return Ordering::Equal,
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(a), Some(b)) => (a, b),
        };
        let order = match (a.parse::<u64>(), b.parse::<u64>()) {
            (Ok(a), Ok(b)) => a.cmp(&b),
            (Ok(_), Err(_)) => Ordering::Less,
            (Err(_), Ok(_)) => Ordering::Greater,
            _ => a.cmp(b),
        };
        if order != Ordering::Equal {
            return order;
        }
    }
}

/// The versions among `tags`, newest first. A tag of one number, such as a date or a `v1` that
/// is moved along, counts only where there is nothing better.
pub(crate) fn versions_in(tags: &[String]) -> Vec<Version> {
    let mut versions: Vec<_> = tags.iter().filter_map(|tag| Version::parse(tag)).collect();
    if versions.iter().any(|version| version.numbers.len() > 1) {
        versions.retain(|version| version.numbers.len() > 1);
    }
    versions.sort_by(|a, b| b.cmp(a));
    versions
}

/// The versions of the parts of a repository, each newest first, by the name the tags use, in
/// lower case.
pub(crate) fn parts_in(tags: &[String]) -> BTreeMap<String, Vec<Version>> {
    let mut parts: BTreeMap<String, Vec<Version>> = BTreeMap::new();
    for tag in tags {
        if let Some((Some(part), version)) = Version::of_tag(tag) {
            parts.entry(part.to_lowercase()).or_default().push(version);
        }
    }
    for versions in parts.values_mut() {
        versions.sort_by(|a, b| b.cmp(a));
    }
    parts
}

/// Those of `versions` that somebody who uses `written` would want to hear of: pre-releases only
/// if one is in use.
pub(crate) fn offered<'a>(versions: &'a [Version], written: Option<&Version>) -> Vec<&'a Version> {
    let with_pre = written.is_some_and(|version| version.pre.is_some());
    let offered = versions.iter();
    offered
        .filter(|version| with_pre || version.pre.is_none())
        .collect()
}

/// Whether `spec` of a package, such as `^1.2` or `>=1,<2`, admits `version`. `None` if this
/// reader does not know how it is written.
pub(crate) fn admits(spec: &str, version: &Version) -> Option<bool> {
    let spec = spec.trim();
    if spec.is_empty() || spec == "*" {
        return Some(true);
    }
    if spec.contains("||") {
        return None;
    }
    // `>= 1.2 < 2` separates with blanks what others separate with commas.
    let mut clauses: Vec<String> = Vec::new();
    for part in spec.split([',', ' ']).filter(|part| !part.is_empty()) {
        match clauses.last_mut() {
            Some(last) if last.ends_with(['=', '<', '>', '~', '^', '!']) => last.push_str(part),
            _ => clauses.push(part.to_owned()),
        }
    }
    let mut all = true;
    for clause in clauses {
        all &= admits_one(&clause, version)?;
    }
    Some(all)
}

fn admits_one(clause: &str, version: &Version) -> Option<bool> {
    let at = clause
        .find(|c: char| !"=<>~^!".contains(c))
        .unwrap_or(clause.len());
    let (sign, text) = clause.split_at(at);
    let text = text.strip_prefix('v').unwrap_or(text);
    let wild = text.trim_end_matches(['*', 'x', 'X']).trim_end_matches('.');
    if wild.len() < text.len() {
        let known = if wild.is_empty() {
            Vec::new()
        } else {
            Version::parse(wild)?.numbers
        };
        let within = version.starts_with(&known);
        return match sign {
            "" | "=" | "==" | "~" | "^" => Some(within),
            "!=" => Some(!within),
            _ => None,
        };
    }
    let wanted = Version::parse(text)?;
    let same = version.numbers_equal(&wanted) && version.pre == wanted.pre;
    let not_below = same || *version > wanted;
    let shared = |count: usize| (0..count).all(|at| version.number(at) == wanted.number(at));
    Some(match sign {
        "" | "=" | "==" | "===" => same,
        "!=" => !same,
        ">=" => not_below,
        ">" => not_below && !same,
        "<" => !not_below,
        "<=" => !not_below || same,
        "~=" | "~>" => not_below && shared(wanted.numbers.len().saturating_sub(1).max(1)),
        "~" => not_below && shared(wanted.numbers.len().min(2)),
        "^" => {
            // The first number that is not zero may not change.
            let first = wanted.numbers.iter().position(|&number| number > 0);
            not_below && shared(first.unwrap_or(wanted.numbers.len() - 1) + 1)
        }
        _ => return None,
    })
}

impl Version {
    /// Compares two versions without what their tags look like: `v1.2` and `1.2.0` are the same.
    pub fn numbers_first(&self, other: &Self) -> Ordering {
        if self.numbers_equal(other) && self.pre == other.pre {
            Ordering::Equal
        } else {
            self.cmp(other)
        }
    }

    fn numbers_equal(&self, other: &Self) -> bool {
        let length = self.numbers.len().max(other.numbers.len());
        (0..length).all(|at| self.number(at) == other.number(at))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    #[test]
    fn releases_are_ordered_and_messy_tags_left_out() {
        let tags = [
            "1.9.0",
            "nightly",
            "v1.10.0",
            "2.0.0-rc.2",
            "2.0.0-rc.10",
            "v1",
            "20240115",
        ];
        let tags = tags.map(str::to_owned);
        let versions = versions_in(&tags);
        let names: Vec<_> = versions.iter().map(|v| v.tag.as_str()).collect();
        assert_eq!(names, ["2.0.0-rc.10", "2.0.0-rc.2", "v1.10.0", "1.9.0"]);
        let used = version("1.9.0");
        assert_eq!(offered(&versions, Some(&used))[0].tag, "v1.10.0");
        let used = version("2.0.0-rc.2");
        assert_eq!(offered(&versions, Some(&used))[0].tag, "2.0.0-rc.10");
    }

    #[test]
    fn a_part_has_versions_of_its_own() {
        for (tag, part, bare) in [
            ("sdk/1.2.0", "sdk", "1.2.0"),
            ("packages/sdk/v1.2.0-rc.1", "packages/sdk", "1.2.0-rc.1"),
            ("web-sdk-v1.2.0", "web-sdk", "1.2.0"),
            ("@group/sdk@2.0.0", "@group/sdk", "2.0.0"),
        ] {
            let (named, version) = Version::of_tag(tag).unwrap();
            assert_eq!((named, version.bare()), (Some(part), bare));
        }
        assert_eq!(Version::of_tag("1.2.0-rc.1").unwrap().0, None);
        for none in ["nightly", "build-2024", "sdk/v1", "-1.2.0", "a/b"] {
            assert!(Version::of_tag(none).is_none(), "{none}");
        }
        let tags = ["sdk/1.9.0", "1.0.0", "SDK/1.10.0", "cli/3.0.0"].map(str::to_owned);
        let parts = parts_in(&tags);
        assert_eq!(parts["sdk"][0].tag, "SDK/1.10.0");
        assert_eq!((parts.len(), versions_in(&tags).len()), (2, 1));
    }

    #[test]
    fn a_jump_is_major_where_something_may_break() {
        for (from, to, major) in [
            ("1.2.0", "1.9.0", false),
            ("1.2.0", "2.0.0", true),
            ("0.2.0", "0.3.0", true),
            ("0.2.0", "0.2.9", false),
        ] {
            assert_eq!(version(from).is_major_jump(&version(to)), major, "{from}");
        }
    }

    #[test]
    fn ranges_admit_what_the_package_managers_would() {
        for (spec, one, expected) in [
            ("^1.2.0", "1.9.0", Some(true)),
            ("^1.2.0", "2.0.0", Some(false)),
            ("^0.2.1", "0.3.0", Some(false)),
            ("^0.0.3", "0.0.4", Some(false)),
            ("~1.2", "1.2.9", Some(true)),
            ("~1.2.3", "1.3.0", Some(false)),
            ("~=1.2", "1.9", Some(true)),
            ("~> 1.2", "1.9.0", Some(true)),
            ("~> 1.2.3", "1.3.0", Some(false)),
            (">= 1.2, < 2.0.0", "2.0.0", Some(false)),
            ("~=1.2.3", "1.3.0", Some(false)),
            (">=1.2,<2", "1.9.0", Some(true)),
            (">= 1.2 < 2", "2.0.0", Some(false)),
            ("==1.2", "1.2.0", Some(true)),
            ("1.x", "1.4.0", Some(true)),
            ("==1.*", "2.0.0", Some(false)),
            ("*", "3.0.0", Some(true)),
            ("^1 || ^2", "2.0.0", None),
            ("latest", "2.0.0", None),
        ] {
            assert_eq!(admits(spec, &version(one)), expected, "{spec} {one}");
        }
    }
}
