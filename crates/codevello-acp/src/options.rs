//! What a session lets the editor choose: the permission mode, the model and how long it
//! reasons.

use crate::discovery::model_list;
use crate::rpc::RpcError;
use crate::META_PREFIX;
use codevello_core::{
    AppConfig, Effort, ModelCatalog, ModelProfile, PermissionMode, AUTO_MODE_WARNING, DEMO_PROFILE,
};
use codevello_llm::ModelFacts;
use serde_json::{json, Value};

pub(crate) const MODE: &str = "mode";
pub(crate) const MODEL: &str = "model";
pub(crate) const EFFORT: &str = "thought_level";
/// Chooses no effort: the model decides, and nothing is sent.
const DEFAULT_EFFORT: &str = "default";

const MODES: [(PermissionMode, &str, &str); 4] = [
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
    (
        PermissionMode::Auto,
        "Auto",
        "Changes and everyday commands in the project run without asking. Anything that reaches \
         further, deletes much or publishes still asks.",
    ),
];

/// The modes a session can be in: the one it is in, and whether the auto mode is on offer.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Modes {
    pub current: PermissionMode,
    pub auto: bool,
}

impl Modes {
    /// The entries for a list of choices, with the id under the name the list has for it.
    fn offered(self, id: &str) -> Vec<Value> {
        let modes = MODES
            .iter()
            .filter(|(mode, ..)| self.auto || *mode != PermissionMode::Auto);
        modes
            .map(|(mode, name, description)| {
                let mut entry = json!({ "name": name, "description": description });
                entry[id] = mode.label().into();
                if *mode == PermissionMode::Auto {
                    entry["_meta"] = json!({ format!("{META_PREFIX}warning"): AUTO_MODE_WARNING });
                }
                entry
            })
            .collect()
    }
}

/// The mode an editor names by the id it was given in [`mode_state`].
pub(crate) fn mode_named(id: &str) -> Option<PermissionMode> {
    MODES
        .iter()
        .find_map(|(mode, ..)| (mode.label() == id).then_some(*mode))
}

/// The protocol's older way to offer modes, for editors that do not read config options yet.
pub(crate) fn mode_state(modes: Modes) -> Value {
    json!({ "currentModeId": modes.current.label(), "availableModes": modes.offered("id") })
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
///
/// `facts` says what is known about a model of a connection.
pub(crate) fn config_options<F>(
    config: &AppConfig,
    modes: Modes,
    catalog: &ModelCatalog,
    facts: F,
) -> Value
where
    F: Fn(&str, &ModelProfile, &str) -> ModelFacts,
{
    let (active, profile) = config.active_model_profile();
    let mut options = vec![
        json!({
            "id": MODE,
            "name": "Permission mode",
            "description": "What the agent may do without asking",
            "category": "mode",
            "type": "select",
            "currentValue": modes.current.label(),
            "options": modes.offered("value"),
        }),
        json!({
            "id": MODEL,
            "name": "Model",
            "description": "The connection and model that answer",
            "category": "model",
            "type": "select",
            "currentValue": format!("{active}::{}", profile.model),
            "options": model_groups(config, catalog, &facts),
        }),
    ];
    let efforts = offered_efforts(profile, facts(active, profile, &profile.model));
    options.extend(effort_option(profile.reasoning_effort, &efforts));
    options.into()
}

/// The efforts to choose from; none where the model has none or nobody knows them. One that is
/// configured for a model nothing is known about is shown, because it is sent.
pub(crate) fn offered_efforts(profile: &ModelProfile, facts: ModelFacts) -> Vec<Effort> {
    let configured = || profile.reasoning_effort.into_iter().collect();
    facts.efforts.unwrap_or_else(configured)
}

/// The effort the editor names by a value of [`effort_option`], or why there is none.
pub(crate) fn effort_named(value: &str, offered: &[Effort]) -> Result<Option<Effort>, RpcError> {
    if value == DEFAULT_EFFORT {
        return Ok(None);
    }
    let effort = Effort::parse(value).filter(|effort| offered.contains(effort));
    let unknown = || RpcError::invalid_params(format!("unknown reasoning effort `{value}`"));
    effort.map(Some).ok_or_else(unknown)
}

fn effort_option(chosen: Option<Effort>, offered: &[Effort]) -> Option<Value> {
    if offered.is_empty() {
        return None;
    }
    // What is sent for a choice made for another model.
    let current = chosen.and_then(|effort| effort.nearest(offered));
    let choice = |effort: &Effort| {
        let (name, description) = effort_text(*effort);
        json!({ "value": effort.as_str(), "name": name, "description": description })
    };
    let default = json!({
        "value": DEFAULT_EFFORT,
        "name": "Model default",
        "description": "The model decides",
    });
    Some(json!({
        "id": EFFORT,
        "name": "Reasoning effort",
        "description": "How long the model thinks before it answers. More takes longer and costs more tokens.",
        "category": "thought_level",
        "type": "select",
        "currentValue": current.map_or(DEFAULT_EFFORT, Effort::as_str),
        "options": std::iter::once(default).chain(offered.iter().map(choice)).collect::<Vec<_>>(),
    }))
}

fn effort_text(effort: Effort) -> (&'static str, &'static str) {
    match effort {
        Effort::None => ("Off", "Answers at once"),
        Effort::Minimal => ("Minimal", "Hardly thinks"),
        Effort::Low => ("Low", "Quick, for simple tasks"),
        Effort::Medium => ("Medium", "For everyday work"),
        Effort::High => ("High", "For difficult problems"),
        Effort::XHigh => ("Extra high", "For long, demanding work"),
        Effort::Max => ("Maximum", "No holding back"),
    }
}

/// What an editor can show about a model: its limits and efforts, as far as they are known.
pub(crate) fn model_details(facts: &ModelFacts) -> Value {
    json!({
        "contextWindow": facts.window.tokens,
        "contextWindowSource": facts.window.source,
        "efforts": facts.efforts,
        "images": known(facts.images),
    })
}

/// `unknown` is not `no`: the endpoint decides then, and what it says is remembered.
pub(crate) fn known(fact: Option<bool>) -> &'static str {
    match fact {
        Some(true) => "yes",
        Some(false) => "no",
        None => "unknown",
    }
}

/// The models grouped by connection, each group named by the connection and where its
/// data goes. The demo is left out next to a real connection, unless it is in use.
fn model_groups<F>(config: &AppConfig, catalog: &ModelCatalog, facts: &F) -> Vec<Value>
where
    F: Fn(&str, &ModelProfile, &str) -> ModelFacts,
{
    let choices = model_choices(config);
    let in_use = config.active_model_profile().0;
    let is_real = |choice: &ModelChoice| choice.profile != DEMO_PROFILE;
    let hides_demo = in_use != DEMO_PROFILE && choices.iter().any(is_real);
    let shown = config.profiles.iter();
    let shown = shown.filter(|(name, _)| !hides_demo || *name != DEMO_PROFILE);
    let groups = shown.map(|(name, profile)| {
        let of_profile = choices.iter().filter(|choice| &choice.profile == name);
        let options: Vec<Value> = of_profile
            .map(|choice| {
                let mut details = model_details(&facts(name, profile, &choice.model));
                details["isNew"] = catalog.is_new(name, profile, &choice.model).into();
                let meta = json!({ format!("{META_PREFIX}model"): details });
                json!({ "value": choice.value, "name": choice.model, "_meta": meta })
            })
            .collect();
        let label = profile.effective_label(name);
        let boundary = profile.data_boundary.label();
        let meta = json!({ format!("{META_PREFIX}modelList"): model_list(name, profile, catalog) });
        json!({
            "group": name,
            "name": format!("{label} · {boundary}"),
            "options": options,
            "_meta": meta,
        })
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
    use codevello_agent::facts_by_name;

    fn by_name(_: &str, profile: &ModelProfile, model: &str) -> ModelFacts {
        facts_by_name(profile, model)
    }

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

    fn modes(current: PermissionMode) -> Modes {
        Modes {
            current,
            auto: true,
        }
    }

    #[test]
    fn every_mode_has_an_id_the_editor_can_send_back() {
        for (mode, ..) in MODES {
            assert_eq!(mode_named(mode.label()), Some(mode));
        }
        assert_eq!(mode_named("yolo"), None);
        assert_eq!(
            mode_state(modes(PermissionMode::AutoEdit))["currentModeId"],
            "auto-edit"
        );
    }

    #[test]
    fn the_auto_mode_is_offered_with_its_warning_or_not_at_all() {
        let mut modes = modes(PermissionMode::AskOnWrite);
        let state = mode_state(modes);
        let last = &state["availableModes"][3];
        assert_eq!(last["id"], "auto");
        assert_eq!(last["_meta"]["codevello/warning"], AUTO_MODE_WARNING);
        let options = config_options(&config(), modes, &ModelCatalog::default(), by_name);
        assert_eq!(options[0]["options"][3]["value"], "auto");

        modes.auto = false;
        let state = mode_state(modes);
        assert_eq!(state["availableModes"].as_array().unwrap().len(), 3);
        let options = config_options(&config(), modes, &ModelCatalog::default(), by_name);
        assert_eq!(options[0]["options"].as_array().unwrap().len(), 3);
    }

    #[test]
    fn models_are_grouped_by_connection_and_the_one_in_use_is_current() {
        let options = config_options(
            &config(),
            modes(PermissionMode::AskOnWrite),
            &ModelCatalog::default(),
            by_name,
        );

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
    }

    #[test]
    fn the_demo_is_offered_only_in_use_or_where_there_is_nothing_else() {
        let groups = |config: &AppConfig| {
            let modes = modes(PermissionMode::AskOnWrite);
            let options = config_options(config, modes, &ModelCatalog::default(), by_name);
            let groups = options[1]["options"].as_array().unwrap().iter();
            let names = groups.map(|group| group["group"].as_str().unwrap().to_owned());
            names.collect::<Vec<_>>()
        };
        let mut config = config();
        let demo = DEMO_PROFILE.to_owned();
        assert!(!groups(&config).contains(&demo));

        config.active_profile.clone_from(&demo);
        assert!(groups(&config).contains(&demo));

        config.profiles.retain(|name, _| *name == demo);
        config.active_profile = "gone".into();
        assert_eq!(groups(&config), [demo]);
    }

    #[test]
    fn the_effort_is_offered_as_the_model_in_use_knows_it() {
        use Effort::{High, Low, Max};
        // (model, configured, values, current)
        let cases: [(&str, Option<Effort>, &[&str], &str); 5] = [
            ("gpt-4.1", Some(High), &[], ""),
            ("o3", None, &["default", "low", "medium", "high"], "default"),
            (
                "o3",
                Some(Max),
                &["default", "low", "medium", "high"],
                "high",
            ),
            ("our-model", None, &[], ""),
            ("our-model", Some(Low), &["default", "low"], "low"),
        ];
        for (model, configured, values, current) in cases {
            let mut config = config();
            let profile = config.profiles.get_mut("team").unwrap();
            profile.model = model.into();
            profile.reasoning_effort = configured;
            let options = config_options(
                &config,
                modes(PermissionMode::AskOnWrite),
                &ModelCatalog::default(),
                by_name,
            );
            let Some(option) = options.get(2) else {
                assert!(values.is_empty(), "{model}");
                continue;
            };
            assert_eq!(option["category"], "thought_level");
            assert_eq!(option["currentValue"], current, "{model}");
            let offered = option["options"].as_array().unwrap().iter();
            let offered: Vec<_> = offered
                .map(|choice| choice["value"].as_str().unwrap())
                .collect();
            assert_eq!(offered, values, "{model}");
        }
        assert_eq!(effort_named("default", &[Low]).unwrap(), None);
        assert_eq!(effort_named("low", &[Low]).unwrap(), Some(Low));
        assert!(effort_named("max", &[Low]).is_err());
    }

    #[test]
    fn a_model_says_what_is_known_about_it() {
        let options = config_options(
            &config(),
            modes(PermissionMode::AskOnWrite),
            &ModelCatalog::default(),
            by_name,
        );
        let team = options[1]["options"].as_array().unwrap();
        let team = team.iter().find(|group| group["group"] == "team").unwrap();
        assert_eq!(
            team["options"][1]["_meta"]["codevello/model"],
            json!({
                "contextWindow": 200_000,
                "contextWindowSource": "known_model",
                "efforts": ["low", "medium", "high"],
                "images": "yes",
                "isNew": false,
            })
        );
    }
}
