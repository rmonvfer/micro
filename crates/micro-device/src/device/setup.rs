use std::process::Stdio;

use super::{discover, emulator_executable, host_command, Platform};

pub struct LocalSupport {
    pub ios: bool,
    pub android: bool,
    pub emulator: bool,
    pub ios_count: usize,
    pub android_count: usize,
    pub discovery_errors: Vec<String>,
}

impl LocalSupport {
    pub fn check() -> Self {
        let (devices, discovery_errors) = discover();
        let ios_count = devices
            .iter()
            .filter(|device| device.platform == Platform::Ios)
            .count();
        let android_count = devices.len() - ios_count;
        Self {
            ios: works("xcrun", &["simctl", "help"]),
            android: works("adb", &["version"]),
            emulator: emulator_executable().is_some() || works("emulator", &["-version"]),
            ios_count,
            android_count,
            discovery_errors,
        }
    }
}

fn works(program: &str, args: &[&str]) -> bool {
    host_command(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}
