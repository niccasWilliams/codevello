//! Recognises the many ways an endpoint says that a request is too long for the model.

const CODES: [&str; 2] = ["context_length_exceeded", "exceed_context_size_error"];
const PHRASES: [&str; 9] = [
    "maximum context length",
    "exceeds the context window",
    "exceed the context window",
    "exceed context limit",
    "exceeds the available context size",
    "exceed the configured limit",
    "contextwindowexceeded",
    "prompt is too long",
    "input is too long",
];
/// What stands directly in front of the limit where a message names it.
const BEFORE_LIMIT: [&str; 6] = [
    "maximum context length is ",
    "maximum context length of ",
    "configured limit of ",
    "available context size (",
    "context window of ",
    "tokens > ",
];

/// Whether the error means that the request does not fit into the context window.
pub(crate) fn is_overflow(code: &str, message: &str) -> bool {
    let message = message.to_ascii_lowercase();
    CODES.contains(&code) || PHRASES.iter().any(|phrase| message.contains(phrase))
}

/// The limit in tokens the message names, if it does.
pub(crate) fn named_limit(message: &str) -> Option<usize> {
    let message = message.to_ascii_lowercase();
    BEFORE_LIMIT.iter().find_map(|marker| {
        let (_, rest) = message.split_once(marker)?;
        let digits = rest.chars().take_while(|c| c.is_ascii_digit() || *c == ',');
        let digits: String = digits.filter(char::is_ascii_digit).collect();
        digits.parse().ok().filter(|limit| *limit > 0)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_a_full_context_window_and_the_limit_it_names() {
        // (code, message, limit)
        let cases = [
            ("", "This model's maximum context length is 8192 tokens. However, your messages resulted in 9000 tokens.", Some(8_192)),
            ("context_length_exceeded", "Your input exceeds the context window of this model. Please adjust your input and try again.", None),
            ("", "Input tokens exceed the configured limit of 272,000 tokens. Your messages resulted in 280,000 tokens.", Some(272_000)),
            ("", "prompt is too long: 210000 tokens > 200000 maximum", Some(200_000)),
            ("exceed_context_size_error", "request (12000 tokens) exceeds the available context size (8192 tokens), try increasing it", Some(8_192)),
            ("", "litellm.ContextWindowExceededError: too long", None),
        ];
        for (code, message, limit) in cases {
            assert!(is_overflow(code, message), "{message}");
            assert_eq!(named_limit(message), limit, "{message}");
        }
    }

    #[test]
    fn other_refusals_are_not_mistaken_for_it() {
        let cases = [
            "max_tokens is too large: 100000. This model supports at most 16384 completion tokens",
            "Unsupported parameter: 'temperature' is not supported with this model.",
            "Rate limit reached: 30000 tokens per minute",
        ];
        for message in cases {
            assert!(!is_overflow("invalid_request_error", message), "{message}");
        }
    }
}
