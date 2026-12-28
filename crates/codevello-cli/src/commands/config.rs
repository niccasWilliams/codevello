//! `config init`, `config path` and `config docs`.

use crate::cli::ConfigCommand;
use crate::context::Context;
use anyhow::{Context as _, Result};
use codevello_core::{brand, fsutil, knowledge, AppConfig, DEFAULT_INSTRUCTIONS};
use std::env;
use std::path::Path;

const CONFIG_TEMPLATE: &str = include_str!("../../templates/config.toml");

pub fn run(action: &ConfigCommand, ctx: &Context) -> Result<()> {
    match action {
        ConfigCommand::Path => {
            print_paths(ctx);
            Ok(())
        }
        ConfigCommand::Init { force } => init(ctx, *force),
        ConfigCommand::Docs { path, unset } => docs(ctx, path.as_deref(), *unset),
    }
}

fn print_paths(ctx: &Context) {
    let paths = &ctx.paths;
    let org_dir = paths.org_dir.as_ref().map_or_else(
        || format!("(none; set {} to use one)", brand::ENV_ORG_CONFIG_DIR),
        |dir| dir.display().to_string(),
    );
    println!("User config:    {}", paths.user_config_file.display());
    println!("Instructions:   {}", paths.user_instructions_file.display());
    println!("Themes:         {}", paths.user_themes_dir.display());
    println!("Sessions:       {}", paths.sessions_dir.display());
    println!("MCP audit log:  {}", paths.audit_log_file.display());
    println!("Org config:     {org_dir}");
}

/// Writes each missing file on its own, so running it after `setup` still yields an
/// instructions file to edit without touching the configuration.
fn init(ctx: &Context, force: bool) -> Result<()> {
    let paths = &ctx.paths;
    let bin = &ctx.brand.app_id;
    let config = CONFIG_TEMPLATE
        .replace("{name}", &ctx.brand.display_name)
        .replace("{bin}", bin);
    let files = [
        (&paths.user_config_file, config.as_str()),
        (&paths.user_instructions_file, DEFAULT_INSTRUCTIONS),
    ];

    paths.ensure_user_dirs()?;
    for (path, content) in files {
        if force || !path.exists() {
            fsutil::write_private(path, content.as_bytes())
                .with_context(|| format!("cannot write {}", path.display()))?;
            println!("Created  {}", path.display());
        } else {
            println!("Kept     {} (pass --force to overwrite)", path.display());
        }
    }
    println!("\nNext: connect your model endpoint with `{bin} setup`.");
    Ok(())
}

fn docs(ctx: &Context, path: Option<&str>, unset: bool) -> Result<()> {
    let mut config = ctx.load_config()?;
    if let Some(raw) = path {
        // Stored absolute: typed in a shell, a relative path means the folder it names right now.
        let dir = knowledge::resolve(raw, &env::current_dir()?)
            .with_context(|| format!("not an existing folder: {raw}"))?;
        config.preferences.docs_dir = Some(dir.to_string_lossy().into_owned());
    } else if unset {
        config.preferences.docs_dir = None;
    }
    if path.is_some() || unset {
        config.save_user_config(&ctx.paths)?;
    }
    println!(
        "Knowledge folder: {}",
        describe_docs(&config, &ctx.workspace_root)
    );
    Ok(())
}

pub fn describe_docs(config: &AppConfig, workspace_root: &Path) -> String {
    knowledge::describe(config.preferences.docs_dir.as_deref(), workspace_root)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::testing::context;
    use codevello_core::{
        ConfigPaths, ContextBundle, ContextSourceKind, DataBoundary, PermissionMode,
    };
    use std::fs;

    #[test]
    fn init_writes_a_template_that_sets_nothing() {
        let (dir, mut ctx) = context();
        let org = dir.path().join("org");
        fs::create_dir(&org).unwrap();
        let team = "active_profile = \"team\"\n[profiles.team]\nmodel = \"m\"\n\
                    [profiles.internal]\nbase_url = \"https://gateway.example/v1\"\n";
        fs::write(org.join("config.toml"), team).unwrap();
        ctx.paths = ConfigPaths::new(dir.path().join("config"), Some(org));

        init(&ctx, false).unwrap();

        let written = fs::read_to_string(&ctx.paths.user_config_file).unwrap();
        assert!(!written.contains("{name}") && !written.contains("{bin}"));
        let set: Vec<&str> = written
            .lines()
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .collect();
        assert!(set.is_empty(), "the template sets {set:?}");
        // What the organisation configured is still in effect.
        let config = ctx.load_config().unwrap();
        assert_eq!(config.active_profile, "team");
        assert_eq!(
            config.profiles["internal"].base_url,
            "https://gateway.example/v1"
        );
        assert_eq!(config.security.default_mode, PermissionMode::AskOnWrite);
    }

    #[test]
    fn every_template_setting_is_one_the_configuration_accepts() {
        let enabled: Vec<&str> = CONFIG_TEMPLATE
            .lines()
            .filter_map(|line| line.strip_prefix("# "))
            .filter(|line| line.starts_with('[') || line.contains(" = "))
            .collect();
        let dir = tempfile::tempdir().unwrap();
        let paths = ConfigPaths::new(dir.path().to_path_buf(), None);
        fs::write(&paths.user_config_file, enabled.join("\n")).unwrap();

        let config = AppConfig::load(&paths, dir.path()).unwrap();

        assert_eq!(
            config.profiles["internal"].data_boundary,
            DataBoundary::Internal
        );
        assert_eq!(config.preferences.language, "auto");
        assert!(config.mcp_servers.contains_key("files"));
    }

    #[test]
    fn init_keeps_existing_files_unless_forced() {
        let (_dir, ctx) = context();
        let instructions = &ctx.paths.user_instructions_file;
        ctx.paths.ensure_user_dirs().unwrap();
        fs::write(&ctx.paths.user_config_file, "theme = \"paper\"").unwrap();

        init(&ctx, false).unwrap();
        assert_eq!(ctx.load_config().unwrap().theme, "paper");
        assert_eq!(
            fs::read_to_string(instructions).unwrap(),
            DEFAULT_INSTRUCTIONS
        );

        fs::write(instructions, "Mine.").unwrap();
        init(&ctx, false).unwrap();
        assert_eq!(fs::read_to_string(instructions).unwrap(), "Mine.");

        init(&ctx, true).unwrap();
        assert_eq!(ctx.load_config().unwrap().theme, "ember");
        assert_eq!(
            fs::read_to_string(instructions).unwrap(),
            DEFAULT_INSTRUCTIONS
        );
    }

    #[test]
    fn docs_folder_is_stored_absolute_and_reaches_the_prompt_context() {
        let (dir, ctx) = context();
        let handbook = dir.path().join("handbook");
        fs::create_dir(&handbook).unwrap();
        fs::write(handbook.join("git.md"), "# Git\n").unwrap();

        assert!(docs(&ctx, Some("no/such/folder"), false).is_err());
        assert_eq!(
            describe_docs(&ctx.load_config().unwrap(), dir.path()),
            "not set"
        );

        docs(&ctx, Some(handbook.to_str().unwrap()), false).unwrap();
        let config = ctx.load_config().unwrap();
        let stored = dunce::canonicalize(&handbook).unwrap();
        assert_eq!(config.preferences.docs_dir.as_deref(), stored.to_str());
        let line = describe_docs(&config, dir.path());
        assert!(line.ends_with("handbook, documents: 1"), "{line}");
        let bundle = ContextBundle::load(&ctx.workspace_root, &ctx.paths, &config.preferences);
        let index = |source: &&codevello_core::ContextSource| {
            source.kind == ContextSourceKind::KnowledgeIndex
        };
        assert!(bundle
            .sources
            .iter()
            .find(index)
            .unwrap()
            .content
            .contains("@docs/git.md: Git"));

        fs::remove_dir_all(&handbook).unwrap();
        assert!(describe_docs(&config, dir.path()).ends_with("(not found)"));

        docs(&ctx, None, true).unwrap();
        assert_eq!(ctx.load_config().unwrap().preferences.docs_dir, None);
    }
}
