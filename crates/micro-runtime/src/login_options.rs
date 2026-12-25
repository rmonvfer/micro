//! Installation-scoped login options shared by CLI and desktop sign-in flows.

use anyhow::{Context, Result};

/// Sign in with ChatGPT registers this installation, so it is the one login that needs its id.
pub fn login_options(provider: &str, method: Option<&str>) -> Result<micro_auth::LoginOptions> {
    let wants_device_id = micro_auth::canonical_provider(provider) == micro_auth::OPENAI
        && method.is_some_and(|method| method != micro_auth::METHOD_API_KEY);
    if !wants_device_id {
        return Ok(micro_auth::LoginOptions::default());
    }
    let device_id = micro_config::Config::device_id(micro_auth::oauth::random_uuid)
        .context("could not record this installation's device id")?;
    Ok(micro_auth::LoginOptions {
        device_id: Some(device_id),
    })
}
