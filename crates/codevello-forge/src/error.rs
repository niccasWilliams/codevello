//! Why a server did not do what was asked, in words for the user.

/// Messages are cleaned of credentials before they get here.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ForgeError {
    #[error("{0}")]
    Address(String),
    #[error(
        "{0} does not accept the token. It may have expired or been revoked: sign in with a new one."
    )]
    SignedOut(String),
    #[error("{0}")]
    Offline(String),
    #[error("{message}")]
    Forbidden {
        message: String,
        /// The scope the token lacks. `None` if it is the role in the project, or GitLab named
        /// something else in the message.
        scope: Option<&'static str>,
    },
    #[error("{0}")]
    NotFound(String),
    #[error("{}", wait_text(*.0))]
    RateLimited(Option<u64>),
    /// The server understood and said no.
    #[error("GitLab refused this: {message}")]
    Refused { status: u16, message: String },
    #[error("{0}")]
    Server(String),
    /// A change was sent and no answer came: it may or may not have happened.
    #[error("GitLab did not answer, so it is not known whether this was done: {0}")]
    Unanswered(String),
}

fn wait_text(seconds: Option<u64>) -> String {
    match seconds {
        Some(seconds) => {
            format!("GitLab asks for a pause after too many requests. Try again in {seconds} s.")
        }
        None => "GitLab asks for a pause after too many requests. Try again in a minute.".into(),
    }
}

impl ForgeError {
    /// Tells an editor the cases apart.
    pub fn reason(&self) -> &'static str {
        match self {
            Self::Address(_) => "address",
            Self::SignedOut(_) => "signed_out",
            Self::Offline(_) => "offline",
            Self::Forbidden { .. } => "forbidden",
            Self::NotFound(_) => "not_found",
            Self::RateLimited(_) => "rate_limited",
            Self::Refused { .. } => "refused",
            Self::Server(_) => "server",
            Self::Unanswered(_) => "unanswered",
        }
    }

    /// Whether another question to the same server would fail as well.
    pub(crate) fn ends_everything(&self) -> bool {
        matches!(
            self,
            Self::SignedOut(_) | Self::Offline(_) | Self::RateLimited(_)
        )
    }
}

/// `None` where this one thing cannot be seen, so that the rest can still be shown.
pub(crate) fn optional<T>(result: Result<T, ForgeError>) -> Result<Option<T>, ForgeError> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.ends_everything() => Err(error),
        Err(_) => Ok(None),
    }
}
