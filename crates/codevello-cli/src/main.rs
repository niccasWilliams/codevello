//! Command-line entry point: parses arguments and hands over to a command.

mod cli;
mod commands;
mod context;

use clap::Parser;
use cli::{Cli, Command};
use context::Context;
use std::time::Duration;
use tracing_subscriber::EnvFilter;

/// How long the end of the program waits for what still runs in its background.
const SHUTDOWN: Duration = Duration::from_secs(2);

fn main() -> anyhow::Result<()> {
    let runtime = tokio::runtime::Runtime::new()?;
    let outcome = runtime.block_on(run());
    // Without a limit this could wait for ever on Windows, where the output of a server that a
    // command left running is read on a thread that only ends with the server.
    runtime.shutdown_timeout(SHUTDOWN);
    outcome
}

async fn run() -> anyhow::Result<()> {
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
        Command::Gitlab(action) => commands::gitlab::run(&action, &ctx, dir_given),
    }
}
