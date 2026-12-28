//! `setup`: connects an OpenAI-compatible endpoint in three questions and verifies it.

use crate::cli::SetupArgs;
use crate::commands::auth::read_secret;
use crate::context::Context;
use anyhow::{bail, ensure, Result};
use codevello_core::{boundary_of, is_exposed, AuthType, ModelProfile, DEMO_PROFILE};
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

    let typed = read_key(ctx, &name, &mut profile)?;
    let key = match &typed {
        Some(key) => Some(key.clone()),
        None => ctx.stored_key(&name, &profile)?,
    };
    choose_model(ctx, &mut profile, key.clone(), args.model).await?;
    verify(ctx, &profile, key).await?;

    // Only now: a key that failed the test must not have replaced one that worked.
    if let Some(key) = typed {
        ctx.secrets
            .set_secret(&profile.effective_key_ref(&name), &key)?;
    }
    let boundary = profile.data_boundary.label();
    config.profiles.insert(name.clone(), profile);
    config.active_profile.clone_from(&name);
    config.save_user_config(&ctx.paths)?;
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

/// Asks for the key and derives from the answer whether the endpoint needs one at all.
/// Returns a newly typed key, which is stored only once the connection is saved.
fn read_key(ctx: &Context, name: &str, profile: &mut ModelProfile) -> Result<Option<String>> {
    let stored = ctx.stored_key(name, profile)?.is_some();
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

    fn models(ids: &[&str]) -> Vec<ModelInfo> {
        ids.iter()
            .map(|id| ModelInfo {
                id: (*id).to_owned(),
                ..ModelInfo::default()
            })
            .collect()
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
