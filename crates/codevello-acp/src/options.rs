//! What a session lets the editor choose: the permission mode and the model.

use codevello_core::{AppConfig, PermissionMode};
use serde_json::{json, Value};

pub(crate) const MODE: &str = "mode";
pub(crate) const MODEL: &str = "model";

const MODES: [(PermissionMode, &str, &str); 3] = [
    (
        PermissionMode::ReadOnly,
        "Read-only",
        "Read and search. File and MCP writes are refused; each shell command asks.",
    ),
    (
        PermissionMode::AskOnWrite,
        "Ask",
        "Every file change is shown as a diff and needs your approval.",
    ),
    (
        PermissionMode::AutoEdit,
        "Auto-edit",
        "An edit tool you approved for the session applies its changes without asking again.",
    ),
];

/// The mode an editor names by the id it was given in [`mode_state`].
pub(crate) fn mode_named(id: &str) -> Option<PermissionMode> {
    MODES
        .iter()
        .find_map(|(mode, ..)| (mode.label() == id).then_some(*mode))
}

/// The protocol's older way to offer modes, for editors that do not read config options yet.
pub(crate) fn mode_state(current: PermissionMode) -> Value {
    let modes: Vec<Value> = MODES
        .iter()
        .map(|(mode, name, description)| {
            json!({ "id": mode.label(), "name": name, "description": description })
        })
        .collect();
    json!({ "currentModeId": current.label(), "availableModes": modes })
}

/// A model of a connection, as the value an editor sends back to choose it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ModelChoice {
    pub value: String,
    pub profile: String,
    pub model: String,
}

/// Every model the user can switch to: those of each connection, the one in use first
/// where the connection does not list it.
pub(crate) fn model_choices(config: &AppConfig) -> Vec<ModelChoice> {
    let mut choices = Vec::new();
    for (name, profile) in &config.profiles {
        let mut models: Vec<&String> = Vec::new();
        for model in std::iter::once(&profile.model).chain(&profile.available_models) {
            if !model.is_empty() && !models.contains(&model) {
                models.push(model);
            }
        }
        choices.extend(models.into_iter().map(|model| ModelChoice {
            value: format!("{name}::{model}"),
            profile: name.clone(),
            model: model.clone(),
        }));
    }
    choices
}

/// Makes `choice` the connection and model that answer.
pub(crate) fn choose(config: &mut AppConfig, choice: &ModelChoice) {
    config.active_profile.clone_from(&choice.profile);
    if let Some(profile) = config.profiles.get_mut(&choice.profile) {
        profile.model.clone_from(&choice.model);
    }
}

/// Goes back to the connection a saved conversation used, and to its model while the
/// connection still offers it. Another connection may send the conversation somewhere else,
/// so whether the old one still exists is returned.
pub(crate) fn choose_again(config: &mut AppConfig, profile: &str, model: &str) -> bool {
    let mut offered = model_choices(config).into_iter();
    if let Some(choice) = offered.find(|c| c.profile == profile && c.model == model) {
        choose(config, &choice);
        return true;
    }
    let exists = config.profiles.contains_key(profile);
    if exists {
        profile.clone_into(&mut config.active_profile);
    }
    exists
}

/// The complete list of options with their current values, as every answer about them
/// carries it.
pub(crate) fn config_options(config: &AppConfig, mode: PermissionMode) -> Value {
    let modes: Vec<Value> = MODES
        .iter()
        .map(|(mode, name, description)| {
            json!({ "value": mode.label(), "name": name, "description": description })
        })
        .collect();
    let (active, profile) = config.active_model_profile();
    json!([
        {
            "id": MODE,
            "name": "Permission mode",
            "description": "What the agent may do without asking",
            "category": "mode",
            "type": "select",
            "currentValue": mode.label(),
            "options": modes,
        },
        {
            "id": MODEL,
            "name": "Model",
            "description": "The connection and model that answer",
            "category": "model",
            "type": "select",
            "currentValue": format!("{active}::{}", profile.model),
            "options": model_groups(config),
        },
    ])
}

/// The models grouped by connection, each group named by the connection and where its
/// data goes.
fn model_groups(config: &AppConfig) -> Vec<Value> {
    let choices = model_choices(config);
    let groups = config.profiles.iter().map(|(name, profile)| {
        let of_profile = choices.iter().filter(|choice| &choice.profile == name);
        let options: Vec<Value> = of_profile
            .map(|choice| json!({ "value": choice.value, "name": choice.model }))
            .collect();
        let label = profile.effective_label(name);
        let boundary = profile.data_boundary.label();
        json!({ "group": name, "name": format!("{label} · {boundary}"), "options": options })
    });
    groups
        .filter(|group| {
            group["options"]
                .as_array()
                .is_some_and(|models| !models.is_empty())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use codevello_core::ModelProfile;

    fn config() -> AppConfig {
        let mut config = AppConfig::default();
        let team = ModelProfile {
            model: "gpt-4.1".into(),
            available_models: vec!["o3".into(), "gpt-4.1".into()],
            ..ModelProfile::internal_template()
        };
        config.profiles.insert("team".into(), team);
        config.active_profile = "team".into();
        config
    }

    #[test]
    fn every_mode_has_an_id_the_editor_can_send_back() {
        for (mode, ..) in MODES {
            assert_eq!(mode_named(mode.label()), Some(mode));
        }
        assert_eq!(mode_named("yolo"), None);
        assert_eq!(
            mode_state(PermissionMode::AutoEdit)["currentModeId"],
            "auto-edit"
        );
    }

    #[test]
    fn models_are_grouped_by_connection_and_the_one_in_use_is_current() {
        let options = config_options(&config(), PermissionMode::AskOnWrite);

        assert_eq!(options[0]["currentValue"], "ask");
        assert_eq!(options[1]["currentValue"], "team::gpt-4.1");
        let groups = options[1]["options"].as_array().unwrap();
        let team = groups
            .iter()
            .find(|group| group["group"] == "team")
            .unwrap();
        let values: Vec<&str> = team["options"]
            .as_array()
            .unwrap()
            .iter()
            .map(|option| option["value"].as_str().unwrap())
            .collect();
        assert_eq!(values, ["team::gpt-4.1", "team::o3"]);
        assert!(groups.iter().any(|group| group["group"] == "demo"));
    }
}
