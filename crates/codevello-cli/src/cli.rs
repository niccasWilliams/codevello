//! Command-line grammar.

use clap::{Args, Parser, Subcommand, ValueEnum};
use codevello_core::{brand, PermissionMode, RETIRED_MODE};
use std::path::PathBuf;

#[derive(Debug, Parser)]
#[command(
    name = brand::DEFAULT_APP_ID,
    version,
    about = "Terminal coding agent with local tools, MCP servers and a permission policy"
)]
pub struct Cli {
    /// Project directory [default: current directory]
    #[arg(short, long, global = true)]
    pub dir: Option<PathBuf>,

    #[command(flatten)]
    pub session: SessionArgs,

    #[command(subcommand)]
    pub command: Option<Command>,
}

/// Overrides for one interactive session; nothing here is written to the configuration.
#[derive(Debug, Default, Args)]
pub struct SessionArgs {
    /// Model profile to use instead of the configured one
    #[arg(short, long)]
    pub profile: Option<String>,

    /// Model id to use with the profile
    #[arg(short, long)]
    pub model: Option<String>,

    /// Theme id
    #[arg(short, long)]
    pub theme: Option<String>,

    /// Permission mode [default: from the configuration, initially ask-on-write]
    #[arg(long, value_enum)]
    pub mode: Option<Mode>,
}

impl SessionArgs {
    /// Destructured in full, so a flag added later cannot be forgotten here.
    pub fn any_given(&self) -> bool {
        let Self {
            profile,
            model,
            theme,
            mode,
        } = self;
        profile.is_some() || model.is_some() || theme.is_some() || mode.is_some()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Mode {
    ReadOnly,
    /// The interface calls this mode "ask".
    #[value(alias = "ask")]
    AskOnWrite,
    /// Changes and commands run without asking, except for commits, publishing, throwing work
    /// away and reaching outside the project; this is no sandbox
    Auto,
    /// A mode that no longer exists; scripts that still name it get the one that asks.
    #[value(name = RETIRED_MODE, hide = true)]
    Retired,
}

impl From<Mode> for PermissionMode {
    fn from(mode: Mode) -> Self {
        match mode {
            Mode::ReadOnly => Self::ReadOnly,
            Mode::AskOnWrite | Mode::Retired => Self::AskOnWrite,
            Mode::Auto => Self::Auto,
        }
    }
}

#[derive(Debug, PartialEq, Eq, Subcommand)]
pub enum Command {
    /// Connect an OpenAI-compatible endpoint: asks for base URL, API key and model, then tests them
    Setup(SetupArgs),
    /// Manage the configuration
    #[command(subcommand)]
    Config(ConfigCommand),
    /// Keep model API keys in the OS credential store
    #[command(subcommand)]
    Auth(AuthCommand),
    /// Inspect MCP servers and sign in to them
    #[command(subcommand)]
    Mcp(McpCommand),
    /// Check the environment, credentials, profiles and MCP connections
    Doctor,
    /// Serve an editor over standard input and output (Agent Client Protocol)
    Acp,
    /// Help with GitLab pipeline files; needs no model and no network
    #[command(subcommand)]
    Gitlab(GitlabCommand),
}

#[derive(Debug, PartialEq, Eq, Args)]
pub struct SetupArgs {
    /// Name of the connection to create or update
    #[arg(long, default_value = "team")]
    pub profile: String,

    /// Endpoint base URL, e.g. <https://ai.example.internal/v1> [asked for when omitted]
    #[arg(long)]
    pub base_url: Option<String>,

    /// Model id [asked for when omitted]
    #[arg(long)]
    pub model: Option<String>,
}

#[derive(Debug, PartialEq, Eq, Subcommand)]
pub enum ConfigCommand {
    /// Write a commented example configuration to the user config directory
    Init {
        /// Overwrite an existing configuration
        #[arg(long)]
        force: bool,
    },
    /// Show where configuration, themes, sessions and logs live
    Path,
    /// Show or set the knowledge folder: Markdown docs the agent follows and keeps current
    Docs {
        /// Folder to use from now on [shows the current one when omitted]
        path: Option<String>,
        /// Stop using a knowledge folder
        #[arg(long, conflicts_with = "path")]
        unset: bool,
    },
}

#[derive(Debug, PartialEq, Eq, Subcommand)]
pub enum AuthCommand {
    /// Store the API key of a profile (prompted for, never passed as an argument)
    Set {
        /// Profile name from the configuration, e.g. `internal`
        profile: String,
    },
    /// Remove the API key of a profile
    Delete { profile: String },
    /// Show which profiles have a key stored (keys are never printed)
    Status,
}

#[derive(Debug, PartialEq, Eq, Subcommand)]
pub enum McpCommand {
    /// Connect to the configured servers and list their tools
    List,
    /// Sign in to a remote server with OAuth in the browser
    Login { server: String },
    /// Store a credential that the configuration of a server names as `${secret:<NAME>}`
    Secret { server: String, name: String },
    /// Remove the stored OAuth token of a server
    Logout { server: String },
}

#[derive(Debug, PartialEq, Eq, Subcommand)]
pub enum GitlabCommand {
    /// Serve an editor over standard input and output (Language Server Protocol)
    Lsp,
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    fn parse(args: &str) -> Result<Cli, clap::Error> {
        Cli::try_parse_from(args.split_whitespace())
    }

    #[test]
    fn grammar_is_consistent() {
        Cli::command().debug_assert();
    }

    #[test]
    fn session_flags_are_optional_and_have_short_forms() {
        let bare = parse("codevello").unwrap();
        assert!(bare.command.is_none() && bare.dir.is_none() && bare.session.mode.is_none());

        let cli = parse("codevello -d /repo -p team -m gpt-5 -t paper --mode auto").unwrap();
        assert_eq!(cli.dir, Some(PathBuf::from("/repo")));
        assert_eq!(cli.session.profile.as_deref(), Some("team"));
        assert_eq!(cli.session.model.as_deref(), Some("gpt-5"));
        assert_eq!(cli.session.theme.as_deref(), Some("paper"));
        assert_eq!(cli.session.mode, Some(Mode::Auto));
    }

    #[test]
    fn any_session_flag_counts_as_given() {
        assert!(!parse("codevello doctor").unwrap().session.any_given());
        for flag in ["-p team", "-m gpt-5", "-t paper", "--mode read-only"] {
            let cli = parse(&format!("codevello {flag} doctor")).unwrap();
            assert!(cli.session.any_given(), "{flag}");
        }
    }

    #[test]
    fn modes_map_onto_the_policy_modes() {
        let cases = [
            ("read-only", PermissionMode::ReadOnly),
            ("ask-on-write", PermissionMode::AskOnWrite),
            ("ask", PermissionMode::AskOnWrite),
            ("auto-edit", PermissionMode::AskOnWrite),
            ("auto", PermissionMode::Auto),
        ];
        for (flag, expected) in cases {
            let mode = parse(&format!("codevello --mode {flag}"))
                .unwrap()
                .session
                .mode;
            assert_eq!(mode.map(PermissionMode::from), Some(expected), "{flag}");
        }
    }

    fn config_docs(path: Option<&str>, unset: bool) -> Command {
        let path = path.map(str::to_owned);
        Command::Config(ConfigCommand::Docs { path, unset })
    }

    #[test]
    fn subcommands_parse() {
        let (team, docs) = (|| "team".to_owned(), || "docs".to_owned());
        let cases = [
            ("config path", Command::Config(ConfigCommand::Path)),
            (
                "config init",
                Command::Config(ConfigCommand::Init { force: false }),
            ),
            (
                "config init --force",
                Command::Config(ConfigCommand::Init { force: true }),
            ),
            ("config docs", config_docs(None, false)),
            (
                "config docs ~/handbook",
                config_docs(Some("~/handbook"), false),
            ),
            ("config docs --unset", config_docs(None, true)),
            (
                "auth set team",
                Command::Auth(AuthCommand::Set { profile: team() }),
            ),
            (
                "auth delete team",
                Command::Auth(AuthCommand::Delete { profile: team() }),
            ),
            ("auth status", Command::Auth(AuthCommand::Status)),
            ("mcp list", Command::Mcp(McpCommand::List)),
            (
                "mcp login docs",
                Command::Mcp(McpCommand::Login { server: docs() }),
            ),
            (
                "mcp logout docs",
                Command::Mcp(McpCommand::Logout { server: docs() }),
            ),
            ("doctor --dir /repo", Command::Doctor),
            ("acp", Command::Acp),
            ("gitlab lsp", Command::Gitlab(GitlabCommand::Lsp)),
        ];
        for (args, expected) in cases {
            let cli = parse(&format!("codevello {args}")).unwrap();
            assert_eq!(cli.command, Some(expected), "{args}");
        }
    }

    #[test]
    fn invalid_invocations_are_rejected() {
        // Joined here, so that the source holds nothing a secret scanner takes for a key.
        let key_as_argument = ["codevello auth set team sk", "secret-on-the-command-line"];
        let key_as_argument = key_as_argument.join("-");
        let cases = [
            "codevello --mode yolo",
            "codevello auth set",
            key_as_argument.as_str(),
            "codevello mcp login",
            "codevello config",
            "codevello config docs ~/handbook --unset",
            "codevello unknown",
            "codevello --no-such-flag",
        ];
        for args in cases {
            assert!(parse(args).is_err(), "{args}");
        }
    }
}
