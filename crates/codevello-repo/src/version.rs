//! Compares versions the way people number their releases.

use codevello_gitlab::complete::version_key;
use std::cmp::Ordering;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Version {
    pub numbers: Vec<u64>,
    /// What follows the dash of `2.0.0-rc.1`.
    pub pre: Option<String>,
    /// As the tag is written.
    pub tag: String,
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
        })
    }

    /// The version without the `v` some tags have in front.
    pub fn bare(&self) -> &str {
        self.tag.strip_prefix('v').unwrap_or(&self.tag)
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
        "~=" => not_below && shared(wanted.numbers.len().saturating_sub(1).max(1)),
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
