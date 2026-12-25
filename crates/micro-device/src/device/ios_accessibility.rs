#[cfg(not(all(target_os = "macos", has_simulator_accessibility)))]
use std::io::Write;
use std::path::{Path, PathBuf};

#[cfg(not(all(target_os = "macos", has_simulator_accessibility)))]
use sha2::{Digest, Sha256};

use super::tools::ToolResult;
use super::{command, Device};

#[cfg(all(target_os = "macos", has_simulator_accessibility))]
const PACKAGED: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/simulator-accessibility"));

#[cfg(not(all(target_os = "macos", has_simulator_accessibility)))]
const SOURCE: &[u8] = include_bytes!("../../assets/app/device-tools/sim-ax-settings.m");

fn helper() -> ToolResult<PathBuf> {
    let data = micro_dirs::data_dir().ok_or("Device tools need a local data directory.")?;
    helper_in(&data)
}

fn helper_in(data: &Path) -> ToolResult<PathBuf> {
    #[cfg(all(target_os = "macos", has_simulator_accessibility))]
    {
        super::ios_native::extract_helper(
            &data.join("cache/simulator-accessibility"),
            "sim-ax-settings",
            PACKAGED,
        )
    }

    #[cfg(not(all(target_os = "macos", has_simulator_accessibility)))]
    {
        let directory = data.join("cache/device-tools");
        let arch = match std::env::consts::ARCH {
            "aarch64" => "arm64",
            "x86_64" => "x86_64",
            _ => return Err("Unsupported Simulator CPU architecture.".into()),
        };
        let digest = format!("{:x}", Sha256::digest(SOURCE));
        let binary = directory.join(format!("sim-ax-settings-{arch}-{}", &digest[..12]));
        if binary.is_file() {
            return Ok(binary);
        }
        std::fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
        let staging = tempfile::tempdir_in(&directory).map_err(|e| e.to_string())?;
        let source = staging.path().join("settings.m");
        let output = staging.path().join("settings");
        std::fs::File::create(&source)
            .and_then(|mut file| file.write_all(SOURCE))
            .map_err(|e| e.to_string())?;
        command(
            "xcrun",
            &[
                "--sdk",
                "iphonesimulator",
                "clang",
                "-target",
                &format!("{arch}-apple-ios15.0-simulator"),
                "-framework",
                "CoreFoundation",
                "-O2",
                source.to_str().ok_or("Invalid Simulator tools path")?,
                "-o",
                output.to_str().ok_or("Invalid Simulator output path")?,
            ],
        )?;
        std::fs::rename(output, &binary).map_err(|e| e.to_string())?;
        Ok(binary)
    }
}

pub(super) fn run(device: &Device, args: &[&str]) -> ToolResult<String> {
    if device.host.is_some() {
        return Err("This accessibility preference requires the local Simulator helper.".into());
    }
    let helper = helper()?;
    let mut argv = vec![
        "simctl",
        "spawn",
        &device.id,
        helper.to_str().ok_or("Invalid Simulator helper path")?,
    ];
    argv.extend_from_slice(args);
    command("xcrun", &argv).map(super::tools::output)
}

#[cfg(all(test, target_os = "macos", has_simulator_accessibility))]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;

    use super::*;

    #[test]
    fn packaged_guest_extracts_into_an_empty_cache() {
        let directory = tempfile::tempdir().unwrap();
        let executable = helper_in(directory.path()).unwrap();
        assert_eq!(std::fs::read(&executable).unwrap(), PACKAGED);
        assert_eq!(
            std::fs::metadata(&executable).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert!(!directory.path().join("cache/device-tools").exists());
    }
}
