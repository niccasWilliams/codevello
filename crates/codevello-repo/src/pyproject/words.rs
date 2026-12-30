//! What a constraint on a version lets in, in words.

use crate::model::tidy;
use regex::Regex;
use serde::Serialize;
use std::sync::LazyLock;

/// How firmly a dependency is held.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Held {
    /// One version, until somebody changes the file.
    Fixed,
    /// A range with an end: new versions come in up to there.
    Bounded,
    /// No end: whatever is newest when it is resolved.
    Open,
    /// Nothing is said about the version.
    Any,
    /// It comes from a place of its own, such as a folder, where no constraint decides.
    Elsewhere,
    /// Written in a way that is not understood here.
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Meaning {
    pub held: Held,
    pub words: String,
}

impl Meaning {
    fn new(held: Held, words: impl Into<String>) -> Self {
        let words = words.into();
        Self { held, words }
    }
}

/// Whose rules a constraint follows: `^1.2` means something to Poetry and nothing to pip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Rules {
    Python,
    Poetry,
}

#[derive(Default)]
struct Range {
    exact: Option<String>,
    family: Option<String>,
    lower: Option<String>,
    upper: Option<String>,
    not: Vec<String>,
    is_any: bool,
}

fn numbers(version: &str) -> Vec<u64> {
    let digits = version.trim_start_matches('v').split('.');
    digits.map_while(|part| part.parse().ok()).collect()
}

fn dotted(numbers: &[u64]) -> String {
    let parts: Vec<String> = numbers.iter().map(ToString::to_string).collect();
    parts.join(".")
}

/// The first version that `~=1.4.2` or `~1.4.2` no longer lets in: `1.5`.
fn after_last_but_one(version: &str) -> Option<String> {
    let mut numbers = numbers(version);
    if numbers.len() > 1 {
        numbers.pop();
    }
    *numbers.last_mut()? += 1;
    Some(dotted(&numbers))
}

/// The same for `^1.4.2`, which holds the first part that is not zero: `2`, and `0.5` for `^0.4.2`.
fn after_caret(version: &str) -> Option<String> {
    let mut numbers = numbers(version);
    let at = numbers.iter().position(|number| *number > 0);
    numbers.truncate(at.map_or(numbers.len(), |at| at + 1));
    *numbers.last_mut()? += 1;
    Some(dotted(&numbers))
}

fn clause(range: &mut Range, operator: &str, version: &str, rules: Rules) -> Option<()> {
    let shown = tidy(version, 40);
    match operator {
        "" | "=" | "==" | "===" if version == "*" => range.is_any = true,
        "" | "=" | "==" | "===" if version.ends_with(".*") => {
            range.family = Some(shown.trim_end_matches(".*").to_owned());
        }
        "==" | "===" => range.exact = Some(shown),
        "" | "=" if rules == Rules::Poetry => range.exact = Some(shown),
        "~=" => {
            range.upper = Some(format!("below {}", after_last_but_one(version)?));
            range.lower = Some(format!("{shown} or newer"));
        }
        "^" if rules == Rules::Poetry => {
            range.upper = Some(format!("below {}", after_caret(version)?));
            range.lower = Some(format!("{shown} or newer"));
        }
        "~" if rules == Rules::Poetry => {
            // `~1.2.3` and `~1.2` both stay below 1.3, `~1` below 2.
            let mut held = numbers(version);
            held.truncate(2);
            *held.last_mut()? += 1;
            range.upper = Some(format!("below {}", dotted(&held)));
            range.lower = Some(format!("{shown} or newer"));
        }
        ">=" => range.lower = Some(format!("{shown} or newer")),
        ">" => range.lower = Some(format!("newer than {shown}")),
        "<" => range.upper = Some(format!("below {shown}")),
        "<=" => range.upper = Some(format!("up to {shown}")),
        "!=" => range.not.push(shown),
        _ => return None,
    }
    Some(())
}

fn one_range(spec: &str, rules: Rules) -> Option<Meaning> {
    static CLAUSE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(===|==|~=|!=|<=|>=|<|>|\^|~|=)?\s*(v?[0-9*][\w.*+!\-]*)$")
            .expect("the pattern is valid")
    });
    let spec = spec.trim().trim_start_matches('(').trim_end_matches(')');
    let mut range = Range::default();
    for part in spec.split(',').map(str::trim) {
        if part.is_empty() {
            continue;
        }
        let found = CLAUSE.captures(part)?;
        let operator = found.get(1).map_or("", |operator| operator.as_str());
        clause(&mut range, operator, &found[2], rules)?;
    }
    let (held, mut words) = match (&range.exact, &range.family, &range.lower, &range.upper) {
        (Some(exact), ..) => (Held::Fixed, format!("exactly {exact}")),
        (None, Some(family), ..) => (Held::Bounded, format!("any {family} release")),
        (None, None, Some(lower), Some(upper)) => (Held::Bounded, format!("{lower}, {upper}")),
        (None, None, Some(lower), None) => (Held::Open, lower.clone()),
        (None, None, None, Some(upper)) => (Held::Bounded, upper.clone()),
        (None, None, None, None) => (Held::Any, "any version".to_owned()),
    };
    if !range.not.is_empty() {
        let not = range.not.join(" or ");
        words = match held {
            Held::Any => format!("any version but {not}"),
            _ => format!("{words}, not {not}"),
        };
    }
    Some(Meaning::new(held, words))
}

/// What `spec` lets in. Without one, anything.
pub(crate) fn meaning(spec: &str, rules: Rules) -> Meaning {
    // Poetry takes one of several ranges: `^1.0 || ^2.0`.
    let ranges: Option<Vec<Meaning>> = (spec.split("||"))
        .map(|range| one_range(range, rules))
        .collect();
    let Some(mut ranges) = ranges else {
        return Meaning::new(Held::Unknown, "as written");
    };
    if ranges.len() == 1 {
        return ranges.remove(0);
    }
    let weakest = |held: &Held| match held {
        Held::Any => 0,
        Held::Open => 1,
        _ => 2,
    };
    let held = ranges.iter().map(|range| range.held);
    let held = held.min_by_key(weakest).unwrap_or(Held::Unknown);
    let words: Vec<String> = ranges.into_iter().map(|range| range.words).collect();
    let held = if held == Held::Fixed {
        Held::Bounded
    } else {
        held
    };
    Meaning::new(held, words.join(", or "))
}

/// The Python a project asks for.
pub(crate) fn python(spec: &str, rules: Rules) -> String {
    let found = meaning(spec, rules);
    match found.held {
        Held::Any => "Any Python".to_owned(),
        Held::Unknown => format!("Python {}", tidy(spec, 60)),
        Held::Fixed => format!("Python {}", found.words),
        _ if found.words.starts_with("any ") => {
            format!("Any Python {}", &found.words["any ".len()..])
        }
        _ => format!("Python {}", found.words),
    }
}

fn system(name: &str) -> Option<&'static str> {
    Some(match name.to_ascii_lowercase().as_str() {
        "win32" | "windows" | "nt" | "cygwin" => "Windows",
        "linux" | "linux2" => "Linux",
        "darwin" => "macOS",
        "posix" => "Linux and macOS",
        _ => return None,
    })
}

/// When a dependency counts, as the condition behind its `;` says.
pub(crate) fn only(marker: &str) -> String {
    static PYTHON: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"^python_(?:full_)?version\s*(<=|>=|==|!=|<|>)\s*["']([\d.*]+)["']$"#)
            .expect("the pattern is valid")
    });
    static SYSTEM: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"^(?:sys_platform|platform_system|os_name)\s*(==|!=)\s*["'](\w+)["']$"#)
            .expect("the pattern is valid")
    });
    static EXTRA: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"^extra\s*==\s*["']([\w.\-]+)["']$"#).expect("the pattern is valid")
    });
    let marker = marker.trim();
    if let Some(found) = PYTHON.captures(marker) {
        let spec = format!("{}{}", &found[1], &found[2]);
        let range = meaning(&spec, Rules::Python);
        if range.held != Held::Unknown {
            let words = range.words.strip_prefix("exactly ").unwrap_or(&range.words);
            return format!("only on Python {words}");
        }
    }
    if let Some(found) = SYSTEM.captures(marker) {
        if let Some(system) = system(&found[2]) {
            return match &found[1] {
                "==" => format!("only on {system}"),
                _ => format!("not on {system}"),
            };
        }
    }
    if let Some(found) = EXTRA.captures(marker) {
        return format!("only with the optional part `{}`", &found[1]);
    }
    format!("only if `{}`", tidy(marker, 120).replace('`', "'"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(spec: &str, rules: Rules) -> (Held, String) {
        let found = meaning(spec, rules);
        (found.held, found.words)
    }

    #[test]
    fn a_constraint_is_said_in_words() {
        for (spec, held, words) in [
            ("==1.2.0", Held::Fixed, "exactly 1.2.0"),
            ("===1.2.0", Held::Fixed, "exactly 1.2.0"),
            ("==1.2.*", Held::Bounded, "any 1.2 release"),
            (">=1.2", Held::Open, "1.2 or newer"),
            (" >= 1.2 , < 2 ", Held::Bounded, "1.2 or newer, below 2"),
            ("(>=1.2,<2)", Held::Bounded, "1.2 or newer, below 2"),
            ("~=1.4.2", Held::Bounded, "1.4.2 or newer, below 1.5"),
            ("~=2.1", Held::Bounded, "2.1 or newer, below 3"),
            (
                ">1,<=2,!=1.5",
                Held::Bounded,
                "newer than 1, up to 2, not 1.5",
            ),
            ("<2", Held::Bounded, "below 2"),
            ("!=1.5", Held::Any, "any version but 1.5"),
            ("", Held::Any, "any version"),
            ("^1.2", Held::Unknown, "as written"),
            ("latest", Held::Unknown, "as written"),
        ] {
            assert_eq!(
                said(spec, Rules::Python),
                (held, words.to_owned()),
                "{spec}"
            );
        }
    }

    #[test]
    fn poetry_has_ranges_of_its_own() {
        for (spec, held, words) in [
            ("^1.2.3", Held::Bounded, "1.2.3 or newer, below 2"),
            ("^0.2.3", Held::Bounded, "0.2.3 or newer, below 0.3"),
            ("^0.0.3", Held::Bounded, "0.0.3 or newer, below 0.0.4"),
            ("^0", Held::Bounded, "0 or newer, below 1"),
            ("~1.2.3", Held::Bounded, "1.2.3 or newer, below 1.3"),
            ("~1", Held::Bounded, "1 or newer, below 2"),
            ("1.2.3", Held::Fixed, "exactly 1.2.3"),
            ("*", Held::Any, "any version"),
            ("2.*", Held::Bounded, "any 2 release"),
            (
                "^1.0 || >=3",
                Held::Open,
                "1.0 or newer, below 2, or 3 or newer",
            ),
        ] {
            assert_eq!(
                said(spec, Rules::Poetry),
                (held, words.to_owned()),
                "{spec}"
            );
        }
    }

    #[test]
    fn the_python_and_the_conditions_read_as_sentences() {
        assert_eq!(python(">=3.11", Rules::Python), "Python 3.11 or newer");
        assert_eq!(
            python(">=3.11,<3.14", Rules::Python),
            "Python 3.11 or newer, below 3.14"
        );
        assert_eq!(python("==3.12.*", Rules::Python), "Any Python 3.12 release");
        assert_eq!(
            python("^3.11", Rules::Poetry),
            "Python 3.11 or newer, below 4"
        );
        assert_eq!(only("python_version < '3.12'"), "only on Python below 3.12");
        assert_eq!(only("sys_platform == \"win32\""), "only on Windows");
        assert_eq!(only("platform_system != 'Darwin'"), "not on macOS");
        assert_eq!(
            only("extra == 'http'"),
            "only with the optional part `http`"
        );
        assert_eq!(
            only("implementation_name == 'cpython' and os_name == 'nt'"),
            "only if `implementation_name == 'cpython' and os_name == 'nt'`"
        );
    }
}
