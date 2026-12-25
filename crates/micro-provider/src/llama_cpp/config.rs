//! Local configuration and context-window cache persistence for the llama.cpp router.

use super::normalize_server_url;
use super::RouterModel;
use super::BASE_URL_ENV;
use serde::Deserialize;
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::Path;
use std::path::PathBuf;

/// The file, in micro's configuration directory, that remembers which router to use.
pub const CONNECTION_FILE: &str = "llama-cpp.json";

/// The file, in micro's data directory, that remembers each model's context window between runs.
pub const CONTEXT_CACHE_FILE: &str = "llama-cpp-context.json";

/// Which router to use, as remembered by `micro llama connect`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Connection {
    pub url: String,
}

/// The router micro is pointed at: `LLAMA_BASE_URL` first, then the remembered connection.
pub fn configured_url(config_dir: &Path) -> Option<String> {
    if let Some(url) = std::env::var(BASE_URL_ENV)
        .ok()
        .filter(|url| !url.trim().is_empty())
    {
        return normalize_server_url(&url).ok();
    }
    let text = std::fs::read_to_string(config_dir.join(CONNECTION_FILE)).ok()?;
    let connection: Connection = serde_json::from_str(&text).ok()?;
    normalize_server_url(&connection.url).ok()
}

/// Remember `url` as the router to use.
pub fn remember_url(config_dir: &Path, url: &str) -> Result<String, String> {
    let url = normalize_server_url(url)?;
    std::fs::create_dir_all(config_dir).map_err(|error| error.to_string())?;
    let text = serde_json::to_string_pretty(&Connection { url: url.clone() })
        .map_err(|error| error.to_string())?;
    std::fs::write(config_dir.join(CONNECTION_FILE), format!("{text}\n"))
        .map_err(|error| error.to_string())?;
    Ok(url)
}

/// A byte count as a person reads it.
pub fn format_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let units = ["KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64 / 1024.0;
    let mut unit = units[0];
    for next in &units[1..] {
        if value < 1024.0 {
            break;
        }
        value /= 1024.0;
        unit = next;
    }
    match value >= 10.0 {
        true => format!("{value:.1} {unit}"),
        false => format!("{value:.2} {unit}"),
    }
}

/// The context windows remembered from earlier runs, by model id.
pub fn remembered_context_windows(data_dir: &Path) -> BTreeMap<String, u32> {
    std::fs::read_to_string(context_cache_path(data_dir))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// Remember the windows loaded models are running with, so the same model unloaded later is not
/// described by its training context instead.
pub fn remember_context_windows(data_dir: &Path, models: &[RouterModel]) -> std::io::Result<()> {
    let mut remembered = remembered_context_windows(data_dir);
    let mut changed = false;
    for model in models {
        if let Some(window) = model.runtime_context_window() {
            changed |= remembered.insert(model.id.clone(), window) != Some(window);
        }
    }
    if !changed {
        return Ok(());
    }
    std::fs::create_dir_all(data_dir)?;
    let text = serde_json::to_string_pretty(&remembered).unwrap_or_default();
    std::fs::write(context_cache_path(data_dir), format!("{text}\n"))
}

fn context_cache_path(data_dir: &Path) -> PathBuf {
    data_dir.join(CONTEXT_CACHE_FILE)
}
