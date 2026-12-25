//! Atomic `config.json` extension list mutations, intended to run on a background worker.

use serde_json::Value;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Install an extension package globally and register it in `config.json`.
pub(crate) async fn install_global_extension(raw_source: String) -> Result<String, String> {
    let trimmed = raw_source.trim();
    if trimmed.is_empty() {
        return Err("Enter a package name, Git URL, or local path.".into());
    }
    let source = micro_extensions::Source::parse(trimmed)?;
    let home = micro_dirs::data_dir()
        .ok_or_else(|| "Could not locate micro data directory.".to_string())?;
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    micro_extensions::install(&source, &home, &cwd, false).await?;
    let canonical = source.canonical();
    let trimmed_owned = trimmed.to_string();
    let canonical_for_edit = canonical.clone();
    tokio::task::spawn_blocking(move || {
        edit_global_extensions_list(|list| {
            if !list
                .iter()
                .any(|existing| existing == &canonical_for_edit || existing == &trimmed_owned)
            {
                list.push(canonical_for_edit);
            }
        })
    })
    .await
    .map_err(|e| e.to_string())??;
    Ok(canonical)
}

/// Remove a globally installed extension package and unregister it from `config.json`.
pub(crate) fn remove_global_extension(raw_source: &str) -> Result<(), String> {
    let home = micro_dirs::data_dir()
        .ok_or_else(|| "Could not locate micro data directory.".to_string())?;
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    if let Ok(source) = micro_extensions::Source::parse(raw_source) {
        let _ = micro_extensions::remove(&source, &home, &cwd, false);
    }
    let target = raw_source.to_string();
    edit_global_extensions_list(|list| {
        list.retain(|item| item != &target);
    })?;
    Ok(())
}

/// Mutate the `"extensions"` array in global `config.json` atomically.
///
/// If an existing `config.json` fails to parse as valid JSON, returns an error rather than
/// silently overwriting the file with an empty object.
pub(crate) fn edit_global_extensions_list(
    mutate: impl FnOnce(&mut Vec<String>),
) -> Result<(), String> {
    let path = micro_config::default_path().map_err(|e| e.to_string())?;
    edit_global_extensions_list_at(&path, mutate)
}

pub(crate) fn edit_global_extensions_list_at(
    path: &Path,
    mutate: impl FnOnce(&mut Vec<String>),
) -> Result<(), String> {
    let mut root: Value = if path.exists() {
        let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        if text.trim().is_empty() {
            serde_json::json!({})
        } else {
            serde_json::from_str(&text)
                .map_err(|e| format!("Failed to parse {}: {e}", path.display()))?
        }
    } else {
        serde_json::json!({})
    };
    let obj = root
        .as_object_mut()
        .ok_or_else(|| "Global config.json must be a JSON object.".to_string())?;
    let mut list: Vec<String> = obj
        .get("extensions")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    mutate(&mut list);
    obj.insert(
        "extensions".to_string(),
        Value::Array(list.into_iter().map(Value::String).collect()),
    );
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let serialized = serde_json::to_string_pretty(&root).map_err(|e| e.to_string())? + "\n";
    let mut temp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    temp.write_all(serialized.as_bytes())
        .map_err(|e| e.to_string())?;
    temp.as_file().sync_all().map_err(|e| e.to_string())?;
    temp.persist(path).map_err(|e| e.error.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edit_global_extensions_list_refuses_to_wipe_corrupt_config() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let corrupt = "{ not valid json";
        std::fs::write(&path, corrupt).unwrap();

        let err =
            edit_global_extensions_list_at(&path, |list| list.push("npm:foo".into())).unwrap_err();
        assert!(err.contains("Failed to parse"), "unexpected error: {err}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), corrupt);
    }

    #[test]
    fn edit_global_extensions_list_preserves_other_keys_atomically() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        std::fs::write(&path, r#"{"model":"claude","extensions":["a"]}"#).unwrap();

        edit_global_extensions_list_at(&path, |list| list.push("b".into())).unwrap();

        let parsed: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(parsed["model"], "claude");
        assert_eq!(parsed["extensions"], serde_json::json!(["a", "b"]));
    }
}
