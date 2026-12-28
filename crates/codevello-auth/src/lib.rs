//! Credentials: the OS credential store and OAuth sign-in for remote MCP servers.

mod challenge;
mod discovery;
pub mod keyring_store;
pub mod oauth;

pub use challenge::Challenge;
pub use keyring_store::{MemorySecretStore, OsKeyringStore, SecretStore, SecretStoreError};
pub use oauth::{Grant, LoginRequest, OAuthError, OAuthTokenBundle, PkceLogin, LOGIN_TIMEOUT};
