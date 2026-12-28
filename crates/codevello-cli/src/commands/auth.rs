//! `auth`: model API keys in the OS credential store.

use crate::cli::AuthCommand;
use crate::context::Context;
use anyhow::{ensure, Result};
use codevello_auth::SecretStore;
use codevello_core::{AppConfig, AuthType, ModelProfile};
use std::io::{self, IsTerminal};

pub fn run(action: AuthCommand, ctx: &Context) -> Result<()> {
    let config = ctx.load_config()?;
    let secrets = ctx.secrets.as_ref();
    match action {
        AuthCommand::Set { profile } => {
            let key = read_secret(&format!("API key for profile '{profile}': "))?;
            ensure!(!key.is_empty(), "no key entered");
            secrets.set_secret(&key_ref(&config, &profile), &key)?;
            println!("Stored the key for '{profile}' in the OS credential store.");
        }
        AuthCommand::Delete { profile } => {
            secrets.delete_secret(&key_ref(&config, &profile))?;
            println!("Removed the key for '{profile}' from the OS credential store.");
        }
        AuthCommand::Status => {
            for line in status_lines(&config, secrets)? {
                println!("{line}");
            }
        }
    }
    Ok(())
}

/// A profile that is not configured yet still gets the conventional entry, so
/// the key can be stored before the profile is written.
fn key_ref(config: &AppConfig, profile: &str) -> String {
    let unconfigured = ModelProfile::default();
    let settings = config.profiles.get(profile).unwrap_or(&unconfigured);
    settings.effective_key_ref(profile)
}

/// Hidden input on a terminal; a plain line otherwise, so a key can be piped in.
pub(crate) fn read_secret(prompt: &str) -> Result<String> {
    let secret = if io::stdin().is_terminal() {
        rpassword::prompt_password(prompt)?
    } else {
        let mut line = String::new();
        io::stdin().read_line(&mut line)?;
        line
    };
    Ok(secret.trim().to_owned())
}

/// One line per profile; the active one is marked. Keys themselves are never shown.
fn status_lines(config: &AppConfig, secrets: &dyn SecretStore) -> Result<Vec<String>> {
    let line = |(name, profile): (&String, &ModelProfile)| {
        let needs_key = profile.auth_type != AuthType::None;
        let stored = needs_key
            && secrets
                .get_secret(&profile.effective_key_ref(name))?
                .is_some();
        let key = match (needs_key, stored) {
            (false, _) => "no key needed",
            (true, true) => "key stored",
            (true, false) => "key missing",
        };
        let active = *name == config.active_profile;
        let marker = if active { '*' } else { ' ' };
        let (provider, model) = (profile.provider.label(), &profile.model);
        Ok(format!(
            "{marker} {name:<14} {provider:<20} {model:<22} {key}"
        ))
    };
    config.profiles.iter().map(line).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use codevello_auth::MemorySecretStore;

    fn config() -> AppConfig {
        let mut config = AppConfig::default();
        let custom = ModelProfile {
            key_ref: Some("shared-gateway".into()),
            ..ModelProfile::internal_template()
        };
        config
            .profiles
            .insert("team".into(), ModelProfile::internal_template());
        config.profiles.insert("custom".into(), custom);
        config.active_profile = "team".into();
        config
    }

    #[test]
    fn keys_are_stored_under_the_profile_reference() {
        // (profile, credential store entry)
        let cases = [
            ("team", "profile:team"),
            ("custom", "shared-gateway"),
            ("not-configured-yet", "profile:not-configured-yet"),
        ];
        for (profile, expected) in cases {
            assert_eq!(key_ref(&config(), profile), expected);
        }
    }

    #[test]
    fn status_shows_key_state_but_never_the_key() {
        let secrets = MemorySecretStore::default();
        secrets
            .set_secret("profile:team", "sk-very-secret-value")
            .unwrap();

        let lines = status_lines(&config(), &secrets).unwrap();

        let line = |name: &str| {
            lines
                .iter()
                .find(|line| line[2..].starts_with(name))
                .unwrap()
        };
        assert!(line("team").starts_with('*') && line("team").ends_with("key stored"));
        assert!(line("custom").starts_with(' ') && line("custom").ends_with("key missing"));
        assert!(line("demo").ends_with("no key needed"));
        assert!(!lines.concat().contains("sk-very-secret-value"));
    }
}
