//! Images: which models see them, what they cost and how an endpoint refuses them.
//!
//! Sources of the formulas, read in December 2026: "Images and vision" in the `OpenAI` API
//! documentation, "Vision" and "Coordinates and bounding boxes" in the Claude documentation.

use crate::models::{claude_version, gpt_version};
use crate::types::{ChatMessage, LlmError};
use base64::prelude::{Engine as _, BASE64_STANDARD};
use codevello_core::Image;
use serde_json::Value;

/// The content in base64, for an image that has any.
pub(crate) fn encoded(image: &Image) -> Option<String> {
    image.data().map(|data| BASE64_STANDARD.encode(data))
}

/// The content as an address, the form both routes of `OpenAI` take.
pub(crate) fn data_url(image: &Image) -> Option<String> {
    let data = encoded(image)?;
    Some(format!("data:{};base64,{data}", image.format.media_type()))
}

/// Whether the model sees images, from its name. `None` for one that says nothing about it.
pub(crate) fn sees_images(model: &str) -> Option<bool> {
    let name = base_name(model);
    if name.starts_with("gpt-oss") {
        return Some(false);
    }
    if let Some((version, variant)) = gpt_version(&name) {
        return gpt_sees(version, variant);
    }
    if let Some(version) = claude_version(&name) {
        return match version.0 {
            0 => (!name.contains("instant")).then_some(true),
            major => Some(major >= 3),
        };
    }
    let is = |start: &str| name == start || name.starts_with(&format!("{start}-"));
    if is("o1-mini") || is("o1-preview") || is("o3-mini") {
        return Some(false);
    }
    let named_for_it = ["-vl", "vision", "llava", "pixtral", "gemini-"];
    let sees = ["o1", "o3", "o4"].into_iter().any(is)
        || named_for_it.iter().any(|part| name.contains(part));
    sees.then_some(true)
}

fn gpt_sees(version: (u32, u32), variant: &str) -> Option<bool> {
    // Relatives of a model that listen, speak or draw, and one that was made for speed.
    let others = [
        "audio",
        "realtime",
        "transcribe",
        "tts",
        "search",
        "image",
        "spark",
    ];
    if others.iter().any(|other| variant.contains(other)) {
        return None;
    }
    match version {
        (3, _) => Some(false),
        (4, 0) if variant.starts_with('o') => Some(true),
        (4, 0) => Some(variant.starts_with("-turbo") && !variant.contains("preview")),
        (4..=6, _) => Some(true),
        _ => None,
    }
}

fn base_name(model: &str) -> String {
    let name = model.to_ascii_lowercase();
    name.rsplit('/').next().unwrap_or_default().to_owned()
}

/// How a model counts an image.
enum Price {
    /// A token per square of 28 pixels, after scaling down to a longest side and a budget.
    Squares { side: u64, budget: u64 },
    /// The same with 32 pixels and a factor in percent.
    Patches {
        side: u64,
        budget: u64,
        percent: u64,
    },
    /// A base and an amount per tile of 512 pixels, with the shortest side at 768.
    Tiles { base: u64, each: u64 },
}

/// What an image costs in tokens: the documented formula of the model's family. A model whose
/// provider documents none is counted like an average one, which is only an estimate.
pub fn image_tokens(model: &str, image: &Image) -> usize {
    let size = (u64::from(image.width), u64::from(image.height));
    let tokens = match price(&base_name(model)) {
        Price::Squares { side, budget } => squares(size, side, budget),
        Price::Patches {
            side,
            budget,
            percent,
        } => (cells(fit(size, side), 32).min(budget) * percent).div_ceil(100),
        Price::Tiles { base, each } => {
            let (width, height) = fit(size, 2_048);
            let shortest = width.min(height).max(1);
            let scaled = |side: u64| {
                if shortest > 768 {
                    side * 768 / shortest
                } else {
                    side
                }
            };
            base + each * cells((scaled(width), scaled(height)), 512)
        }
    };
    usize::try_from(tokens).unwrap_or(usize::MAX)
}

fn price(name: &str) -> Price {
    let small = |part: &str| name.contains(part);
    let patches = |side, budget, percent| Price::Patches {
        side,
        budget,
        percent,
    };
    if let Some((version, variant)) = gpt_version(name) {
        return match version {
            (4, 0) if variant.starts_with("o-mini") => Price::Tiles {
                base: 2_833,
                each: 5_667,
            },
            (4, 1) if small("mini") => patches(2_048, 6_144, 162),
            (4, 1) if small("nano") => patches(2_048, 1_536, 246),
            (5, 0) if small("mini") => patches(2_048, 1_536, 120),
            (5, 0) if small("nano") => patches(2_048, 1_536, 150),
            (0..=4, _) => Price::Tiles {
                base: 85,
                each: 170,
            },
            (5, 0 | 1) => Price::Tiles {
                base: 70,
                each: 140,
            },
            (5, 2 | 3) => patches(2_048, 6_144, 120),
            (5, 4) => patches(2_048, 2_500, 120),
            (5, 5) => patches(6_000, 10_000, 120),
            _ => patches(65_535, 30_000, 120),
        };
    }
    if name.starts_with("o4-mini") {
        return patches(2_048, 1_536, 172);
    }
    if name.starts_with("o1") || name.starts_with("o3") {
        return Price::Tiles {
            base: 75,
            each: 150,
        };
    }
    let sharp = claude_version(name).is_some_and(|version| version >= (4, 7) || version.0 == 0);
    let (side, budget) = if sharp {
        (2_576, 4_784)
    } else {
        (1_568, 1_568)
    };
    Price::Squares { side, budget }
}

/// `size` with its longest side at most `limit`.
fn fit((width, height): (u64, u64), limit: u64) -> (u64, u64) {
    let longest = width.max(height);
    if longest <= limit {
        return (width, height);
    }
    let scaled = |side: u64| (side * limit / longest).max(1);
    (scaled(width), scaled(height))
}

fn cells((width, height): (u64, u64), side: u64) -> u64 {
    width.div_ceil(side) * height.div_ceil(side)
}

/// The largest size with the same proportions that meets both limits decides.
fn squares((width, height): (u64, u64), side: u64, budget: u64) -> u64 {
    let (long, short) = (width.max(height), width.min(height));
    let scaled = |to: u64| (to, ((2 * to * short + long) / (2 * long)).max(1));
    let fits = |size: (u64, u64)| size.0.next_multiple_of(28) <= side && cells(size, 28) <= budget;
    let (mut fitting, mut too_long) = (1, long + 1);
    while fitting + 1 < too_long {
        let middle = u64::midpoint(fitting, too_long);
        if fits(scaled(middle)) {
            fitting = middle;
        } else {
            too_long = middle;
        }
    }
    cells(scaled(fitting), 28)
}

/// Turns the refusal of a request with images into one that says what it is about. Any other
/// error comes back as it was.
pub(crate) fn blamed(messages: &[ChatMessage], error: LlmError) -> LlmError {
    let LlmError::Api { status, message } = error else {
        return error;
    };
    let sent_images = messages.iter().any(|message| !message.images.is_empty());
    match blame(&message).filter(|_| sent_images && ![401, 403, 429].contains(&status)) {
        Some(Blame::Model) => LlmError::ImagesUnsupported { message },
        Some(Blame::Image) => LlmError::ImageRefused { message },
        None if sent_images && status == 413 => LlmError::ImageRefused { message },
        None => LlmError::Api { status, message },
    }
}

enum Blame {
    /// The model sees no images at all.
    Model,
    /// It does not take this one.
    Image,
}

fn blame(why: &str) -> Option<Blame> {
    let why = why.to_ascii_lowercase();
    let has = |phrases: &[&str]| phrases.iter().any(|phrase| why.contains(phrase));
    // Servers that only know text complain about the form of the message.
    let only_text = [
        "content must be a string",
        "content should be a valid string",
    ];
    let not_a_string = ["should be a valid string", "str type expected"];
    if has(&only_text) || (has(&["content"]) && has(&not_a_string)) {
        return Some(Blame::Model);
    }
    if !has(&["image", "vision", "multimodal", "multi-modal"]) {
        return None;
    }
    let details = [
        "format",
        "formats",
        "type",
        "mime",
        "size",
        "dimension",
        "dimensions",
        "pixels",
        "large",
        "exceeds",
        "exceed",
        "corrupt",
        "decode",
        "valid",
    ];
    let inability = [
        "support image",
        "support vision",
        "support multimodal",
        "support multi-modal",
        "supports only text",
        "only supports text",
        "only supported by",
        "image_url is not supported",
        "unknown variant",
        "not a multimodal",
        "not multimodal",
        "at most 0 image",
        "input is not supported",
        "input is not enabled",
        "required for image input",
        "image input is not",
        "images are not supported",
        "image_url' is not supported",
        "accept image",
        "process images",
        "cannot see images",
    ];
    if has(&inability) {
        return Some(Blame::Model);
    }
    let mut words = why.split(|c: char| !c.is_ascii_alphanumeric());
    let about_it = words.any(|word| details.contains(&word)) || has(&["process image"]);
    about_it.then_some(Blame::Image)
}

/// What a model listing says about images. Each kind of server has its own place for it.
pub(crate) fn stated(card: &Value) -> Option<bool> {
    let flags = [
        // Anthropic
        "/capabilities/image_input/supported",
        "/capabilities/vision",
        // LiteLLM
        "/model_info/supports_vision",
        "/supports_vision",
    ];
    if let Some(flag) = flags.iter().find_map(|at| card.pointer(at)?.as_bool()) {
        return Some(flag);
    }
    // OpenRouter
    let kinds = ["/architecture/input_modalities", "/input_modalities"];
    let kinds = kinds.iter().find_map(|at| card.pointer(at)?.as_array())?;
    Some(kinds.iter().any(|kind| kind == "image"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use codevello_core::Image;
    use serde_json::json;

    fn image(width: u32, height: u32) -> Image {
        serde_json::from_value(json!({
            "id": "0", "format": "png", "width": width, "height": height, "bytes": 1,
        }))
        .unwrap()
    }

    #[test]
    fn names_say_who_sees_images_or_nothing() {
        let seeing = [
            "gpt-4o",
            "gpt-4o-mini-2024-07-18",
            "gpt-4-turbo",
            "openai/gpt-4.1",
            "gpt-5.6-terra",
            "gpt-6-astra",
            "o3",
            "o4-mini",
            "claude-opus-5-6",
            "claude-3-haiku-20240307",
            "anthropic.claude-sonnet-4-5",
            "qwen2.5-vl-7b",
            "llama-3.2-11b-vision",
        ];
        let blind = [
            "gpt-3.5-turbo",
            "gpt-4",
            "gpt-4-0613",
            "gpt-4-turbo-preview",
            "gpt-oss-120b",
            "o1-mini",
            "o3-mini-high",
            "claude-2.1",
        ];
        let open = [
            "prod-chat",
            "gpt-4o-audio-preview",
            "gpt-9",
            "mistral-large",
            "o11",
            "",
        ];
        for (names, expected) in [
            (&seeing[..], Some(true)),
            (&blind[..], Some(false)),
            (&open[..], None),
        ] {
            for name in names {
                assert_eq!(sees_images(name), expected, "{name}");
            }
        }
    }

    #[test]
    fn counts_as_the_providers_document_it() {
        let cases = [
            // The table in the Claude documentation, for both tiers.
            ("claude-sonnet-4-5", (200, 200), 64),
            ("claude-sonnet-4-5", (1000, 1000), 1296),
            ("claude-sonnet-4-5", (1920, 1080), 1560),
            ("claude-sonnet-4-5", (2000, 1500), 1564),
            ("claude-opus-5-6", (1920, 1080), 2691),
            ("claude-opus-5-6", (1500, 2000), 3888),
            ("claude-opus-5-6", (3840, 2160), 4784),
            // The examples in the documentation of OpenAI.
            ("gpt-6-astra", (1024, 1024), 1229),
            ("gpt-5.4", (2048, 2048), 3000),
            ("gpt-6-astra", (4096, 512), 2458),
            ("gpt-4o", (1024, 1024), 765),
            ("gpt-4o", (2048, 4096), 1105),
            ("prod-chat", (1000, 1000), 1296),
        ];
        for (model, (width, height), tokens) in cases {
            assert_eq!(
                image_tokens(model, &image(width, height)),
                tokens,
                "{model} {width}x{height}"
            );
        }
    }

    #[test]
    fn tells_a_blind_model_from_an_image_that_is_not_taken() {
        let mut with_image = ChatMessage::user("look");
        with_image.images = vec![image(1, 1)];
        let judge = |messages: &[ChatMessage], status, message: &str| {
            let message = message.to_owned();
            blamed(messages, LlmError::Api { status, message })
        };
        let blind = [
            "Invalid content type. image_url is only supported by certain models.",
            "No endpoints found that support image input",
            "messages[0]: unknown variant `image_url`, expected `text`",
            "'messages.0.content' : content must be a string",
            "body.messages.1.content: Input should be a valid string",
            "body.messages.1.content: str type expected",
            "this model is missing data required for image input",
            "text-model is not a multimodal model",
            "This model does not support image input.",
            "image input is not supported - hint: if this is unexpected, you may need to provide the mmproj",
        ];
        for message in blind {
            let error = judge(&[with_image.clone()], 400, message);
            assert!(
                matches!(error, LlmError::ImagesUnsupported { .. }),
                "{message}"
            );
        }
        let this_one = [
            "messages.0.content.0.image: image exceeds 5 MB maximum: 6291456 bytes > 5242880 bytes",
            "You uploaded an unsupported image. Please make sure your image has of one the following formats",
            "Could not process image",
        ];
        for message in this_one {
            let error = judge(&[with_image.clone()], 400, message);
            assert!(matches!(error, LlmError::ImageRefused { .. }), "{message}");
        }
        let elsewhere = [
            (401, "image input is not supported"),
            (429, "too many images of this size"),
            (400, "temperature is not supported"),
            (422, "body.user: Input should be a valid string"),
        ];
        for (status, message) in elsewhere {
            let error = judge(&[with_image.clone()], status, message);
            assert!(matches!(error, LlmError::Api { .. }), "{message}");
        }
        let error = judge(&[ChatMessage::user("hi")], 400, blind[0]);
        assert!(matches!(error, LlmError::Api { .. }), "no image was sent");
    }
}
