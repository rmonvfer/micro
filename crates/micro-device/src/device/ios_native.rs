use std::{
    fs,
    io::Write as _,
    os::unix::fs::{DirBuilderExt as _, MetadataExt as _, PermissionsExt as _},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use sha2::{Digest, Sha256};

const HELPER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/simulator-native"));

fn developer_dir() -> Result<PathBuf, String> {
    let output = Command::new("/usr/bin/xcode-select")
        .arg("--print-path")
        .output()
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err("Select an installed Xcode to use the native Simulator.".into());
    }
    let path = String::from_utf8(output.stdout).map_err(|error| error.to_string())?;
    let path = PathBuf::from(path.trim());
    if !path.is_absolute() {
        return Err("Xcode did not report a valid developer directory.".into());
    }
    Ok(path)
}

fn helper(directory: &Path) -> Result<PathBuf, String> {
    extract_helper(directory, "simulator", HELPER)
}

pub(super) fn extract_helper(
    directory: &Path,
    name: &str,
    contents: &[u8],
) -> Result<PathBuf, String> {
    let digest = format!("{:x}", Sha256::digest(contents));
    let binary = directory.join(format!("{name}-{}", &digest[..32]));
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(directory)
        .map_err(|error| error.to_string())?;
    let metadata = fs::symlink_metadata(directory).map_err(|error| error.to_string())?;
    if !metadata.is_dir()
        || metadata.uid() != unsafe { libc::geteuid() }
        || metadata.mode() & 0o077 != 0
    {
        return Err(
            "The Simulator helper cache must be a private directory owned by the current user."
                .into(),
        );
    }
    if fs::symlink_metadata(&binary).is_ok_and(|metadata| {
        metadata.is_file()
            && metadata.uid() == unsafe { libc::geteuid() }
            && metadata.mode() & 0o777 == 0o700
    }) && fs::read(&binary).is_ok_and(|bytes| bytes == contents)
    {
        return Ok(binary);
    }
    let mut staging =
        tempfile::NamedTempFile::new_in(directory).map_err(|error| error.to_string())?;
    staging
        .write_all(contents)
        .map_err(|error| error.to_string())?;
    staging
        .as_file()
        .set_permissions(fs::Permissions::from_mode(0o700))
        .map_err(|error| error.to_string())?;
    staging
        .persist(&binary)
        .map_err(|error| error.to_string())?;
    Ok(binary)
}

fn process(action: &str, device_id: &str, arguments: &[&str]) -> Result<Command, String> {
    let developer = developer_dir()?;
    let cache = micro_dirs::data_dir()
        .ok_or("The Simulator helper needs a local data directory.")?
        .join("cache/simulator-native");
    let mut command = Command::new(helper(&cache)?);
    command
        .arg(developer)
        .args([action, device_id])
        .args(arguments);
    Ok(command)
}

pub(super) fn stream(device_id: &str) -> Result<Command, String> {
    let mut command = process("stream", device_id, &[])?;
    command.stdin(Stdio::null());
    Ok(command)
}

pub(super) fn pointer_stream(device_id: &str) -> Result<Command, String> {
    process("touch-stream", device_id, &[])
}

pub(super) fn send(action: &str, device_id: &str, arguments: &[&str]) -> Result<(), String> {
    query(action, device_id, arguments).map(|_| ())
}

pub(super) fn query(action: &str, device_id: &str, arguments: &[&str]) -> Result<Vec<u8>, String> {
    let output = process(action, device_id, arguments)?
        .output()
        .map_err(|error| error.to_string())?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        let error = String::from_utf8_lossy(&output.stderr);
        Err(if error.trim().is_empty() {
            "The native Simulator capability is unavailable.".to_owned()
        } else {
            error.trim().to_owned()
        })
    }
}

pub(super) fn type_text(device_id: &str, text: &str) -> Result<(), String> {
    if text.len() <= 2048
        && text
            .bytes()
            .all(|byte| matches!(byte, b' '..=b'~' | b'\t' | b'\n'))
    {
        return send("text", device_id, &[text]);
    }
    if text.len() > 8192 {
        return Err("Send at most 8,192 bytes of Simulator text per action.".into());
    }
    let developer = developer_dir()?;
    static PASTE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = PASTE.lock().map_err(|error| error.to_string())?;
    let read = || -> Result<Vec<u8>, String> {
        let output = Command::new("/usr/bin/xcrun")
            .env("DEVELOPER_DIR", &developer)
            .args(["simctl", "pbpaste", device_id])
            .output()
            .map_err(|error| error.to_string())?;
        if !output.status.success() {
            return Err("The Simulator pasteboard could not be read.".into());
        }
        Ok(output.stdout)
    };
    let previous = read()?;
    let copy = |text: &[u8]| -> Result<(), String> {
        let mut child = Command::new("/usr/bin/xcrun")
            .env("DEVELOPER_DIR", &developer)
            .args(["simctl", "pbcopy", device_id])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| error.to_string())?;
        let written = child
            .stdin
            .take()
            .ok_or("The Simulator pasteboard input is unavailable.")?
            .write_all(text);
        let output = child
            .wait_with_output()
            .map_err(|error| error.to_string())?;
        written.map_err(|error| error.to_string())?;
        if !output.status.success() {
            return Err(format!(
                "The Simulator pasteboard could not be written. {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        Ok(())
    };
    copy(text.as_bytes())?;
    let delivered = send("paste", device_id, &[]);
    let restored = read().and_then(|current| {
        if current == text.as_bytes() {
            copy(&previous)
        } else {
            Ok(())
        }
    });
    delivered.and(restored)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_helper_extracts_with_private_permissions() {
        let directory = tempfile::tempdir().unwrap();
        let cache = directory.path().join("private");
        let binary = helper(&cache).unwrap();
        assert_eq!(fs::read(&binary).unwrap(), HELPER);
        assert_eq!(fs::metadata(&binary).unwrap().mode() & 0o777, 0o700);
        assert_eq!(fs::metadata(&cache).unwrap().mode() & 0o777, 0o700);
        assert_eq!(helper(&cache).unwrap(), binary);
    }

    #[test]
    #[ignore = "requires an installed Xcode; does not launch a simulator"]
    fn embedded_helper_exposes_installed_xcode_symbols() {
        let developer = developer_dir().unwrap();
        let directory = tempfile::tempdir().unwrap();
        let executable = helper(&directory.path().join("private")).unwrap();
        let output = Command::new(executable)
            .arg(developer)
            .arg("probe")
            .output()
            .unwrap();
        assert!(output.status.success());
        let capabilities: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(capabilities["coreSimulator"], true);
        assert!(capabilities["dtuhid"].is_boolean());
        assert!(capabilities["accessibilityTranslation"].is_boolean());
    }
}
