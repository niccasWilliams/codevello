//! The terminal user interface: a Ratatui front end for the coding agent.

mod app;
mod commands;
mod composer;
mod input;
mod layout;
mod markdown;
mod modal;
mod queue;
mod settings;
mod state;
mod style;
#[cfg(test)]
mod test_support;
mod text;
mod view;

pub use app::{run_tui, TuiBootstrap};
