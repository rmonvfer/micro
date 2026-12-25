#![cfg(target_os = "macos")]

use std::{path::Path, process::Command};

#[test]
#[ignore = "requires a macOS window server"]
fn device_scene_returns_keyboard_focus_to_host() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let directory = tempfile::tempdir().unwrap();
    let executable = directory.path().join("device-scene-focus");
    let compiled = Command::new("xcrun")
        .args([
            "clang",
            "-fobjc-arc",
            "-fmodules",
            "-framework",
            "AppKit",
            "-framework",
            "SceneKit",
            "-framework",
            "Metal",
        ])
        .arg(root.join("tests/device_scene_focus.m"))
        .arg(root.join("src/device_bezel/body.m"))
        .arg("-o")
        .arg(&executable)
        .output()
        .unwrap();
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let result = Command::new(executable).output().unwrap();
    assert!(
        result.status.success(),
        "focus test failed: {}",
        String::from_utf8_lossy(&result.stderr)
    );
}
