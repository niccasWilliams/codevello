//! `gitlab`: help with pipeline files, for any editor that speaks the Language Server Protocol.

use crate::cli::GitlabCommand;
use anyhow::{ensure, Result};
use std::io;

pub fn run(action: &GitlabCommand, dir_given: bool) -> Result<()> {
    match action {
        GitlabCommand::Lsp => {
            ensure!(
                !dir_given,
                "--dir cannot be combined with gitlab lsp: the editor names its folders"
            );
            codevello_gitlab::server::serve(io::stdin(), io::stdout().lock())?;
            Ok(())
        }
    }
}
