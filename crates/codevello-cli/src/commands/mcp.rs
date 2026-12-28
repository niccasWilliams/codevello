//! `mcp`: list the configured servers and manage their OAuth sign-in.

use crate::cli::McpCommand;
use crate::commands::auth::read_secret;
use crate::context::Context;
use anyhow::{ensure, Context as _, Result};
use codevello_auth::OAuthTokenBundle;
use codevello_core::{AppConfig, McpServerConfig};
use codevello_mcp::{
    is_secret_name, secret_account, secret_names, secret_reference, McpServerHealth,
    McpServerStatus, SignIn,
};

pub async fn run(action: McpCommand, ctx: &Context) -> Result<()> {
    let config = ctx.load_config()?;
    match action {
        McpCommand::List => {
            let manager = ctx.connect_mcp(&config).await;
            if manager.statuses().is_empty() {
                let bin = &ctx.brand.app_id;
                println!("No MCP servers configured. `{bin} config init` writes an example.");
            }
            for status in manager.statuses() {
                println!("{}", describe(status));
                for tool in &status.tools {
                    let description = tool.description.as_deref().unwrap_or("-");
                    println!(
                        "    {}",
                        printable(&format!("{}: {description}", tool.name))
                    );
                }
            }
        }
        McpCommand::Login { server } => login(&config, &server, ctx).await?,
        McpCommand::Secret { server, name } => set_secret(&config, &server, &name, ctx)?,
        McpCommand::Logout { server } => {
            OAuthTokenBundle::delete_from_store(ctx.secrets.as_ref(), &server)?;
            println!("Removed the OAuth token for '{server}'.");
        }
    }
    Ok(())
}

/// One line per server, shared with `doctor`.
pub fn describe(status: &McpServerStatus) -> String {
    let health = match &status.health {
        McpServerHealth::Connected { tool_count } => format!("connected, {tool_count} tools"),
        McpServerHealth::AuthRequired { detail } => format!("sign-in required: {detail}"),
        McpServerHealth::Error { detail, .. } => format!("error: {detail}"),
        McpServerHealth::Starting => "starting".to_owned(),
        McpServerHealth::Disabled => "disabled".to_owned(),
    };
    let line = format!("{} [{}]: {health}", status.name, status.transport_label);
    printable(&line)
}

/// Text from a server on one line and without the escape sequences that could
/// rewrite what the terminal shows.
fn printable(text: &str) -> String {
    text.replace(char::is_control, " ")
}

async fn login(config: &AppConfig, server: &str, ctx: &Context) -> Result<()> {
    let entry = configured(config, server)?;
    let store = ctx.secrets.as_ref();
    let sign_in = SignIn::begin(server, entry, store, ctx.redactor.clone()).await?;
    println!("Opening the browser to sign in to '{server}'. If it does not open, visit:\n");
    println!("  {}\n", sign_in.authorize_url());
    sign_in.in_browser(store).await?;
    println!("Signed in. The token is kept in the OS credential store.");
    Ok(())
}

fn configured<'a>(config: &'a AppConfig, server: &str) -> Result<&'a McpServerConfig> {
    config
        .mcp_servers
        .get(server)
        .with_context(|| format!("no MCP server named '{server}' is configured"))
}

/// Stores a value the configuration of `server` refers to as `${secret:<name>}`.
fn set_secret(config: &AppConfig, server: &str, name: &str, ctx: &Context) -> Result<()> {
    let entry = configured(config, server)?;
    ensure!(
        is_secret_name(name),
        "a name consists of up to 64 letters, digits, `_`, `.` and `-`"
    );
    let value = read_secret(&format!("Value of {name} for '{server}': "))?;
    ensure!(!value.is_empty(), "no value entered");
    ctx.secrets
        .set_secret(&secret_account(server, name), &value)?;
    println!("Stored in the OS credential store.");
    if !secret_names(&entry.transport)
        .iter()
        .any(|used| used == name)
    {
        let reference = secret_reference(name);
        println!("The configuration of '{server}' does not refer to it yet: write {reference}.");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::testing::context;
    use codevello_mcp::McpProblem;
    use std::fs;

    const SERVERS: &str = r#"
        [mcp_servers.docs]
        type = "streamable_http"
        url = "https://mcp.example.com/mcp"
        [mcp_servers.docs.oauth]
        client_id = "client-1"

        [mcp_servers.open]
        type = "streamable_http"
        url = "https://open.example.com/mcp"

        [mcp_servers.local]
        enabled = false
        type = "stdio"
        command = "npx"
    "#;

    fn config(ctx: &Context) -> AppConfig {
        ctx.paths.ensure_user_dirs().unwrap();
        fs::write(&ctx.paths.user_config_file, SERVERS).unwrap();
        ctx.load_config().unwrap()
    }

    #[tokio::test]
    async fn login_needs_a_server_with_oauth_settings() {
        let (_dir, ctx) = context();
        let config = config(&ctx);

        for server in ["open", "local", "missing"] {
            let error = login(&config, server, &ctx).await.err().unwrap();
            assert!(error.to_string().contains(server), "{error}");
        }
    }

    #[test]
    fn server_text_cannot_control_the_terminal() {
        let status = McpServerStatus {
            name: "docs".into(),
            description: String::new(),
            transport_label: "stdio".into(),
            read_only: false,
            health: McpServerHealth::Error {
                problem: McpProblem::Server,
                detail: "\u{1b}[2Jgone\r\nfine\u{9b}".into(),
            },
            tools: Vec::new(),
        };
        assert_eq!(describe(&status), "docs [stdio]: error:  [2Jgone  fine ");
    }

    #[tokio::test]
    async fn disabled_servers_are_listed_without_connecting() {
        let (_dir, ctx) = context();
        let mut config = config(&ctx);
        config.mcp_servers.retain(|name, _| name == "local");

        let manager = ctx.connect_mcp(&config).await;

        let lines: Vec<String> = manager.statuses().iter().map(describe).collect();
        assert_eq!(lines, ["local [stdio]: disabled"]);
    }
}
