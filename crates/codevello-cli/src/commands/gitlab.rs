//! `gitlab`: help with pipeline files, for any editor that speaks the Language Server Protocol.

use crate::cli::GitlabCommand;
use crate::context::Context;
use anyhow::{ensure, Result};
use codevello_forge::Lookup;
use std::io;
use std::sync::Arc;
use tokio::runtime::Handle;

pub fn run(action: &GitlabCommand, ctx: &Context, dir_given: bool) -> Result<()> {
    match action {
        GitlabCommand::Lsp => {
            ensure!(
                !dir_given,
                "--dir cannot be combined with gitlab lsp: the editor names its folders"
            );
            let origin = Arc::new(Lookup::new(
                ctx.paths.user_dir.clone(),
                ctx.secrets.clone(),
                ctx.redactor.clone(),
                Handle::current(),
            ));
            codevello_gitlab::server::serve(io::stdin(), io::stdout().lock(), Some(origin))?;
            Ok(())
        }
    }
}
