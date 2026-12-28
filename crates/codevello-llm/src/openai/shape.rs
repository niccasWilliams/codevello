//! How a request is put, which endpoints and model families disagree on, and what a refusal
//! teaches about it.

use crate::models::Family;
use crate::types::ChatRequest;
use codevello_core::{Effort, ModelProfile, WireApi};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Route {
    Chat,
    Responses,
}

impl From<Route> for WireApi {
    fn from(route: Route) -> Self {
        match route {
            Route::Chat => Self::Chat,
            Route::Responses => Self::Responses,
        }
    }
}

/// The route and the optional parts of a request.
#[allow(
    clippy::struct_excessive_bools,
    reason = "each stands for one field that an endpoint can refuse by itself"
)]
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Shape {
    pub(super) route: Route,
    /// Chat only; the Responses API has one name for the limit.
    pub(super) max_completion_tokens: bool,
    pub(super) temperature: bool,
    pub(super) stream: Stream,
    /// The efforts a refusal named as the ones there are; none if the field itself was refused.
    pub(super) efforts: Option<Vec<Effort>>,
    /// The model takes tools here only with its reasoning switched off.
    pub(super) no_effort_with_tools: bool,
    /// Responses only, like the next one.
    pub(super) reasoning_summary: bool,
    pub(super) encrypted_reasoning: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Stream {
    Off,
    On,
    /// With `stream_options.include_usage`, without which a chat stream reports no usage.
    WithUsage,
}

/// Which routes a request may still move to. Each is entered once, so that two refusals can
/// never send a request back and forth.
#[derive(Debug, Clone, Copy)]
pub(super) struct Detours {
    pub(super) responses: bool,
    pub(super) chat: bool,
}

impl Detours {
    pub(super) fn from(route: Route, configured: WireApi) -> Self {
        let open = configured == WireApi::Auto;
        Self {
            responses: open && route == Route::Chat,
            chat: open && route == Route::Responses,
        }
    }
}

impl Shape {
    pub(super) fn guess(profile: &ModelProfile, model: &str, official: bool) -> Self {
        let family = Family::of(model);
        let route = match profile.wire_api {
            WireApi::Responses => Route::Responses,
            WireApi::Auto if official && family.needs_responses => Route::Responses,
            WireApi::Auto if ends_in_responses(&profile.base_url) => Route::Responses,
            // A gateway that never heard of the other route is not bothered with it unasked.
            WireApi::Chat | WireApi::Auto => Route::Chat,
        };
        // OpenAI's reasoning families take `max_completion_tokens` and reject `temperature`.
        let reasoning = family.reasoning == Some(true);
        let usage = profile.include_stream_usage.unwrap_or(true);
        let may_reason = family.reasoning != Some(false);
        Self {
            route,
            max_completion_tokens: profile.use_max_completion_tokens.unwrap_or(reasoning),
            temperature: !reasoning,
            stream: if usage { Stream::WithUsage } else { Stream::On },
            efforts: None,
            no_effort_with_tools: false,
            reasoning_summary: may_reason,
            encrypted_reasoning: may_reason,
        }
    }

    /// The effort to send for `req`: the closest one that is known to be accepted.
    pub(super) fn effort(&self, req: &ChatRequest, listed: Option<&[Effort]>) -> Option<Effort> {
        if self.no_effort_with_tools && !req.tools.is_empty() {
            return Some(Effort::None);
        }
        let wanted = req.effort?;
        match self.offered(&req.model, listed) {
            Offer::Only(efforts) => wanted.nearest(&efforts),
            Offer::Unknown => Some(wanted),
        }
    }

    /// The efforts there are for `model`: named by a refusal, else by the endpoint's listing,
    /// else by the documentation of the model.
    pub(super) fn offered(&self, model: &str, listed: Option<&[Effort]>) -> Offer {
        let mut efforts = match (&self.efforts, listed) {
            (Some(named), _) => return Offer::Only(named.clone()),
            (None, Some(listed)) => listed.to_vec(),
            (None, None) => {
                let family = Family::of(model);
                if family.reasoning == Some(false) {
                    return Offer::Only(Vec::new());
                }
                // How a gateway passes Claude's efforts on is up to the gateway.
                if family.claude {
                    return Offer::Unknown;
                }
                family.efforts
            }
        };
        if efforts.is_empty() {
            return Offer::Unknown;
        }
        if self.route == Route::Chat {
            // Only the Responses API has the highest level.
            efforts.retain(|effort| *effort != Effort::Max);
        }
        Offer::Only(efforts)
    }

    /// The shape to try next after `why`, or `None` if it does not blame anything this client
    /// can put differently.
    pub(super) fn adapted(
        &self,
        why: &str,
        req: &ChatRequest,
        effort: Option<Effort>,
        detours: &mut Detours,
    ) -> Option<Self> {
        let why = why.to_ascii_lowercase();
        let refused_here = self.route == Route::Chat && wants_responses(&why);
        if refused_here && std::mem::take(&mut detours.responses) {
            return Some(self.on(Route::Responses));
        }
        // Whole identifiers, so that `stream` is not found in `stream_options`.
        let is_separator = |c: char| !c.is_ascii_alphanumeric() && c != '_';
        let words: Vec<&str> = why.split(is_separator).collect();
        let blames = |field| words.contains(&field);

        let summary = blames("summary") || blames("summaries");
        let encrypted = blames("encrypted_content") || blames("include") || blames("encrypted");
        let effort_blamed = blames("reasoning_effort") || blames("effort");
        if effort_blamed && !summary {
            return self.with_other_effort(&why, req, effort);
        }
        let responses = self.route == Route::Responses;
        let all_reasoning = responses && blames("reasoning") && !summary && !encrypted;
        let adapted = Self {
            // Either the model wants the new name or the gateway only knows the old one.
            max_completion_tokens: self.max_completion_tokens
                ^ (!responses && blames("max_completion_tokens")),
            temperature: self.temperature && !blames("temperature"),
            stream: match self.stream {
                _ if blames("stream") || blames("streaming") => Stream::Off,
                Stream::WithUsage if blames("stream_options") => Stream::On,
                unchanged => unchanged,
            },
            efforts: if all_reasoning {
                Some(Vec::new())
            } else {
                self.efforts.clone()
            },
            reasoning_summary: self.reasoning_summary && !summary && !all_reasoning,
            encrypted_reasoning: self.encrypted_reasoning && !encrypted,
            ..self.clone()
        };
        (adapted != *self).then_some(adapted)
    }

    /// What is left after a refusal over the reasoning effort.
    fn with_other_effort(
        &self,
        why: &str,
        req: &ChatRequest,
        sent: Option<Effort>,
    ) -> Option<Self> {
        let named = named_efforts(why);
        let switched_off = self.no_effort_with_tools && !req.tools.is_empty();
        if switched_off {
            return None;
        }
        // "To use function tools, … set reasoning_effort to 'none'": without the other route
        // that is the only way left.
        if !req.tools.is_empty() && self.route == Route::Chat && why.contains("tools") {
            return Some(Self {
                no_effort_with_tools: true,
                ..self.clone()
            });
        }
        let sent = sent?;
        if named.contains(&sent) {
            return None;
        }
        let adapted = Self {
            efforts: Some(named),
            ..self.clone()
        };
        (adapted != *self).then_some(adapted)
    }

    /// The same model by another route; what was learned about its efforts does not carry over.
    pub(super) fn on(&self, route: Route) -> Self {
        Self {
            route,
            efforts: None,
            ..self.clone()
        }
    }
}

/// The efforts to choose from.
pub(super) enum Offer {
    Only(Vec<Effort>),
    Unknown,
}

fn ends_in_responses(base_url: &str) -> bool {
    let path = base_url.split('?').next().unwrap_or_default();
    path.trim().trim_end_matches('/').ends_with("/responses")
}

/// Whether a refusal says that the model is only served by the Responses API.
pub(super) fn wants_responses(why: &str) -> bool {
    let why = why.to_ascii_lowercase();
    let phrases = ["/responses", "responses api", "not a chat model"];
    phrases.iter().any(|phrase| why.contains(phrase))
}

/// The efforts listed in "Supported values are: 'low', 'medium', and 'high'."
fn named_efforts(why: &str) -> Vec<Effort> {
    let markers = [
        "supported values are",
        "supported values:",
        "must be one of",
        "expected one of",
    ];
    let list = markers.iter().find_map(|m| Some(why.split_once(m)?.1));
    let words = list
        .unwrap_or_default()
        .split(|c: char| !c.is_ascii_alphanumeric());
    let mut efforts: Vec<Effort> = words.filter_map(Effort::parse).collect();
    efforts.sort_unstable();
    efforts.dedup();
    efforts
}
