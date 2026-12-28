//! Product identity: the single place that knows what the application is called.

use serde::{Deserialize, Serialize};

/// A distribution can rebrand the binary at build time by exporting the variable.
macro_rules! build_time {
    ($var:literal, $default:literal) => {
        match option_env!($var) {
            Some(value) => value,
            None => $default,
        }
    };
}

pub const DEFAULT_APP_ID: &str = build_time!("CODEVELLO_APP_ID", "codevello");
pub const DEFAULT_BRAND_NAME: &str = build_time!("CODEVELLO_BRAND_NAME", "Codevello");
pub const DEFAULT_TAGLINE: &str = build_time!("CODEVELLO_TAGLINE", "Terminal Coding Agent");
pub const DEFAULT_CONFIG_DIR: &str = build_time!("CODEVELLO_CONFIG_DIR", "codevello");
pub const DEFAULT_KEYCHAIN_SERVICE: &str = build_time!("CODEVELLO_KEYCHAIN_SERVICE", "codevello");

/// Per-repository directory holding project overrides, rules and local notes.
pub const PROJECT_DIR: &str = ".codevello";
/// Runtime override for the user configuration directory.
pub const ENV_CONFIG_DIR: &str = "CODEVELLO_CONFIG_DIR_PATH";
/// Runtime override for the organisation-managed configuration directory.
pub const ENV_ORG_CONFIG_DIR: &str = "CODEVELLO_ORG_CONFIG_DIR";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BrandIdentity {
    pub app_id: String,
    pub display_name: String,
    pub tagline: String,
    pub badge: Option<String>,
    pub config_dir_name: String,
    pub keychain_service: String,
}

impl Default for BrandIdentity {
    fn default() -> Self {
        Self {
            app_id: DEFAULT_APP_ID.to_owned(),
            display_name: DEFAULT_BRAND_NAME.to_owned(),
            tagline: DEFAULT_TAGLINE.to_owned(),
            badge: None,
            config_dir_name: DEFAULT_CONFIG_DIR.to_owned(),
            keychain_service: DEFAULT_KEYCHAIN_SERVICE.to_owned(),
        }
    }
}
