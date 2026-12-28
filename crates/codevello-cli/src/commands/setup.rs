//! `setup`: connects an OpenAI-compatible endpoint in three questions and verifies it.

use crate::cli::SetupArgs;
use crate::commands::auth::read_secret;
use crate::context::Context;
use anyhow::{bail, ensure, Result};
use codevello_core::{
    boundary_of, is_exposed, same_origin, AppConfig, AuthType, ModelProfile, DEMO_PROFILE,
};
use codevello_llm::ModelInfo;
use std::io::{self, Write};

/// Models printed before the list is cut; gateways can expose hundreds.
const LISTED_MODELS: usize = 12;

pub async fn run(args: SetupArgs, ctx: &Context) -> Result<()> {
    let mut config = ctx.load_config()?;
    let name = args.profile;
    ensure!(
        name != DEMO_PROFILE,
        "'{DEMO_PROFILE}' is the built-in offline profile; choose another name"
    );
    let configured = config.profiles.get(&name);
    let known_url = configured.map(|profile| profile.base_url.clone());
    let mut profile = configured.cloned().unwrap_or_else(|| ModelProfile {
        label: name.clone(),
        ..ModelProfile::default()
    });

    println!(
        "Connect {} to an OpenAI-compatible endpoint. These are the values that tools such as \
         Cline or Continue call base URL, API key and model.\n",
        ctx.brand.display_name
    );

    profile.base_url = read_base_url(args.base_url, &profile.base_url)?;
    // A label is kept only while it describes the address it was given for.
    if known_url.as_deref() != Some(profile.base_url.as_str()) {
        profile.data_boundary = boundary_of(&profile.base_url);
    }

    let stored = usable_key(ctx, &name, config.profiles.get(&name), &profile)?;
    let typed = read_key(&mut profile, stored.is_some())?;
    let key = typed.clone().or(stored);
    choose_model(ctx, &mut profile, key.clone(), args.model).await?;
    verify(ctx, &profile, key).await?;

    // Only now: a key that failed the test must not have replaced one that worked.
    let boundary = profile.data_boundary.label();
    save(ctx, &mut config, &name, profile, typed)?;
    let bin = &ctx.brand.app_id;
    println!(
        "\nSaved connection '{name}' to {}, labelled \"{boundary}\" (change it in `/config`).\n\
         Start with `{bin}`.\n\
         Optional: `{bin} config docs <folder>` points the agent at your team's Markdown docs, \
         and `{bin} config init` writes an instructions file you can edit.",
        ctx.paths.user_config_file.display()
    );
    Ok(())
}

fn read_base_url(given: Option<String>, configured: &str) -> Result<String> {
    let url = match given {
        Some(url) => url,
        None => ask("Base URL", configured)?,
    };
    let url = url.trim().trim_end_matches('/').to_owned();
    ensure!(
        url.starts_with("http://") || url.starts_with("https://"),
        "the base URL must start with http:// or https://"
    );
    if reqwest::Url::parse(&url).is_ok_and(|url| is_exposed(&url)) {
        println!(
            "Note: this address is not encrypted; your code travels in clear. An API key is only \
             sent there with `allow_insecure_http = true` in the profile."
        );
    }
    Ok(url)
}

/// The stored key, if the connection still leads where the key was given for. It never goes to
/// another address, nor do the values of extra headers.
fn usable_key(
    ctx: &Context,
    name: &str,
    configured: Option<&ModelProfile>,
    profile: &ModelProfile,
) -> Result<Option<String>> {
    let Some(known) = moved_from(configured, profile) else {
        return ctx.stored_key(name, profile);
    };
    let headers: Vec<&str> = known.extra_headers.keys().map(String::as_str).collect();
    ensure!(
        headers.is_empty(),
        "'{name}' has values for {} that were given for {}. Set up the new address under another \
         name with `--profile`, or remove them from {} first",
        headers.join(", "),
        known.base_url,
        ctx.paths.user_config_file.display()
    );
    if ctx.stored_key(name, known)?.is_some() {
        println!(
            "The stored key was given for {} and is not sent to the new address. It is removed \
             once the new one is saved.",
            known.base_url
        );
    }
    Ok(None)
}

/// The connection as it was, if `profile` leads to another place.
fn moved_from<'a>(
    configured: Option<&'a ModelProfile>,
    profile: &ModelProfile,
) -> Option<&'a ModelProfile> {
    configured.filter(|known| !same_origin(&known.base_url, &profile.base_url))
}

/// Stores the typed key and the connection, which becomes the active one. A key for an address
/// the connection no longer has is removed last, when nothing needs it any more.
fn save(
    ctx: &Context,
    config: &mut AppConfig,
    name: &str,
    mut profile: ModelProfile,
    typed: Option<String>,
) -> Result<()> {
    let mut left_behind = None;
    if let Some(known) = moved_from(config.profiles.get(name), &profile) {
        if ctx.stored_key(name, known)?.is_some() {
            left_behind = Some(known.effective_key_ref(name));
            profile.key_ref = config.fresh_key_ref(name);
        }
    }
    if let Some(key) = typed {
        ctx.secrets
            .set_secret(&profile.effective_key_ref(name), &key)?;
    } else if left_behind.is_some() {
        // Whatever a forgotten connection of this name left there is for another address.
        ctx.secrets
            .delete_secret(&profile.effective_key_ref(name))?;
    }
    config.profiles.insert(name.to_owned(), profile);
    name.clone_into(&mut config.active_profile);
    config.save_user_config(&ctx.paths)?;
    if let Some(entry) = left_behind.filter(|entry| !config.uses_key_ref(entry)) {
        ctx.secrets.delete_secret(&entry)?;
    }
    Ok(())
}

/// Asks for the key and derives from the answer whether the endpoint needs one at all.
/// Returns a newly typed key, which is stored only once the connection is saved.
fn read_key(profile: &mut ModelProfile, stored: bool) -> Result<Option<String>> {
    let key = read_secret(if stored {
        "API key (hidden, Enter keeps the stored one): "
    } else {
        "API key (hidden, Enter if the endpoint needs none): "
    })?;
    profile.auth_type = match (stored || !key.is_empty(), profile.auth_type) {
        (false, _) => AuthType::None,
        (true, AuthType::None) => AuthType::default(),
        (true, configured) => configured,
    };
    Ok(Some(key).filter(|key| !key.is_empty()))
}

async fn choose_model(
    ctx: &Context,
    profile: &mut ModelProfile,
    key: Option<String>,
    preset: Option<String>,
) -> Result<()> {
    let models = match ctx.provider(profile, key)?.list_models().await {
        Ok(models) => models,
        Err(error) => {
            println!("Could not list the models: {error}");
            Vec::new()
        }
    };
    if !models.is_empty() {
        println!("{}", describe_models(&models));
        profile.available_models = models.iter().map(|model| model.id.clone()).collect();
    }
    profile.model = match preset {
        Some(model) => model,
        None => ask("Model", default_model(&profile.model, &models))?,
    };
    ensure!(!profile.model.is_empty(), "no model chosen");
    if !profile.available_models.contains(&profile.model) {
        profile.available_models.push(profile.model.clone());
    }
    Ok(())
}

/// A failed test request does not have to end the setup: the gateway may just be down.
async fn verify(ctx: &Context, profile: &ModelProfile, key: Option<String>) -> Result<()> {
    print!("Testing {} … ", profile.model);
    io::stdout().flush()?;
    match ctx.probe(profile, key).await {
        Ok(answer) => println!("{answer}"),
        Err(error) => {
            println!("failed\n  {error}");
            if !confirm("Save the connection anyway?")? {
                bail!("setup cancelled; nothing was saved");
            }
        }
    }
    Ok(())
}

/// Keeps the configured model while the endpoint still offers it; otherwise suggests the first.
fn default_model<'a>(configured: &'a str, models: &'a [ModelInfo]) -> &'a str {
    match models.first() {
        Some(first) if !models.iter().any(|model| model.id == configured) => &first.id,
        _ => configured,
    }
}

fn describe_models(models: &[ModelInfo]) -> String {
    let shown: Vec<&str> = models
        .iter()
        .take(LISTED_MODELS)
        .map(|model| model.id.as_str())
        .collect();
    let more = models.len() - shown.len();
    let suffix = if more > 0 {
        format!(" and {more} more")
    } else {
        String::new()
    };
    format!("Available models: {}{suffix}", shown.join(", "))
}

fn ask(question: &str, default: &str) -> Result<String> {
    if default.is_empty() {
        print!("{question}: ");
    } else {
        print!("{question} [{default}]: ");
    }
    io::stdout().flush()?;
    let mut line = String::new();
    io::stdin().read_line(&mut line)?;
    let answer = line.trim();
    Ok(if answer.is_empty() { default } else { answer }.to_owned())
}

fn confirm(question: &str) -> Result<bool> {
    Ok(ask(&format!("{question} (y/N)"), "")?.eq_ignore_ascii_case("y"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::testing::context;

    fn models(ids: &[&str]) -> Vec<ModelInfo> {
        ids.iter()
            .map(|id| ModelInfo {
                id: (*id).to_owned(),
                ..ModelInfo::default()
            })
            .collect()
    }

    #[test]
    fn a_stored_key_stays_with_the_address_it_was_given_for() {
        let (_dir, ctx) = context();
        let at = |base_url: &str| ModelProfile {
            base_url: base_url.into(),
            ..ModelProfile::default()
        };
        let mut config = ctx.load_config().unwrap();
        let known = at("https://ai.example/v1");
        save(
            &ctx,
            &mut config,
            "team",
            known.clone(),
            Some("old-key-0123".into()),
        )
        .unwrap();
        let usable = |base_url: &str| {
            let key = usable_key(&ctx, "team", Some(&known), &at(base_url));
            key.unwrap().is_some()
        };
        assert!(usable("https://AI.example:443/v2"), "the same place");
        for other in [
            "http://ai.example/v1",
            "https://ai.example:8443/v1",
            "https://ai.example.org/v1",
        ] {
            assert!(!usable(other), "{other}");
        }

        let moved = at("https://ai.example.org/v1");
        let shared = ModelProfile {
            key_ref: Some("profile:team".into()),
            ..known.clone()
        };
        save(
            &ctx,
            &mut config,
            "team",
            moved,
            Some("new-key-0123".into()),
        )
        .unwrap();
        let key = |entry: &str| ctx.secrets.get_secret(entry).unwrap();
        assert_eq!(key("profile:team"), None, "nothing needs the old key");
        assert_eq!(key("profile:team#2").as_deref(), Some("new-key-0123"));
        let profile = &config.profiles["team"];
        let stored = ctx.stored_key("team", profile).unwrap();
        assert_eq!(stored.as_deref(), Some("new-key-0123"));

        ctx.secrets
            .set_secret("profile:team", "shared-key-01")
            .unwrap();
        config.profiles.insert("other".into(), shared.clone());
        config.profiles.insert("team".into(), shared);
        save(&ctx, &mut config, "team", at("https://x.example/v1"), None).unwrap();
        assert!(key("profile:team").is_some(), "another connection needs it");
        assert_eq!(
            config.profiles["other"].key_ref.as_deref(),
            Some("profile:team")
        );

        let with_header = ModelProfile {
            extra_headers: [("X-Team".to_owned(), "header-secret".to_owned())].into(),
            ..known
        };
        let refused = usable_key(&ctx, "team", Some(&with_header), &at("https://x.example"));
        let refused = refused.unwrap_err().to_string();
        assert!(refused.contains("X-Team") && !refused.contains("header-secret"));
    }

    #[test]
    fn default_model_prefers_the_configured_one_while_it_is_offered() {
        // (configured, offered, suggested)
        let cases = [
            ("gpt-4.1", vec!["o3", "gpt-4.1"], "gpt-4.1"),
            ("retired-model", vec!["o3", "gpt-4.1"], "o3"),
            ("", vec!["o3"], "o3"),
            ("typed-by-hand", vec![], "typed-by-hand"),
        ];
        for (configured, offered, suggested) in cases {
            assert_eq!(
                default_model(configured, &models(&offered)),
                suggested,
                "{configured} with {offered:?}"
            );
        }
    }

    #[test]
    fn long_model_lists_are_cut_with_a_count() {
        let ids: Vec<String> = (1..=15).map(|n| format!("m{n}")).collect();
        let ids: Vec<&str> = ids.iter().map(String::as_str).collect();

        let listing = describe_models(&models(&ids));

        assert!(
            listing.starts_with("Available models: m1, m2,"),
            "{listing}"
        );
        assert!(listing.ends_with("m12 and 3 more"), "{listing}");
        assert_eq!(
            describe_models(&models(&["a", "b"])),
            "Available models: a, b"
        );
    }
}
