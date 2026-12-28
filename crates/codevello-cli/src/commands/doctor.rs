//! `doctor`: a quick look at everything a session depends on.

use crate::commands::config::describe_docs;
use crate::commands::mcp::describe;
use crate::context::Context;
use anyhow::{bail, Result};
use codevello_core::{AppConfig, AuthType, ContextBundle, ThemeRegistry};
use std::env;

pub async fn run(ctx: &Context) -> Result<()> {
    let config = ctx.load_config()?;
    let (name, profile) = config.active_model_profile();
    let found = |exists| if exists { "found" } else { "not found" };
    let config_file = &ctx.paths.user_config_file;
    let config_found = found(config_file.exists());
    let context = ContextBundle::load(&ctx.workspace_root, &ctx.paths, &config.preferences);
    let context: Vec<&str> = context.sources.iter().map(|s| s.kind.label()).collect();
    let docs = describe_docs(&config, &ctx.workspace_root);
    let boundary = profile.data_boundary.label();
    let themes = ThemeRegistry::load(&ctx.paths).list().len();
    let proxy = env::var("HTTPS_PROXY").or_else(|_| env::var("https_proxy"));
    let proxy = proxy.map_or_else(|_| "none".to_owned(), |url| without_credentials(&url));

    println!("{} {}\n", ctx.brand.display_name, env!("CARGO_PKG_VERSION"));
    println!("Workspace       {}", ctx.workspace_root.display());
    println!("User config     {} ({config_found})", config_file.display());
    println!("Prompt context  {}", context.join(", "));
    println!("Knowledge       {docs}");
    println!("Active profile  {name} ({}, {boundary})", profile.model);
    println!("Base URL        {}", profile.base_url);
    println!("API key         {}", key_state(ctx, &config));
    let endpoint = match ctx.stored_key(name, profile) {
        Ok(key) => ctx.probe(profile, key).await,
        Err(unavailable) => Err(unavailable),
    };
    let reached = endpoint.is_ok();
    let endpoint = endpoint.map_or_else(|err| format!("failed: {err:#}"), |()| "ok".to_owned());
    println!("Model endpoint  {endpoint}");
    println!(
        "Themes          {themes} available, '{}' active",
        config.theme
    );
    println!("Proxy           {proxy}");

    let mcp = ctx.connect_mcp(&config).await;
    println!("MCP servers     {} configured", mcp.statuses().len());
    for status in mcp.statuses() {
        println!("  {}", describe(status));
    }
    // Printed in full first; the exit code then lets a script tell a working setup from a broken one.
    if !reached {
        bail!("the model endpoint did not answer the test request");
    }
    Ok(())
}

/// Reports a broken credential store instead of failing: diagnosing that is the point.
fn key_state(ctx: &Context, config: &AppConfig) -> String {
    let (name, profile) = config.active_model_profile();
    if profile.auth_type == AuthType::None {
        return "not needed".to_owned();
    }
    match ctx.secrets.get_secret(&profile.effective_key_ref(name)) {
        Ok(Some(_)) => "stored".to_owned(),
        Ok(None) => format!("missing, run `{} auth set {name}`", ctx.brand.app_id),
        Err(err) => format!("credential store unavailable: {err:#}"),
    }
}

/// Proxy URLs may embed `user:password@`, and doctor output ends up in bug reports.
fn without_credentials(proxy: &str) -> String {
    let Some((before, host)) = proxy.rsplit_once('@') else {
        return proxy.to_owned();
    };
    let scheme = before.find("://").map_or("", |end| &before[..end + 3]);
    format!("{scheme}***@{host}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::testing::context;
    use codevello_core::ModelProfile;

    #[test]
    fn proxy_credentials_are_not_printed() {
        // A login is joined to its address here, so that the source holds no address with
        // one in it: a secret scanner cannot tell an invented password from a leaked one.
        let behind = |login: &str, proxy: &str| [login, proxy].join("@");
        // (HTTPS_PROXY, printed)
        let cases = [
            (
                "http://proxy.corp:8080".to_owned(),
                "http://proxy.corp:8080",
            ),
            ("proxy.corp:8080".to_owned(), "proxy.corp:8080"),
            (
                behind("http://alice:s3cret", "proxy.corp:8080"),
                "http://***@proxy.corp:8080",
            ),
            (
                behind("alice:s3cret", "proxy.corp:8080"),
                "***@proxy.corp:8080",
            ),
            (
                behind("http://alice:p@ss", "proxy.corp"),
                "http://***@proxy.corp",
            ),
        ];
        for (proxy, printed) in cases {
            assert_eq!(without_credentials(&proxy), printed, "{proxy}");
        }
    }

    #[test]
    fn key_state_follows_the_active_profile() {
        let (_dir, ctx) = context();
        let mut config = AppConfig::default();
        assert_eq!(key_state(&ctx, &config), "not needed");

        config
            .profiles
            .insert("team".into(), ModelProfile::internal_template());
        config.active_profile = "team".into();
        assert!(key_state(&ctx, &config).starts_with("missing, run `"));

        ctx.secrets
            .set_secret("profile:team", "sk-very-secret-value")
            .unwrap();
        assert_eq!(key_state(&ctx, &config), "stored");
    }
}
