//! `acp`: serves an editor over standard input and output.
//!
//! Standard output carries protocol messages and nothing else; whatever is worth telling a
//! person goes to standard error, where editors keep it as the agent's log.

use crate::context::Context;
use anyhow::{ensure, Result};
use codevello_acp::{serve, Host};

pub async fn run(ctx: Context, dir_given: bool) -> Result<()> {
    // Dropped silently, `--dir` would look as if it decided where the agent works.
    ensure!(
        !dir_given,
        "--dir cannot be combined with acp: the editor names the directory of every session"
    );
    let host = Host {
        brand: ctx.brand,
        paths: ctx.paths,
        secrets: ctx.secrets,
        redactor: ctx.redactor,
        connect: Host::live_connections(),
        version: env!("CARGO_PKG_VERSION"),
    };
    serve(host, tokio::io::stdin(), tokio::io::stdout()).await?;
    Ok(())
}
