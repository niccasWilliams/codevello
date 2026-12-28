//! Command-line entry point: parses arguments and hands over to a command.

mod cli;
mod commands;
mod context;

use clap::Parser;
use cli::{Cli, Command};
use context::Context;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let dir_given = cli.dir.is_some();
    let ctx = Context::new(cli.dir)?;

    let Some(command) = cli.command else {
        return commands::chat::run(cli.session, ctx).await;
    };
    // Dropped silently, `--mode read-only doctor` would look as if it had been honoured.
    anyhow::ensure!(
        !cli.session.any_given(),
        "--profile, --model, --theme and --mode describe a session and cannot be combined with \
         a command; a command's own options follow its name"
    );
    // Only plain commands log to stderr; the interactive UI owns the terminal.
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn".into()))
        .init();
    match command {
        Command::Setup(args) => commands::setup::run(args, &ctx).await,
        Command::Config(action) => commands::config::run(&action, &ctx),
        Command::Auth(action) => commands::auth::run(action, &ctx),
        Command::Mcp(action) => commands::mcp::run(action, &ctx).await,
        Command::Doctor => commands::doctor::run(&ctx).await,
        Command::Acp => commands::acp::run(ctx, dir_given).await,
    }
}
