//! What every command needs: identity, paths, credentials and the workspace.

use anyhow::{Context as _, Result};
use codevello_auth::{OsKeyringStore, SecretStore};
use codevello_core::{
    AppConfig, BrandIdentity, ConfigPaths, ModelProfile, ProviderKind, SecretRedactor,
};
use codevello_llm::{build_provider, check, LlmProvider, ToolCheck};
use codevello_mcp::{AuditLogger, McpManager, StdioDirs};
use std::env;
use std::path::PathBuf;
use std::sync::Arc;

/// Where local MCP servers start, below the user's configuration directory.
const MCP_START_DIR: &str = "mcp";

pub struct Context {
    pub brand: BrandIdentity,
    pub paths: ConfigPaths,
    pub redactor: SecretRedactor,
    pub secrets: Arc<dyn SecretStore>,
    pub workspace_root: PathBuf,
}

impl Context {
    pub fn new(dir: Option<PathBuf>) -> Result<Self> {
        let dir = match dir {
            Some(dir) => dir,
            None => env::current_dir().context("cannot determine the current directory")?,
        };
        // Fails rather than falling back: the agent must never work in a
        // directory other than the one the user named.
        let workspace_root = dunce::canonicalize(&dir)
            .with_context(|| format!("cannot open project directory {}", dir.display()))?;

        let brand = BrandIdentity::default();
        let redactor = SecretRedactor::new();
        Ok(Self {
            paths: ConfigPaths::discover(&brand),
            secrets: Arc::new(OsKeyringStore::new(
                &brand.keychain_service,
                redactor.clone(),
            )),
            brand,
            redactor,
            workspace_root,
        })
    }

    pub fn load_config(&self) -> Result<AppConfig> {
        Ok(AppConfig::load(&self.paths, &self.workspace_root)?)
    }

    /// The key stored for `profile`, if any.
    pub fn stored_key(&self, name: &str, profile: &ModelProfile) -> Result<Option<String>> {
        Ok(self.secrets.get_secret(&profile.effective_key_ref(name))?)
    }

    /// The provider for `profile` with the given key, which need not be stored yet.
    pub fn provider(
        &self,
        profile: &ModelProfile,
        key: Option<String>,
    ) -> Result<Arc<dyn LlmProvider>> {
        if let Some(key) = &key {
            self.redactor.register_secret(key);
        }
        Ok(build_provider(profile, key, self.redactor.clone())?)
    }

    /// Sends a short request to prove that URL, key and model work together, and says whether
    /// the model calls tools as the agent needs it to.
    pub async fn probe(&self, profile: &ModelProfile, key: Option<String>) -> Result<String> {
        let provider = self.provider(profile, key)?;
        let report = check(provider.as_ref(), &profile.model, profile.reasoning_effort).await;
        report.answer?;
        Ok(match report.tools {
            _ if profile.provider == ProviderKind::Demo => "ok".to_owned(),
            ToolCheck::Untested => "ok".to_owned(),
            ToolCheck::Works => "ok, tool calls work".to_owned(),
            ToolCheck::Unused => "ok, but the model did not call the tool it was asked to call; \
                                  the agent needs one that does"
                .to_owned(),
            ToolCheck::Refused(why) => {
                let why = format!("ok, but requests that offer tools are refused: {why}");
                self.redactor.redact(&why)
            }
        })
    }

    pub async fn connect_mcp(&self, config: &AppConfig) -> McpManager {
        let audit = AuditLogger::new(
            config.security.audit_mcp_calls,
            self.paths.audit_log_file.clone(),
        );
        // An empty directory of the user's own: launchers such as `npx` prefer code they
        // find where they start, and whatever a server may read there, there is nothing.
        let dirs = StdioDirs {
            start: self.paths.user_dir.join(MCP_START_DIR),
            workspace: self.workspace_root.clone(),
        };
        McpManager::connect_all(
            &dirs,
            &config.mcp_servers,
            (&self.brand.app_id, env!("CARGO_PKG_VERSION")),
            self.secrets.clone(),
            self.redactor.clone(),
            audit,
        )
        .await
    }
}

#[cfg(test)]
pub mod testing {
    use super::*;
    use codevello_auth::MemorySecretStore;
    use tempfile::TempDir;

    /// A context rooted in a scratch directory with an in-memory credential store.
    pub fn context() -> (TempDir, Context) {
        let dir = tempfile::tempdir().unwrap();
        let context = Context {
            brand: BrandIdentity::default(),
            paths: ConfigPaths::new(dir.path().join("config"), None),
            redactor: SecretRedactor::new(),
            secrets: Arc::new(MemorySecretStore::default()),
            workspace_root: dir.path().to_path_buf(),
        };
        (dir, context)
    }
}
