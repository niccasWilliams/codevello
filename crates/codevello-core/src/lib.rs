//! Shared foundation: configuration, policy, themes, redaction and session storage.

pub mod brand;
pub mod catalog;
pub mod clock;
mod command;
pub mod config;
pub mod context;
pub mod endpoint;
pub mod environment;
pub mod fsutil;
pub mod image;
pub mod knowledge;
pub mod policy;
pub mod redact;
pub mod session;
pub mod theme;
mod user_file;

pub use brand::BrandIdentity;
pub use catalog::{Answer, ListStatus, ModelCatalog, ModelListing};
pub use clock::UtcTime;
pub use config::{
    AppConfig, AuthType, ConfigError, ConfigLayers, ConfigPaths, DataBoundary, Effort, ImageInput,
    Layer, McpServerConfig, McpTransportConfig, ModelProfile, OAuthConfig, ProviderKind,
    SeasonalEffect, SecurityFloor, Thinking, ThinkingDisplay, UserPreferences, WireApi,
    DEFAULT_PROFILE, DEMO_PROFILE,
};
pub use context::{ContextBundle, ContextSource, ContextSourceKind, DEFAULT_INSTRUCTIONS};
pub use endpoint::{boundary_of, ca_bundle, is_exposed, is_loopback, same_origin};
pub use image::{Image, ImageError, ImageFormat};
pub use knowledge::KnowledgeIndex;
pub use policy::{
    resolve_symlinks, PermissionMode, Place, PolicyDecision, PolicyEngine, ToolAction, ToolRisk,
    AUTO_MODE_WARNING, RETIRED_MODE, RETIRED_MODE_NOTICE,
};
pub use redact::{SecretRedactor, REDACTED};
pub use session::{
    ChangeTexts, SavedChange, SavedMessage, SavedQuestion, SavedToolCall, SavedToolStatus,
    SessionClaim, SessionError, SessionRecord, SessionStore, SessionSummary, MAX_CHANGE_BYTES,
    MAX_SESSIONS, ROLE_ASSISTANT, ROLE_USER,
};
pub use theme::{RgbColor, Theme, ThemeBranding, ThemePalette, ThemeRegistry};
