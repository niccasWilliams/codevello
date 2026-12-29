//! What is known about a model without asking anyone: families whose documentation states it.
//! An endpoint that says something about a model itself is believed first.

use crate::types::{ContextWindow, ModelFacts, WindowSource};
use codevello_core::Effort::{self, High, Low, Max, Medium, Minimal, XHigh};

const UP_TO_HIGH: &[Effort] = &[Low, Medium, High];
const UP_TO_XHIGH: &[Effort] = &[Low, Medium, High, XHigh];
const UP_TO_MAX: &[Effort] = &[Low, Medium, High, XHigh, Max];

/// A model family, as far as its name gives it away.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Family {
    window: Option<usize>,
    /// Where the provider accepts less input than the context window holds.
    input_limit: Option<usize>,
    pub(crate) efforts: Vec<Effort>,
    /// Whether it is an `OpenAI` reasoning model. `None` for a name that says nothing.
    pub(crate) reasoning: Option<bool>,
    /// `/chat/completions` cannot give it both tools and reasoning.
    pub(crate) needs_responses: bool,
    pub(crate) claude: bool,
    /// Knows the `adaptive` form of thinking.
    pub(crate) adaptive: bool,
}

impl Family {
    pub(crate) fn of(model: &str) -> Self {
        let name = model.to_ascii_lowercase();
        let name = name.rsplit('/').next().unwrap_or(&name);
        gpt(name)
            .or_else(|| o_series(name))
            .or_else(|| claude(name))
            .unwrap_or_default()
    }

    pub(crate) fn facts(&self) -> ModelFacts {
        let source = self
            .window
            .map_or(WindowSource::Unknown, |_| WindowSource::KnownModel);
        ModelFacts {
            images: None,
            window: ContextWindow {
                tokens: self.window,
                source,
            },
            input_limit: self.input_limit,
            efforts: self.known_efforts(),
            api: None,
        }
    }

    /// `None` where neither levels nor their absence are documented.
    fn known_efforts(&self) -> Option<Vec<Effort>> {
        let settled = !self.efforts.is_empty() || self.reasoning.is_some() || self.claude;
        settled.then(|| self.efforts.clone())
    }

    fn sized(window: usize) -> Self {
        Self {
            window: Some(window),
            ..Self::default()
        }
    }
}

/// The digits `text` starts with, and what follows them.
fn number(text: &str) -> Option<(u32, &str)> {
    let end = text.find(|c: char| !c.is_ascii_digit());
    let (digits, rest) = text.split_at(end.unwrap_or(text.len()));
    Some((digits.parse().ok()?, rest))
}

/// The version in a name such as `gpt-5.4-mini`, and what follows it. Azure writes 3.5 without
/// the dot.
pub(crate) fn gpt_version(name: &str) -> Option<((u32, u32), &str)> {
    let (major, rest) = number(name.strip_prefix("gpt-")?)?;
    if major == 35 {
        return Some(((3, 5), rest));
    }
    let minor = rest.strip_prefix('.').and_then(number);
    let (minor, variant) = minor.unwrap_or((0, rest));
    Some(((major, minor), variant))
}

fn gpt(name: &str) -> Option<Family> {
    let version = name.strip_prefix("gpt-")?;
    if version.starts_with("oss") {
        return Some(Family {
            efforts: UP_TO_HIGH.to_vec(),
            ..Family::sized(131_072)
        });
    }
    let ((major, minor), variant) = gpt_version(name)?;
    if (major, minor) == (3, 5) {
        let reasoning = Some(false);
        return Some(Family {
            reasoning,
            ..Family::sized(16_385)
        });
    }
    if major < 5 {
        return Some(gpt_4(minor, variant));
    }
    if variant.contains("chat") {
        return Some(Family {
            reasoning: Some(false),
            ..Family::default()
        });
    }
    let specialised = variant.contains("codex") || variant.contains("pro");
    let (window, input_limit) = gpt_window((major, minor), variant);
    Some(Family {
        window,
        input_limit,
        efforts: gpt_efforts((major, minor), variant),
        reasoning: Some(true),
        needs_responses: (major, minor) >= (5, 4) || specialised,
        ..Family::default()
    })
}

fn gpt_4(minor: u32, variant: &str) -> Family {
    let previews = ["-turbo", "-1106", "-0125", "o"];
    let window = match variant {
        _ if minor == 1 => Some(1_047_576),
        _ if minor > 0 => None,
        "" | "-0613" | "-0314" => Some(8_192),
        variant if variant.starts_with("-32k") => Some(32_768),
        variant if previews.iter().any(|p| variant.starts_with(p)) => Some(128_000),
        _ => None,
    };
    Family {
        window,
        reasoning: Some(false),
        ..Family::default()
    }
}

fn gpt_window(version: (u32, u32), variant: &str) -> (Option<usize>, Option<usize>) {
    let small = variant.contains("mini") || variant.contains("nano");
    match version {
        (5, 0..=3) => (Some(400_000), Some(272_000)),
        (5, 4) if small => (Some(400_000), Some(272_000)),
        (5, 4..=6) | (6, 0..=3) => (Some(1_050_000), Some(922_000)),
        _ => (None, None),
    }
}

fn gpt_efforts(version: (u32, u32), variant: &str) -> Vec<Effort> {
    if variant.contains("pro") {
        return vec![High];
    }
    let codex = variant.contains("codex");
    let levels = match version {
        (5, 2..=5) => UP_TO_XHIGH,
        (5, 6) | (6, 0..=3) => UP_TO_MAX,
        _ => UP_TO_HIGH,
    };
    let least = match version {
        _ if codex => None,
        (5, 0) => Some(Minimal),
        (5, 1..=6) => Some(Effort::None),
        (6, 0) if !variant.contains("astra") => Some(Effort::None),
        (6, 1) if variant.contains("terra") => Some(Effort::None),
        _ => None,
    };
    least.into_iter().chain(levels.iter().copied()).collect()
}

fn o_series(name: &str) -> Option<Family> {
    if name.starts_with("codex-mini") {
        return Some(Family {
            efforts: UP_TO_HIGH.to_vec(),
            reasoning: Some(true),
            needs_responses: true,
            ..Family::sized(200_000)
        });
    }
    let series = ["o1", "o3", "o4"]
        .into_iter()
        .find(|s| name.starts_with(s))?;
    let variant = &name[series.len()..];
    if !variant.is_empty() && !variant.starts_with('-') {
        return None;
    }
    let early = series == "o1" && (variant.starts_with("-mini") || variant.starts_with("-preview"));
    let efforts = if early { &[] } else { UP_TO_HIGH };
    Some(Family {
        efforts: efforts.to_vec(),
        reasoning: Some(true),
        needs_responses: variant.contains("pro") || variant.contains("deep-research"),
        ..Family::sized(if early { 128_000 } else { 200_000 })
    })
}

/// The version in the name of a Claude model, `(0, 0)` for one that has none.
pub(crate) fn claude_version(name: &str) -> Option<(u32, u32)> {
    let (_, name) = name.split_once("claude-")?;
    // A date follows the version and is not part of it.
    let numbers = name.split(['-', '.']).filter_map(|part| part.parse().ok());
    let mut numbers = numbers.take_while(|number: &u32| *number < 100);
    Some((numbers.next().unwrap_or(0), numbers.next().unwrap_or(0)))
}

fn claude(name: &str) -> Option<Family> {
    let version = claude_version(name)?;
    let parts: Vec<&str> = name.split(['-', '.']).collect();
    let is = |family: &str| parts.contains(&family);
    let efforts = match version {
        (0, _) if is("preview") => &[Low, Medium, High, Max],
        (0, _) => &[][..],
        version if version >= (4, 7) => UP_TO_MAX,
        (4, 6) => &[Low, Medium, High, Max],
        (4, 5) if is("opus") => UP_TO_HIGH,
        _ => &[],
    };
    Some(Family {
        window: ((1, 0)..(4, 6)).contains(&version).then_some(200_000),
        efforts: efforts.to_vec(),
        claude: true,
        adaptive: version >= (4, 6) || is("preview"),
        ..Family::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_models_have_their_documented_limits_and_others_none() {
        // (model, context window, input limit)
        let cases = [
            ("gpt-4.1", Some(1_047_576), None),
            ("gpt-4.1-mini", Some(1_047_576), None),
            ("gpt-4o-mini", Some(128_000), None),
            ("gpt-4", Some(8_192), None),
            ("gpt-4-turbo", Some(128_000), None),
            ("gpt-35-turbo", Some(16_385), None),
            ("openai/gpt-5", Some(400_000), Some(272_000)),
            ("gpt-5-2025-08-07", Some(400_000), Some(272_000)),
            ("gpt-5.4-mini", Some(400_000), Some(272_000)),
            ("gpt-5.4", Some(1_050_000), Some(922_000)),
            ("GPT-6.2-Sol", Some(1_050_000), Some(922_000)),
            ("gpt-7", None, None),
            ("o3-mini", Some(200_000), None),
            ("openai/gpt-oss-120b", Some(131_072), None),
            ("claude-sonnet-4-5-20250929", Some(200_000), None),
            ("claude-3-7-sonnet", Some(200_000), None),
            ("claude-opus-5-6", None, None),
            ("our-own-model", None, None),
            ("o365-assistant", None, None),
            ("gpt-", None, None),
        ];
        for (model, window, input) in cases {
            let family = Family::of(model);
            assert_eq!(
                (family.window, family.input_limit),
                (window, input),
                "{model}"
            );
        }
    }

    #[test]
    fn offers_only_reasoning_efforts_a_model_accepts() {
        let cases: [(&str, &[Effort]); 14] = [
            ("gpt-5", &[Minimal, Low, Medium, High]),
            ("gpt-5-pro", &[High]),
            ("gpt-5.1", &[Effort::None, Low, Medium, High]),
            ("gpt-5.3-codex", UP_TO_XHIGH),
            (
                "gpt-5.6-sol",
                &[Effort::None, Low, Medium, High, XHigh, Max],
            ),
            ("gpt-6-astra", UP_TO_MAX),
            (
                "gpt-6.1-terra",
                &[Effort::None, Low, Medium, High, XHigh, Max],
            ),
            ("gpt-6.2-sol", UP_TO_MAX),
            ("gpt-4.1", &[]),
            ("o1-mini", &[]),
            ("claude-opus-4-5", UP_TO_HIGH),
            ("claude-sonnet-4.6", &[Low, Medium, High, Max]),
            ("claude-haiku-4-5", &[]),
            ("claude-opus-5-6", UP_TO_MAX),
        ];
        for (model, efforts) in cases {
            assert_eq!(Family::of(model).efforts, efforts, "{model}");
        }
    }

    #[test]
    fn knows_which_models_need_the_responses_api_for_tools() {
        let needs = ["gpt-5.4", "gpt-6.2-sol", "gpt-5-codex", "gpt-7"];
        let does_not = ["gpt-4.1", "gpt-5", "o3", "llama3"];
        assert!(needs.iter().all(|model| Family::of(model).needs_responses));
        assert!(!does_not
            .iter()
            .any(|model| Family::of(model).needs_responses));
    }
}
