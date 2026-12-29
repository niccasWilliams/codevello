//! The connection test as the editor shows it: what works, what does not, and what to do.

use crate::options::{known, model_details};
use codevello_core::{is_exposed, ModelProfile, SecretRedactor, WireApi};
use codevello_llm::{CheckReport, LlmError, ModelInfo, ToolCheck};
use serde_json::{json, Value};
use url::Url;

const TOOLS_UNUSED: &str = "The model answered, but did not call the tool it was asked to call. \
    Without tool calls it can neither read nor change files.";
const TOOLS_REFUSED: &str = "The endpoint refuses requests that offer tools.";
const TOOLS_ADVICE: &str = "Choose a model that supports tool calls, or switch them on at the \
    server (vLLM: `--enable-auto-tool-choice` with a tool parser).";

/// What there is to say before a model was asked: what the endpoint lists. Neither good nor
/// bad news, so `ok` says neither.
pub(super) fn without_model(profile: &ModelProfile, listed: &[ModelInfo]) -> Value {
    let models: Vec<&str> = listed.iter().map(|model| model.id.as_str()).collect();
    json!({
        "status": "chooseModel",
        "ok": null,
        "error": null,
        "models": models,
        "modelDetails": listed.iter().map(details).collect::<Vec<_>>(),
        "warning": exposure_warning(profile),
        "suggestion": null,
        "checks": [],
    })
}

/// `outcome` is why no test was possible, or what it found.
pub(super) fn of(
    profile: &ModelProfile,
    listed: &[ModelInfo],
    outcome: Result<CheckReport, String>,
    redactor: &SecretRedactor,
) -> Value {
    let redact = |error: &LlmError| redactor.redact(&error.to_string());
    let mut report = without_model(profile, listed);
    report["status"] = "failed".into();
    report["ok"] = false.into();
    let found = match outcome {
        Ok(found) => found,
        Err(why) => {
            report["error"] = why.into();
            return report;
        }
    };
    let answered = found.answer.is_ok();
    let failed = found.answer.as_ref().err();
    report["status"] = if answered { "ok" } else { "failed" }.into();
    report["ok"] = answered.into();
    report["error"] = failed.map(redact).into();
    report["suggestion"] = failed.and_then(advice).into();

    let mut checks = vec![json!({
        "id": "answer",
        "status": if answered { "ok" } else { "failed" },
        "message": failed.map_or_else(|| format!("{} answers.", profile.model), redact),
    })];
    let api = found.facts.api.map(|api| match api {
        WireApi::Responses => ("responses", "/responses"),
        WireApi::Chat | WireApi::Auto => ("chat", "/chat/completions"),
    });
    if let Some((name, path)) = api {
        report["api"] = name.into();
        let message = format!("The endpoint is spoken to at `{path}`.");
        checks.push(json!({ "id": "api", "status": "ok", "message": message }));
    }
    let tools = match &found.tools {
        ToolCheck::Works => Some(("ok", "The model calls tools.".to_owned())),
        ToolCheck::Unused => Some(("warning", TOOLS_UNUSED.to_owned())),
        ToolCheck::Refused(why) => Some(("failed", format!("{TOOLS_REFUSED} {}", redact(why)))),
        ToolCheck::Untested => None,
    };
    if let Some((status, message)) = tools {
        if !found.tools.works() {
            report["suggestion"] = TOOLS_ADVICE.into();
            if report["warning"].is_null() {
                report["warning"] = format!("{message} {TOOLS_ADVICE}").into();
            }
        }
        checks.push(json!({ "id": "tools", "status": status, "message": message }));
    }
    report["checks"] = checks.into();
    if answered {
        report["model"] = model_details(&found.facts);
    }
    report
}

fn details(model: &ModelInfo) -> Value {
    json!({
        "id": model.id,
        "contextWindow": model.context_window,
        "efforts": model.efforts,
        "tools": model.tools,
        "images": known(model.images),
    })
}

/// The next step, where the error itself does not name one that fits a form.
fn advice(error: &LlmError) -> Option<&'static str> {
    Some(match error {
        LlmError::MissingApiKey => "Enter an API key.",
        LlmError::Unauthorized(_) => "Check the API key and the way it is sent (`authType`).",
        LlmError::Api { status: 403, .. } => {
            "Ask whoever runs the endpoint to allow this key to use the model."
        }
        LlmError::Api { status: 404, .. } => {
            "Check the base URL, which usually ends in `/v1`, and choose a model from the list."
        }
        LlmError::Network(_) => "Check the address, the VPN and the proxy settings.",
        LlmError::Timeout(_) => {
            "Try again; a local model may still be loading. Otherwise raise the time limit."
        }
        LlmError::Parse(_) => "Check the base URL: something other than a model API answered.",
        _ => return None,
    })
}

/// What the user should know about an address before sending code to it.
fn exposure_warning(profile: &ModelProfile) -> Option<&'static str> {
    let exposed = Url::parse(&profile.base_url).is_ok_and(|url| is_exposed(&url));
    exposed.then_some(
        "This address is not encrypted; your code travels in clear. An API key is only sent \
         there with `allow_insecure_http = true` in the connection.",
    )
}
