//! Reading answers of servers of many versions: a field that is missing or of another type is
//! absent, never a reason to show nothing at all.

use serde_json::Value;

pub(crate) fn text(value: &Value, at: &str) -> Option<String> {
    let text = value.pointer(at)?.as_str()?;
    (!text.is_empty()).then(|| text.to_owned())
}

pub(crate) fn number(value: &Value, at: &str) -> Option<u64> {
    value.pointer(at)?.as_u64()
}

pub(crate) fn flag(value: &Value, at: &str) -> bool {
    value.pointer(at).and_then(Value::as_bool).unwrap_or(false)
}

pub(crate) fn list<'a>(value: &'a Value, at: &str) -> impl Iterator<Item = &'a Value> {
    let list = value.pointer(at).and_then(Value::as_array);
    list.into_iter().flatten()
}

/// Whole seconds of a duration, which GitLab gives as a fraction.
pub(crate) fn seconds(value: &Value, at: &str) -> Option<u64> {
    let seconds = value.pointer(at)?.as_f64()?;
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "not negative, and a duration beyond the range is cut to it"
    )]
    (seconds >= 0.0).then(|| seconds.round() as u64)
}
