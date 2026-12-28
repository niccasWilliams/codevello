//! Names of branches and tags: which are possible, and how one is made of a few words.

use std::collections::BTreeMap;

/// Longer than any sensible name, shorter than what file systems take.
const MAX_NAME: usize = 200;
/// Of the words a user types, so many characters end up in the name.
const MAX_SLUG: usize = 60;

/// Whether Git, a file system and a command line all take `name` as a branch or tag. Refuses
/// more than Git does: a name that starts with `-` would be read as an option.
pub fn is_ref_name(name: &str) -> bool {
    let bad = |c: char| c.is_control() || " ~^:?*[\\\u{fffd}".contains(c);
    !name.is_empty()
        && name.len() <= MAX_NAME
        && !name.starts_with('-')
        && !name.starts_with("refs/")
        && !name.ends_with('.')
        && name != "@"
        && !name.eq_ignore_ascii_case("HEAD")
        && !name.contains(bad)
        && !name.contains("..")
        && !name.contains("@{")
        && name
            .split('/')
            .all(|part| !part.is_empty() && !part.starts_with('.') && !has_lock_ending(part))
}

fn has_lock_ending(part: &str) -> bool {
    part.len() >= 5 && part.is_char_boundary(part.len() - 5) && {
        part[part.len() - 5..].eq_ignore_ascii_case(".lock")
    }
}

pub(crate) fn is_commit_id(text: &str) -> bool {
    [40, 64].contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Turns words into a part of a name: `Fix the login (ABC-12)` becomes `fix-the-login-ABC-12`.
/// The key of a ticket keeps its capitals, because servers link only those.
pub fn slug(text: &str) -> String {
    let mut words: Vec<String> = Vec::new();
    for word in text.split(|c: char| c.is_whitespace() || "/\\,;:()[]{}\"'".contains(c)) {
        let clean = if is_ticket(word) {
            word.to_owned()
        } else {
            plain(word)
        };
        if !clean.is_empty() {
            words.push(clean);
        }
    }
    let mut slug = String::new();
    for word in words {
        let length = slug.chars().count() + word.chars().count() + 1;
        if length > MAX_SLUG && !slug.is_empty() {
            break;
        }
        if !slug.is_empty() {
            slug.push('-');
        }
        slug.extend(word.chars().take(MAX_SLUG));
    }
    slug
}

fn is_ticket(word: &str) -> bool {
    word.split_once('-').is_some_and(|(key, number)| {
        key.len() >= 2
            && key.bytes().all(|byte| byte.is_ascii_uppercase())
            && !number.is_empty()
            && number.bytes().all(|byte| byte.is_ascii_digit())
    })
}

fn plain(word: &str) -> String {
    let mut clean = String::new();
    for c in word.chars().flat_map(char::to_lowercase) {
        match c {
            'ä' => clean.push_str("ae"),
            'ö' => clean.push_str("oe"),
            'ü' => clean.push_str("ue"),
            'ß' => clean.push_str("ss"),
            'à' | 'á' | 'â' | 'ã' | 'å' => clean.push('a'),
            'è' | 'é' | 'ê' | 'ë' => clean.push('e'),
            'ì' | 'í' | 'î' | 'ï' => clean.push('i'),
            'ò' | 'ó' | 'ô' | 'õ' | 'ø' => clean.push('o'),
            'ù' | 'ú' | 'û' => clean.push('u'),
            'ç' => clean.push('c'),
            'ñ' => clean.push('n'),
            c if c.is_alphanumeric() => clean.push(c),
            '.' | '_' if !clean.is_empty() && !clean.ends_with(['-', '.', '_']) => clean.push(c),
            _ if !clean.is_empty() && !clean.ends_with('-') => clean.push('-'),
            _ => {}
        }
    }
    clean.trim_end_matches(['-', '.', '_']).to_owned()
}

/// Fills in a template such as `feature/{user}/{text}`. Fails with a sentence for the user.
pub fn fill(
    template: &str,
    text: &str,
    user: &str,
    values: &BTreeMap<String, String>,
) -> Result<String, String> {
    let mut name = String::new();
    let mut rest = template.trim();
    while let Some((before, after)) = rest.split_once('{') {
        name.push_str(before);
        let (field, after) = after
            .split_once('}')
            .ok_or_else(|| format!("The template `{template}` has a `{{` without `}}`."))?;
        let value = match field {
            "text" => slug(text),
            "user" => slug(user),
            other => values
                .get(other)
                .map(|value| slug(value))
                .unwrap_or_default(),
        };
        if value.is_empty() {
            return Err(match field {
                "text" => "Say in a few words what the branch is for.".to_owned(),
                "user" => "Git does not know your name yet. Set `user.name`, or write the name \
                           into the template."
                    .to_owned(),
                other => format!("The template `{template}` needs a value for `{other}`."),
            });
        }
        name.push_str(&value);
        rest = after;
    }
    name.push_str(rest);
    if is_ref_name(&name) {
        Ok(name)
    } else {
        Err(format!("`{name}` is not a name a branch can have."))
    }
}

/// The name among `taken` that keeps `name` from being created: the same one, also in other
/// capitals, because some file systems see no difference, or one that would have to be a folder.
pub(crate) fn collision<'a>(
    name: &str,
    taken: impl IntoIterator<Item = &'a str>,
) -> Option<&'a str> {
    let name = name.to_lowercase();
    taken.into_iter().find(|other| {
        let other = other.to_lowercase();
        name == other
            || name
                .strip_prefix(&other)
                .is_some_and(|rest| rest.starts_with('/'))
            || other
                .strip_prefix(&name)
                .is_some_and(|rest| rest.starts_with('/'))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn odd_names_and_options_are_refused() {
        for bad in [
            "",
            "-x",
            "--force",
            "a b",
            "a..b",
            "a//b",
            "/a",
            "a/",
            ".a",
            "a/.b",
            "a.lock",
            "a.LOCK/b",
            "a~1",
            "a^",
            "a:b",
            "a?",
            "a*",
            "a[",
            "a\\b",
            "@",
            "HEAD",
            "head",
            "a@{1}",
            "a\nb",
            "a.",
            "refs/heads/a",
            "\u{1b}[31m",
        ] {
            assert!(!is_ref_name(bad), "{bad:?}");
        }
        for good in ["main", "feature/x-1", "1.0.0-rc.1", "a@b", "größe", "é.log"] {
            assert!(is_ref_name(good), "{good}");
        }
    }

    #[test]
    fn words_become_a_name() {
        assert_eq!(slug("Fix the login (ABC-12)!"), "fix-the-login-ABC-12");
        assert_eq!(slug("  Größere Bilder / v1.2 "), "groessere-bilder-v1.2");
        assert_eq!(slug("--force; rm -rf"), "force-rm-rf");
        assert_eq!(slug("..."), "");
        assert!(slug(&"word ".repeat(50)).chars().count() <= MAX_SLUG);
    }

    #[test]
    fn a_template_keeps_its_fixed_part() {
        let none = BTreeMap::new();
        let filled = fill("feature/{user}/{text}", "New button", "Jo Doe", &none);
        assert_eq!(filled.as_deref(), Ok("feature/jo-doe/new-button"));
        assert!(fill("{kind}/{text}", "a", "b", &none).is_err());
        let values = BTreeMap::from([("kind".to_owned(), "Fix".to_owned())]);
        assert_eq!(
            fill("{kind}/{text}", "a", "b", &values).as_deref(),
            Ok("fix/a")
        );
        assert!(fill("--{text}", "a", "b", &none).is_err());
        assert!(fill("x/{text", "a", "b", &none).is_err());
        assert!(fill("x/{text}", " ", "b", &none).is_err());
    }

    #[test]
    fn names_that_exclude_each_other_are_found() {
        assert_eq!(
            collision("Feature/a", ["main", "feature/A"]),
            Some("feature/A")
        );
        assert_eq!(collision("feature/a", ["feature"]), Some("feature"));
        assert_eq!(collision("feature", ["feature/a"]), Some("feature/a"));
        assert_eq!(collision("feature-b", ["feature"]), None);
    }
}
