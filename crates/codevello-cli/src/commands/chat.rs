//! The interactive session: wires the configuration into the terminal UI.

use crate::cli::{Mode, SessionArgs};
use crate::context::Context;
use anyhow::{bail, Result};
use codevello_core::{
    knowledge, AppConfig, ContextBundle, PermissionMode, PolicyEngine, SessionStore, ThemeRegistry,
};
use codevello_tui::{run_tui, TuiBootstrap};
use std::sync::Arc;
use tokio::sync::RwLock;

pub async fn run(args: SessionArgs, ctx: Context) -> Result<()> {
    let mut config = ctx.load_config()?;
    let mode = args.mode.map_or(config.security.default_mode, Into::into);
    // Told at the start of the session, unless another mode was chosen for it.
    config.names_retired_mode = match args.mode {
        Some(mode) => mode == Mode::Retired,
        None => config.names_retired_mode,
    };
    apply_overrides(&mut config, args)?;

    let mut policy = PolicyEngine::new(
        ctx.workspace_root.clone(),
        mode,
        config.security.allow_shell_commands,
        config.security.require_diff_confirmation,
    );
    policy.set_allow_auto_mode(config.security.allow_auto_mode);
    if mode == PermissionMode::Auto {
        policy.set_mode(mode).map_err(anyhow::Error::msg)?;
    }
    let docs_dir = config.preferences.docs_dir.as_deref();
    policy.set_docs_dir(knowledge::locate(docs_dir, &ctx.workspace_root));
    policy.set_allow_other_repositories(config.security.allow_other_repositories);
    policy.set_readable_folders(&config.security.readable_folders);
    let mcp = ctx.connect_mcp(&config).await;
    let workspace_name = ctx.workspace_root.file_name().map_or_else(
        || "workspace".into(),
        |name| name.to_string_lossy().into_owned(),
    );

    run_tui(TuiBootstrap {
        theme_registry: ThemeRegistry::load(&ctx.paths),
        context: ContextBundle::load(&ctx.workspace_root, &ctx.paths, &config.preferences),
        session_store: SessionStore::new(ctx.paths.sessions_dir.clone(), ctx.redactor.clone()),
        policy: Arc::new(RwLock::new(policy)),
        mcp: Arc::new(RwLock::new(mcp)),
        brand: ctx.brand,
        paths: ctx.paths,
        config,
        workspace_root: ctx.workspace_root,
        workspace_name,
        secret_store: ctx.secrets,
        redactor: ctx.redactor,
    })
    .await?;
    Ok(())
}

fn apply_overrides(config: &mut AppConfig, args: SessionArgs) -> Result<()> {
    if let Some(profile) = args.profile {
        if !config.profiles.contains_key(&profile) {
            let known: Vec<&str> = config.profiles.keys().map(String::as_str).collect();
            bail!(
                "unknown profile '{profile}'; configured profiles: {}",
                known.join(", ")
            );
        }
        config.active_profile = profile;
    }
    if let Some(model) = args.model {
        if let Some(profile) = config.profiles.get_mut(&config.active_profile) {
            profile.model = model;
        }
    }
    if let Some(theme) = args.theme {
        config.theme = theme;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use codevello_core::ModelProfile;

    fn config() -> AppConfig {
        let mut config = AppConfig::default();
        config
            .profiles
            .insert("team".into(), ModelProfile::internal_template());
        config
    }

    #[test]
    fn overrides_apply_to_the_selected_profile_only() {
        let mut config = config();
        let args = SessionArgs {
            profile: Some("team".into()),
            model: Some("gpt-5".into()),
            theme: Some("paper".into()),
            mode: None,
        };

        apply_overrides(&mut config, args).unwrap();

        assert_eq!(config.active_profile, "team");
        assert_eq!(config.profiles["team"].model, "gpt-5");
        assert_ne!(config.profiles["demo"].model, "gpt-5");
        assert_eq!(config.theme, "paper");
    }

    #[test]
    fn unknown_profile_is_an_error_that_lists_the_alternatives() {
        let mut config = config();
        let args = SessionArgs {
            profile: Some("typo".into()),
            ..SessionArgs::default()
        };

        let error = apply_overrides(&mut config, args).unwrap_err().to_string();

        assert!(
            error.contains("typo") && error.contains("demo, team"),
            "{error}"
        );
        assert_eq!(config.active_profile, "demo");
    }
}
