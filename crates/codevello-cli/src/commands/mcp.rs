//! `mcp`: list the configured servers and manage their OAuth sign-in.

use crate::cli::McpCommand;
use crate::context::Context;
use anyhow::{bail, Context as _, Result};
use codevello_auth::{LoginRequest, OAuthTokenBundle, PkceLogin};
use codevello_core::{is_exposed, is_loopback, AppConfig, McpTransportConfig, OAuthConfig};
use codevello_mcp::{http_client, sign_in_challenge, HttpServer, McpServerHealth, McpServerStatus};
use reqwest::redirect::Policy;

const MAX_REDIRECTS: usize = 5;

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
        McpServerHealth::Error { detail } => format!("error: {detail}"),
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
    let (server_settings, oauth) = oauth_settings(config, server)?;
    let request = LoginRequest {
        mcp_url: server_settings.url,
        config: oauth,
        challenge: sign_in_challenge(server_settings, ctx.redactor.clone()).await?,
        previous: OAuthTokenBundle::load_from_store(ctx.secrets.as_ref(), server),
    };
    let login = PkceLogin::begin(&http_client(discovery_redirects())?, request).await?;
    println!("Opening the browser to sign in to '{server}'. If it does not open, visit:\n");
    println!("  {}\n", login.authorize_url());

    // Unlike the public discovery documents, the code must not follow a redirect elsewhere.
    let tokens = login.complete(&http_client(Policy::none())?).await?;
    tokens.save_to_store(ctx.secrets.as_ref(), server)?;
    println!("Signed in. The token is kept in the OS credential store.");
    Ok(())
}

/// Follows redirects, but neither from elsewhere to this machine nor out of TLS.
fn discovery_redirects() -> Policy {
    Policy::custom(|attempt| {
        let enters = is_loopback(attempt.url()) && !attempt.previous().iter().all(is_loopback);
        if enters || is_exposed(attempt.url()) || attempt.previous().len() > MAX_REDIRECTS {
            attempt.stop()
        } else {
            attempt.follow()
        }
    })
}

fn oauth_settings<'a>(
    config: &'a AppConfig,
    server: &str,
) -> Result<(HttpServer<'a>, &'a OAuthConfig)> {
    let entry = config
        .mcp_servers
        .get(server)
        .with_context(|| format!("no MCP server named '{server}' is configured"))?;
    let McpTransportConfig::StreamableHttp {
        url,
        headers,
        oauth: Some(oauth),
        allow_insecure_http,
    } = &entry.transport
    else {
        bail!("MCP server '{server}' has no [mcp_servers.{server}.oauth] section to sign in with");
    };
    let settings = HttpServer {
        url,
        headers,
        oauth: Some(oauth),
        allow_insecure_http: *allow_insecure_http,
    };
    Ok((settings, oauth))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::testing::context;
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

    #[test]
    fn login_needs_a_server_with_oauth_settings() {
        let (_dir, ctx) = context();
        let config = config(&ctx);

        let (settings, oauth) = oauth_settings(&config, "docs").unwrap();
        assert_eq!(
            (settings.url, oauth.client_id.as_str()),
            ("https://mcp.example.com/mcp", "client-1")
        );
        for server in ["open", "local", "missing"] {
            let error = oauth_settings(&config, server).err().unwrap().to_string();
            assert!(error.contains(server), "{error}");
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
