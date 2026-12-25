mod android_stream;
mod ios_accessibility;
#[cfg(target_os = "macos")]
mod ios_native;
mod pointer;
pub mod setup;
pub mod tools;
pub use pointer::{DevicePointer, PointerPhase};

use crate::device_hosts::SshDeviceHost;
use base64::Engine as _;
use std::{
    os::unix::fs::PermissionsExt as _,
    path::PathBuf,
    process::{Command, Stdio},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Platform {
    Ios,
    Android,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FrameModel {
    #[default]
    Generic,
    IPhone18Pro,
    IPhone18ProMax,
    IPadPro13M5,
    IPhoneDuo,
}

impl FrameModel {
    fn simulator(identifier: Option<&str>, name: &str) -> Self {
        if let Some(id) = identifier {
            return match id.strip_prefix("com.apple.CoreSimulator.SimDeviceType.") {
                Some("iPhone-18-Pro") => Self::IPhone18Pro,
                Some("iPhone-18-Pro-Max") => Self::IPhone18ProMax,
                Some("iPhone-Duo") => Self::IPhoneDuo,
                Some("iPad-Pro-13-inch-M5-12GB" | "iPad-Pro-13-inch-M5-16GB") => Self::IPadPro13M5,
                _ => Self::Generic,
            };
        }
        match name {
            "iPhone 18 Pro" => Self::IPhone18Pro,
            "iPhone 18 Pro Max" => Self::IPhone18ProMax,
            "iPad Pro 13-inch (M5)" | "iPad Pro 13-inch (M5) (16GB)" => Self::IPadPro13M5,
            "iPhone Duo" => Self::IPhoneDuo,
            _ => Self::Generic,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub version: String,
    pub platform: Platform,
    pub frame_model: FrameModel,
    pub booted: bool,
    pub host: Option<SshDeviceHost>,
}

fn sdk_roots() -> Vec<PathBuf> {
    let mut roots: Vec<_> = ["ANDROID_HOME", "ANDROID_SDK_ROOT"]
        .iter()
        .filter_map(std::env::var_os)
        .map(PathBuf::from)
        .collect();
    if let Some(home) = std::env::var_os("HOME") {
        roots.push(PathBuf::from(home).join("Library/Android/sdk"));
    }
    for prefix in ["/opt/homebrew", "/usr/local"] {
        roots.push(PathBuf::from(prefix).join("share/android-commandlinetools"));
    }
    roots
}

fn host_command(program: &str) -> Command {
    let mut command = Command::new(program);
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    let mut directories: Vec<_> = std::env::split_paths(&inherited)
        .filter(|p| !p.as_os_str().is_empty())
        .collect();
    for root in sdk_roots() {
        directories.push(root.join("platform-tools"));
        directories.push(root.join("emulator"));
    }
    if let Some(home) = std::env::var_os("HOME") {
        directories.push(PathBuf::from(home).join(".local/bin"));
    }
    directories
        .extend(["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"].map(PathBuf::from));
    if let Ok(search) = std::env::join_paths(directories) {
        command.env("PATH", search);
    }
    command
}

fn local_idb() -> bool {
    host_command("idb")
        .get_envs()
        .find_map(|(name, value)| (name == "PATH").then_some(value).flatten())
        .is_some_and(|path| {
            std::env::split_paths(path).any(|directory| {
                directory.join("idb").metadata().is_ok_and(|metadata| {
                    metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
                })
            })
        })
}

pub fn accessibility_tree_available(device: &Device) -> bool {
    if device.platform == Platform::Android || device.host.is_some() {
        return true;
    }
    #[cfg(target_os = "macos")]
    if ios_native::send("can-read-ax", &device.id, &[]).is_ok() {
        return true;
    }
    local_idb()
}

pub fn accessibility_tree(device: &Device) -> Result<Vec<u8>, String> {
    #[cfg(target_os = "macos")]
    if device.platform == Platform::Ios && device.host.is_none() {
        let native = ios_native::query("read-ax", &device.id, &[]);
        if native.is_ok() || !local_idb() {
            return native;
        }
    }
    match device.platform {
        Platform::Ios => device.command(
            "idb",
            &["ui", "describe-all", "--udid", &device.id, "--json"],
        ),
        Platform::Android => device.command(
            "adb",
            &[
                "-s",
                &device.id,
                "exec-out",
                "uiautomator",
                "dump",
                "/dev/tty",
            ],
        ),
    }
}

impl Device {
    pub fn is_android_hardware(&self) -> bool {
        self.platform == Platform::Android
            && !self.id.starts_with("avd:")
            && !is_adb_emulator(&self.id)
    }

    pub fn routing_key(&self) -> String {
        self.host.as_ref().map_or_else(
            || self.id.clone(),
            |host| format!("ssh:{}:{}:{}", host.id.len(), host.id, self.id),
        )
    }

    fn command(&self, program: &str, args: &[&str]) -> Result<Vec<u8>, String> {
        run_on(self.host.as_ref(), program, args)
    }

    fn process(&self, program: &str, args: &[&str]) -> Result<Command, String> {
        if let Some(host) = &self.host {
            host.process(program, args)
        } else {
            let mut command = host_command(program);
            command.args(args);
            Ok(command)
        }
    }
}

fn run_on(host: Option<&SshDeviceHost>, program: &str, args: &[&str]) -> Result<Vec<u8>, String> {
    match host {
        Some(host) => host.run(program, args),
        None => command(program, args),
    }
}

fn command(program: &str, args: &[&str]) -> Result<Vec<u8>, String> {
    let output = host_command(program)
        .args(args)
        .output()
        .map_err(|error| format!("{program}: {error}"))?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(format!(
            "{program}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

fn emulator_executable() -> Option<PathBuf> {
    sdk_roots()
        .into_iter()
        .map(|root| root.join("emulator/emulator"))
        .find(|path| path.is_file())
}

pub fn discover() -> (Vec<Device>, Vec<String>) {
    discover_on(None)
}

pub fn discover_host(host: &SshDeviceHost) -> (Vec<Device>, Vec<String>) {
    if let Err(error) = host.check() {
        return (Vec::new(), vec![error]);
    }
    discover_on(Some(host))
}

fn is_adb_emulator(serial: &str) -> bool {
    serial
        .strip_prefix("emulator-")
        .is_some_and(|port| !port.is_empty() && port.bytes().all(|byte| byte.is_ascii_digit()))
}

fn avd_version(name: &str) -> Option<String> {
    if name.contains(['/', '\\']) {
        return None;
    }
    let directory = std::env::var_os("ANDROID_AVD_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            let config = std::env::var_os("ANDROID_USER_HOME")
                .map(PathBuf::from)
                .or_else(|| {
                    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".android"))
                })?;
            Some(config.join("avd"))
        })?;
    let descriptor = std::fs::read_to_string(directory.join(format!("{name}.ini"))).ok()?;
    let api = descriptor
        .lines()
        .find_map(|line| line.trim().strip_prefix("target=android-"))?;
    (!api.is_empty()).then(|| format!("Android API {api}"))
}

fn android_adb_devices(
    output: &[u8],
    host: Option<&SshDeviceHost>,
    mut emulator_name: impl FnMut(&str) -> Option<String>,
) -> (Vec<Device>, Vec<String>) {
    let mut devices = Vec::new();
    let mut running_avds = Vec::new();
    for line in String::from_utf8_lossy(output).lines() {
        let mut fields = line.split_whitespace();
        let (Some(serial), Some("device")) = (fields.next(), fields.next()) else {
            continue;
        };
        if serial.starts_with(['-', '*'])
            || serial.starts_with("avd:")
            || !serial
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"-_.:[]%".contains(&byte))
        {
            continue;
        }
        let model = fields
            .find_map(|field| field.strip_prefix("model:"))
            .filter(|model| !model.is_empty());
        let emulator = is_adb_emulator(serial);
        let avd_name = emulator.then(|| emulator_name(serial)).flatten();
        if let Some(name) = &avd_name {
            running_avds.push(name.clone());
        }
        let name = avd_name.as_deref().or(model).unwrap_or(if emulator {
            "Android emulator"
        } else {
            "Android device"
        });
        devices.push(Device {
            id: serial.into(),
            name: name.replace('_', " "),
            version: "Android".into(),
            platform: Platform::Android,
            frame_model: FrameModel::Generic,
            booted: true,
            host: host.cloned(),
        });
    }
    (devices, running_avds)
}

/// Which device discovery backend produced an error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiscoverySource {
    IosSimulator,
    AndroidAdb,
}

/// Structured error returned when discovering devices from a platform tool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveryError {
    pub source: DiscoverySource,
    pub message: String,
}

impl std::fmt::Display for DiscoveryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for DiscoveryError {}

pub fn discover_structured(host: Option<&SshDeviceHost>) -> (Vec<Device>, Vec<DiscoveryError>) {
    let mut devices = Vec::new();
    let mut errors = Vec::new();
    match run_on(
        host,
        "xcrun",
        &["simctl", "list", "devices", "available", "--json"],
    ) {
        Ok(data) => match serde_json::from_slice::<serde_json::Value>(&data) {
            Ok(value) => {
                if let Some(runtimes) = value.get("devices").and_then(|v| v.as_object()) {
                    for (runtime, entries) in runtimes {
                        if let Some(entries) = entries.as_array() {
                            for entry in entries {
                                if let (Some(id), Some(name)) =
                                    (entry["udid"].as_str(), entry["name"].as_str())
                                {
                                    devices.push(Device {
                                        id: id.into(),
                                        name: name.into(),
                                        version: runtime
                                            .replace("com.apple.CoreSimulator.SimRuntime.", ""),
                                        frame_model: FrameModel::simulator(
                                            entry["deviceTypeIdentifier"].as_str(),
                                            name,
                                        ),
                                        platform: Platform::Ios,
                                        booted: entry["state"] == "Booted",
                                        host: host.cloned(),
                                    });
                                }
                            }
                        }
                    }
                }
            }
            Err(error) => errors.push(DiscoveryError {
                source: DiscoverySource::IosSimulator,
                message: format!("Could not read simulator list: {error}"),
            }),
        },
        Err(error) => errors.push(DiscoveryError {
            source: DiscoverySource::IosSimulator,
            message: error,
        }),
    }
    let mut running_avds = Vec::new();
    match run_on(host, "adb", &["devices", "-l"]) {
        Ok(data) => {
            let (mut android, avds) = android_adb_devices(&data, host, |serial| {
                run_on(host, "adb", &["-s", serial, "emu", "avd", "name"])
                    .ok()
                    .and_then(|output| {
                        String::from_utf8_lossy(&output)
                            .lines()
                            .next()
                            .map(str::trim)
                            .filter(|name| !name.is_empty() && !name.starts_with("KO:"))
                            .map(str::to_owned)
                    })
            });
            for device in &mut android {
                if let Ok(release) = run_on(
                    host,
                    "adb",
                    &[
                        "-s",
                        &device.id,
                        "shell",
                        "getprop",
                        "ro.build.version.release",
                    ],
                ) {
                    let release = String::from_utf8_lossy(&release);
                    if !release.trim().is_empty() {
                        device.version = format!("Android {}", release.trim());
                    }
                }
            }
            devices.extend(android);
            running_avds = avds;
        }
        Err(error) => errors.push(DiscoveryError {
            source: DiscoverySource::AndroidAdb,
            message: error,
        }),
    }
    if host.is_none()
        && let Some(emulator) = emulator_executable()
        && let Ok(output) = Command::new(&emulator).arg("-list-avds").output()
        && output.status.success()
    {
        for name in String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(str::trim)
            .filter(|name| !name.is_empty())
        {
            if !running_avds.iter().any(|running| running == name) {
                devices.push(Device {
                    id: format!("avd:{name}"),
                    name: name.replace('_', " "),
                    version: avd_version(name).unwrap_or_else(|| "Android".into()),
                    platform: Platform::Android,
                    frame_model: FrameModel::Generic,
                    booted: false,
                    host: host.cloned(),
                });
            }
        }
    }
    devices.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
    (devices, errors)
}

fn discover_on(host: Option<&SshDeviceHost>) -> (Vec<Device>, Vec<String>) {
    let (devices, errors) = discover_structured(host);
    (devices, errors.into_iter().map(|e| e.message).collect())
}

pub fn boot(device: &Device) -> Result<(), String> {
    if device.is_android_hardware() {
        return Err("Boot this Android device using its power button.".into());
    }
    match device.platform {
        Platform::Ios => {
            device.command("xcrun", &["simctl", "boot", &device.id])?;
            Ok(())
        }
        Platform::Android => {
            if device.host.is_some() {
                return Err("Boot this emulator on the SSH host, then refresh Devices.".into());
            }
            let name = device
                .id
                .strip_prefix("avd:")
                .filter(|name| !name.is_empty() && !name.starts_with('-'))
                .ok_or("Invalid emulator name")?;
            let executable =
                emulator_executable().ok_or("Android emulator executable not found")?;
            Command::new(executable)
                .args(["-avd", name])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|error| error.to_string())?;
            Ok(())
        }
    }
}

pub fn stop(device: &Device) -> Result<(), String> {
    if device.is_android_hardware() {
        return Err("Power off this Android device using its system controls.".into());
    }
    match device.platform {
        Platform::Ios => {
            device.command("xcrun", &["simctl", "shutdown", &device.id])?;
        }
        Platform::Android => {
            device.command("adb", &["-s", &device.id, "emu", "kill"])?;
        }
    }
    Ok(())
}

pub fn open(device: &Device) -> Result<(), String> {
    if device.host.is_some() {
        return Err("Use the device preview for SSH devices.".into());
    }
    match device.platform {
        Platform::Ios => {
            let app = simulator_app().ok_or("Xcode's Simulator application was not found.")?;
            let app_path = app
                .to_str()
                .ok_or("The Simulator application path is invalid.")?;
            if app.ends_with("Simulator.app") {
                device.command(
                    "open",
                    &["-a", app_path, "--args", "-CurrentDeviceUDID", &device.id],
                )?;
            } else {
                device.command("open", &["-a", app_path])?;
            }
            Ok(())
        }
        Platform::Android => Err("Android emulators open their own window.".into()),
    }
}

pub fn screen(device: &Device) -> Result<Vec<u8>, String> {
    match device.platform {
        Platform::Ios => device.command(
            "xcrun",
            &["simctl", "io", &device.id, "screenshot", "--type=png", "-"],
        ),
        Platform::Android => {
            device.command("adb", &["-s", &device.id, "exec-out", "screencap", "-p"])
        }
    }
}

pub fn tap(device: &Device, x: u32, y: u32) -> Result<(), String> {
    let (x, y) = (x.to_string(), y.to_string());
    #[cfg(target_os = "macos")]
    if device.platform == Platform::Ios && device.host.is_none() {
        return ios_native::send("tap", &device.id, &[&x, &y]);
    }
    match device.platform {
        Platform::Ios => {
            device.command("idb", &["ui", "tap", &x, &y, "--udid", &device.id])?;
        }
        Platform::Android => {
            device.command("adb", &["-s", &device.id, "shell", "input", "tap", &x, &y])?;
        }
    }
    Ok(())
}

pub fn button(device: &Device, key: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    if device.platform == Platform::Ios && device.host.is_none() {
        return ios_native::send("button", &device.id, &[key]);
    }
    match device.platform {
        Platform::Ios => {
            device.command("idb", &["ui", "button", key, "--udid", &device.id])?;
        }
        Platform::Android => {
            device.command(
                "adb",
                &["-s", &device.id, "shell", "input", "keyevent", key],
            )?;
        }
    }
    Ok(())
}

pub fn simulator_app() -> Option<PathBuf> {
    let output = command("xcode-select", &["-p"]).ok()?;
    let developer = PathBuf::from(String::from_utf8_lossy(&output).trim());
    let device_hub = developer.parent()?.join("Applications/DeviceHub.app");
    [device_hub, developer.join("Applications/Simulator.app")]
        .into_iter()
        .find(|app| app.is_dir())
}

pub fn logical_size(device: &Device, pixels: (u32, u32)) -> Result<(u32, u32), String> {
    if device.platform == Platform::Ios && device.host.is_none() {
        return Ok(pixels);
    }
    if device.platform == Platform::Android {
        let data = device.command("adb", &["-s", &device.id, "shell", "wm", "size"])?;
        let text = String::from_utf8_lossy(&data);
        let (width, height) = text
            .lines()
            .rev()
            .find_map(|line| {
                let size = line.rsplit_once(':')?.1.trim();
                let (width, height) = size.split_once('x')?;
                Some((width.parse::<u32>().ok()?, height.parse::<u32>().ok()?))
            })
            .filter(|(width, height)| *width > 0 && *height > 0)
            .ok_or("Android input dimensions are unavailable")?;
        return Ok(oriented_size((width, height), pixels));
    }
    let data = device.command("idb", &["describe", "--udid", &device.id, "--json"])?;
    let value: serde_json::Value =
        serde_json::from_slice(&data).map_err(|error| error.to_string())?;
    let dimensions = &value["screen_dimensions"];
    let width = dimensions["width_points"]
        .as_u64()
        .ok_or("Simulator input dimensions are unavailable")?;
    let height = dimensions["height_points"]
        .as_u64()
        .ok_or("Simulator input dimensions are unavailable")?;
    if width == 0 || height == 0 {
        return Err("Simulator input dimensions are unavailable".into());
    }
    Ok(oriented_size((width as u32, height as u32), pixels))
}

fn oriented_size(size: (u32, u32), pixels: (u32, u32)) -> (u32, u32) {
    if (size.0 > size.1) != (pixels.0 > pixels.1) {
        (size.1, size.0)
    } else {
        size
    }
}

pub fn swipe(device: &Device, start: (u32, u32), end: (u32, u32)) -> Result<(), String> {
    let (x1, y1, x2, y2) = (
        start.0.to_string(),
        start.1.to_string(),
        end.0.to_string(),
        end.1.to_string(),
    );
    #[cfg(target_os = "macos")]
    if device.platform == Platform::Ios && device.host.is_none() {
        return ios_native::send("swipe", &device.id, &[&x1, &y1, &x2, &y2]);
    }
    match device.platform {
        Platform::Ios => {
            device.command(
                "idb",
                &["ui", "swipe", &x1, &y1, &x2, &y2, "--udid", &device.id],
            )?;
        }
        Platform::Android => {
            device.command(
                "adb",
                &[
                    "-s", &device.id, "shell", "input", "swipe", &x1, &y1, &x2, &y2, "300",
                ],
            )?;
        }
    }
    Ok(())
}

pub fn keyboard(device: &Device, key: &str, text: Option<&str>) -> Result<(), String> {
    let code = match (device.platform.clone(), key) {
        (Platform::Ios, "enter") => Some("40"),
        (Platform::Ios, "backspace") => Some("42"),
        (Platform::Ios, "tab") => Some("43"),
        (Platform::Ios, "left") => Some("80"),
        (Platform::Ios, "right") => Some("79"),
        (Platform::Ios, "up") => Some("82"),
        (Platform::Ios, "down") => Some("81"),
        (Platform::Android, "enter") => Some("66"),
        (Platform::Android, "backspace") => Some("67"),
        (Platform::Android, "tab") => Some("61"),
        (Platform::Android, "left") => Some("21"),
        (Platform::Android, "right") => Some("22"),
        (Platform::Android, "up") => Some("19"),
        (Platform::Android, "down") => Some("20"),
        (Platform::Android, "escape") => Some("4"),
        _ => None,
    };
    #[cfg(target_os = "macos")]
    if device.platform == Platform::Ios && device.host.is_none() {
        return match (code, text.filter(|text| !text.is_empty())) {
            (Some(code), _) => ios_native::send("key", &device.id, &[code]),
            (None, Some(text)) => ios_native::type_text(&device.id, text),
            (None, None) => Ok(()),
        };
    }
    if let Some(code) = code {
        match device.platform {
            Platform::Ios => {
                device.command("idb", &["ui", "key", code, "--udid", &device.id])?;
            }
            Platform::Android => {
                device.command(
                    "adb",
                    &["-s", &device.id, "shell", "input", "keyevent", code],
                )?;
            }
        }
        return Ok(());
    }
    let Some(text) = text.filter(|text| !text.is_empty()) else {
        return Ok(());
    };
    match device.platform {
        Platform::Ios => {
            device.command("idb", &["ui", "text", text, "--udid", &device.id])?;
        }
        Platform::Android => {
            if !text.chars().all(|ch| {
                ch.is_ascii_alphanumeric() || matches!(ch, ' ' | '.' | ',' | '@' | '_' | '-')
            }) {
                return Err(
                    "This Android input method supports letters, digits and basic punctuation."
                        .into(),
                );
            }
            let escaped = text.replace(' ', "%s");
            device.command(
                "adb",
                &["-s", &device.id, "shell", "input", "text", &escaped],
            )?;
        }
    }
    Ok(())
}

pub fn rotation_available(device: &Device) -> bool {
    if device.platform == Platform::Android || device.host.is_some() {
        return true;
    }
    #[cfg(target_os = "macos")]
    if ios_native::send("can-rotate", &device.id, &[]).is_ok() {
        return true;
    }
    local_idb()
}

pub fn rotate(device: &Device) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    if device.platform == Platform::Ios && device.host.is_none() {
        let native = screen(device).and_then(|image| {
            let size = image
                .get(16..24)
                .ok_or("The Simulator screen has no dimensions.")?;
            let width = u32::from_be_bytes([size[0], size[1], size[2], size[3]]);
            let height = u32::from_be_bytes([size[4], size[5], size[6], size[7]]);
            let desired = if width > height {
                "portrait"
            } else {
                "landscape-left"
            };
            ios_native::send("rotate", &device.id, &[desired])
        });
        if native.is_ok() || !local_idb() {
            return native;
        }
    }
    match device.platform {
        Platform::Ios => {
            let current = device.command("idb", &["rotation", "--udid", &device.id])?;
            let next = if String::from_utf8_lossy(&current)
                .to_ascii_lowercase()
                .contains("landscape")
            {
                "PORTRAIT"
            } else {
                "LANDSCAPE_LEFT"
            };
            device.command("idb", &["rotation", next, "--udid", &device.id])?;
        }
        Platform::Android => {
            let current = device.command(
                "adb",
                &[
                    "-s",
                    &device.id,
                    "shell",
                    "settings",
                    "get",
                    "system",
                    "user_rotation",
                ],
            )?;
            let next = if String::from_utf8_lossy(&current).trim() == "1" {
                "0"
            } else {
                "1"
            };
            device.command(
                "adb",
                &[
                    "-s",
                    &device.id,
                    "shell",
                    "settings",
                    "put",
                    "system",
                    "accelerometer_rotation",
                    "0",
                ],
            )?;
            device.command(
                "adb",
                &[
                    "-s",
                    &device.id,
                    "shell",
                    "settings",
                    "put",
                    "system",
                    "user_rotation",
                    next,
                ],
            )?;
        }
    }
    Ok(())
}

type StopCapture = dyn Fn() + Send + Sync;

#[derive(Default)]
struct CaptureRegistry {
    quitting: bool,
    active: Vec<std::sync::Weak<StopCapture>>,
}

static CAPTURES: std::sync::LazyLock<std::sync::Mutex<CaptureRegistry>> =
    std::sync::LazyLock::new(Default::default);

pub struct FrameStream(std::sync::Arc<StopCapture>);

impl FrameStream {
    fn register(stop: impl Fn() + Send + Sync + 'static) -> Result<Self, String> {
        let mut registry = CAPTURES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if registry.quitting {
            return Err("The app is closing".into());
        }
        let stop: std::sync::Arc<StopCapture> = std::sync::Arc::new(stop);
        registry.active.retain(|entry| entry.strong_count() > 0);
        registry.active.push(std::sync::Arc::downgrade(&stop));
        Ok(Self(stop))
    }
}

pub fn stop_all_captures() {
    let active = {
        let mut registry = CAPTURES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        registry.quitting = true;
        std::mem::take(&mut registry.active)
    };
    std::thread::scope(|scope| {
        for stop in active.into_iter().filter_map(|entry| entry.upgrade()) {
            scope.spawn(move || stop());
        }
    });
}

pub struct FrameOutput {
    reader: FrameReader,
}

enum FrameReader {
    Png(std::process::ChildStdout),
    Android(Box<android_stream::Output>),
}

impl FrameOutput {
    pub fn transport(&self) -> &'static str {
        match &self.reader {
            FrameReader::Png(_) => "framebuffer",
            FrameReader::Android(reader) => reader.transport(),
        }
    }

    pub fn next_frame(&mut self) -> Result<Vec<u8>, String> {
        match &mut self.reader {
            FrameReader::Png(reader) => next_png(reader),
            FrameReader::Android(reader) => reader.next(),
        }
    }
}

impl Drop for FrameStream {
    fn drop(&mut self) {
        let stop = self.0.clone();
        std::thread::spawn(move || stop());
    }
}

pub fn start_stream(device: &Device) -> Result<(FrameStream, FrameOutput), String> {
    if device.platform == Platform::Android {
        let cancellation = std::sync::Arc::new(android_stream::Cancellation::default());
        let stop = cancellation.clone();
        let stream = FrameStream::register(move || stop.cancel())?;
        let output = android_stream::start(device, cancellation)?;
        return Ok((
            stream,
            FrameOutput {
                reader: FrameReader::Android(Box::new(output)),
            },
        ));
    }
    #[cfg(target_os = "macos")]
    if device.platform == Platform::Ios && device.host.is_none() {
        match ios_native::stream(&device.id).and_then(start_frame_source) {
            Ok(stream) => return Ok(stream),
            Err(error) => log::debug!("Using simctl frame capture for {}: {error}", device.id),
        }
    }
    let mut upstream = device.process(
        "/bin/sh",
        &[
            "-c",
            r#"exec 3<&0; parent=$$;
                trap 'kill "$capture" "$watcher" 2>/dev/null; wait; exit' HUP TERM INT;
                ( while xcrun simctl io "$1" screenshot --type=png -; do sleep 0.06; done ) & capture=$!;
                ( read -r _; kill -TERM "$parent" 2>/dev/null ) <&3 & watcher=$!;
                wait "$capture"; kill "$watcher" 2>/dev/null"#,
            "harness-device",
            &device.id,
        ],
    )?;
    upstream.stdin(Stdio::piped());
    start_frame_source(upstream)
}

fn start_frame_source(mut upstream: Command) -> Result<(FrameStream, FrameOutput), String> {
    let source = std::sync::Arc::new(std::sync::Mutex::new(None::<ChildCapture>));
    let stop = source.clone();
    let mut slot = source
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let stream = FrameStream::register(move || {
        let mut slot = stop.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(mut capture) = slot.take() {
            if capture.child.stdin.take().is_some() {
                capture.wait_for_exit(std::time::Duration::from_secs(2));
            }
            let _ = capture.child.kill();
            let _ = capture.child.wait();
        }
    })?;
    let mut child = upstream
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| error.to_string())?;
    let output = child.stdout.take().expect("piped device framebuffer");
    *slot = Some(ChildCapture { child });
    drop(slot);
    Ok((
        stream,
        FrameOutput {
            reader: FrameReader::Png(output),
        },
    ))
}

struct ChildCapture {
    child: std::process::Child,
}

impl ChildCapture {
    fn wait_for_exit(&mut self, timeout: std::time::Duration) {
        let deadline = std::time::Instant::now() + timeout;
        while matches!(self.child.try_wait(), Ok(None)) && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}

pub fn next_png(reader: &mut impl std::io::Read) -> Result<Vec<u8>, String> {
    let mut signature = [0; 8];
    reader
        .read_exact(&mut signature)
        .map_err(|error| error.to_string())?;
    if &signature != b"\x89PNG\r\n\x1a\n" {
        return Err("Device stream returned invalid PNG data".into());
    }
    let mut frame = signature.to_vec();
    loop {
        let mut header = [0; 8];
        reader
            .read_exact(&mut header)
            .map_err(|error| error.to_string())?;
        let length = u32::from_be_bytes(header[..4].try_into().unwrap()) as usize;
        if length > 16 * 1024 * 1024 || frame.len() + length + 12 > 32 * 1024 * 1024 {
            return Err("Device stream frame exceeds the size limit".into());
        }
        frame.extend_from_slice(&header);
        let offset = frame.len();
        frame.resize(offset + length + 4, 0);
        reader
            .read_exact(&mut frame[offset..])
            .map_err(|error| error.to_string())?;
        if &header[4..] == b"IEND" {
            return Ok(frame);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use micro_tools::Tool;

    #[test]
    fn simulator_frame_uses_the_hardware_type_after_renaming() {
        assert_eq!(
            FrameModel::simulator(
                Some("com.apple.CoreSimulator.SimDeviceType.iPad-Pro-13-inch-M5-16GB"),
                "Design review",
            ),
            FrameModel::IPadPro13M5
        );
        assert_eq!(
            FrameModel::simulator(
                Some("com.apple.CoreSimulator.SimDeviceType.iPhone-SE"),
                "iPhone 18 Pro",
            ),
            FrameModel::Generic
        );
    }

    #[test]
    fn hinge_feedback_requires_a_valid_angle() {
        assert_eq!(
            parse_hinge(br#"{"angle":117.5}"#).unwrap(),
            HingeState {
                angle: 117.5,
                range: Some((0., 180.))
            }
        );
        assert!(parse_hinge(br#"{"angle":181}"#).is_err());
        assert!(parse_hinge(br#"{"angle":"90"}"#).is_err());
    }

    #[tokio::test]
    async fn device_tool_denies_access_when_disabled() {
        let tool = DeviceTool::new(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(
            false,
        )));
        assert!(tool
            .execute(&serde_json::json!({"action":"list"}))
            .await
            .unwrap_err()
            .contains("disabled"));
    }

    #[tokio::test]
    async fn device_access_is_scoped_and_revocation_is_live() {
        let allowed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let denied = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let first = DeviceTool::new(allowed.clone());
        let second = DeviceTool::new(denied.clone());
        assert!(second
            .execute(&serde_json::json!({"action":"list"}))
            .await
            .unwrap_err()
            .contains("disabled"));
        assert!(first
            .execute(&serde_json::json!({"action":"list"}))
            .await
            .is_ok());
        allowed.store(false, std::sync::atomic::Ordering::SeqCst);
        assert!(first
            .execute(&serde_json::json!({"action":"list"}))
            .await
            .unwrap_err()
            .contains("disabled"));
        assert!(!denied.load(std::sync::atomic::Ordering::SeqCst));
    }

    #[tokio::test]
    #[ignore = "requires an explicitly designated disposable Android emulator"]
    async fn disposable_android_agent_access_and_revocation() {
        let id = std::env::var("MICRO_DEVICE_QA_ID")
            .expect("set MICRO_DEVICE_QA_ID to a disposable emulator");
        assert!(id.starts_with("emulator-"));
        let access = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let tool = DeviceTool::new(access.clone());
        let list = tool
            .execute(&serde_json::json!({"action":"list"}))
            .await
            .unwrap();
        assert!(list.contains(&id));
        tool.execute(&serde_json::json!({"action":"home", "device_id":id}))
            .await
            .unwrap();
        access.store(false, std::sync::atomic::Ordering::SeqCst);
        assert!(tool
            .execute(&serde_json::json!({"action":"list"}))
            .await
            .unwrap_err()
            .contains("disabled"));
    }

    #[test]
    #[ignore = "requires an explicitly designated disposable Android emulator"]
    fn disposable_android_stream_and_controls() {
        let id = std::env::var("MICRO_DEVICE_QA_ID")
            .expect("set MICRO_DEVICE_QA_ID to a disposable emulator");
        assert!(id.starts_with("emulator-"));
        let (devices, errors) = discover();
        let device = devices
            .iter()
            .find(|device| device.id == id && device.platform == Platform::Android && device.booted)
            .unwrap_or_else(|| panic!("disposable emulator not found: {errors:?}"));
        assert!(!details(device).unwrap().is_empty());
        assert!(
            hinge(device).unwrap().is_none(),
            "the disposable Pixel 4 must not advertise a hinge"
        );
        button(device, "3").unwrap();
        let (stream, mut output) = start_stream(device).unwrap();
        let interaction = device.clone();
        let wake = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(500));
            for _ in 0..3 {
                swipe(&interaction, (300, 600), (300, 200)).unwrap();
            }
        });
        let frame = output.next_frame().unwrap();
        wake.join().unwrap();
        assert!(frame.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert!(frame.len() > 24);
        let width = u32::from_be_bytes(frame[16..20].try_into().unwrap());
        let height = u32::from_be_bytes(frame[20..24].try_into().unwrap());
        let size = logical_size(device, (width, height)).unwrap();
        assert!(size.0 > 0 && size.1 > 0);
        rotate(device).unwrap();
        rotate(device).unwrap();
        drop(stream);
    }

    #[test]
    fn adb_discovery_routes_only_authorized_usb_wireless_and_emulator_devices() {
        let listing = b"List of devices attached
            R58M123ABC device usb:1-1 product:shiba model:Pixel_8 transport_id:1
            192.0.2.10:5555 device transport_id:2
            [2001:db8::1]:37133 device model:Pixel_9 transport_id:3
            adb-ABCD-X1._adb-tls-connect._tcp. device model:Pixel_7 transport_id:4
            emulator-5590 device model:sdk_gphone64_arm64 transport_id:5
            emulator-phone device model:Phone transport_id:6
            blocked unauthorized usb:1-3
            disconnected offline transport_id:7
            recovery-device recovery transport_id:8
            restricted no permissions
            -fake device
            avd:fake device
";
        let host = SshDeviceHost {
            id: "lab".into(),
            label: "Lab".into(),
            target: "lab.example".into(),
            port: None,
            identity_file: None,
            config_file: None,
        };
        for source in [None, Some(&host)] {
            let (devices, running) = android_adb_devices(listing, source, |serial| {
                assert_eq!(serial, "emulator-5590");
                Some("Pixel_Emulator".into())
            });
            assert_eq!(running, ["Pixel_Emulator"]);
            assert_eq!(
                devices
                    .iter()
                    .map(|device| device.id.as_str())
                    .collect::<Vec<_>>(),
                [
                    "R58M123ABC",
                    "192.0.2.10:5555",
                    "[2001:db8::1]:37133",
                    "adb-ABCD-X1._adb-tls-connect._tcp.",
                    "emulator-5590",
                    "emulator-phone"
                ]
            );
            assert_eq!(devices[0].name, "Pixel 8");
            assert_eq!(devices[1].name, "Android device");
            assert_eq!(devices[4].name, "Pixel Emulator");
            for (index, device) in devices.iter().enumerate() {
                assert!(device.booted);
                assert_eq!(device.is_android_hardware(), index != 4);
                let expected_key = source
                    .map_or_else(|| device.id.clone(), |_| format!("ssh:3:lab:{}", device.id));
                assert_eq!(device.routing_key(), expected_key);
                let command = device
                    .process("adb", &["-s", &device.id, "get-state"])
                    .unwrap();
                let args = command.get_args().collect::<Vec<_>>();
                if source.is_some() {
                    let script = args.last().unwrap().to_string_lossy();
                    assert!(script.contains(&device.id));
                    assert!(script.contains("get-state"));
                } else {
                    assert_eq!(args, ["-s", device.id.as_str(), "get-state"]);
                }
                if device.is_android_hardware() {
                    assert!(boot(device).is_err());
                    assert!(stop(device).is_err());
                    assert!(hinge(device).unwrap().is_none());
                    assert!(tools::perform(
                        device,
                        &tools::Action::Location("0".into(), "0".into())
                    )
                    .is_err());
                    assert!(tools::perform(
                        device,
                        &tools::Action::Configure(tools::Setting::Orientation, "Portrait"),
                    )
                    .is_err());
                }
            }
        }
    }

    #[test]
    fn input_dimensions_follow_the_stream_orientation() {
        assert_eq!(oriented_size((1080, 2400), (600, 1200)), (1080, 2400));
        assert_eq!(oriented_size((1080, 2400), (1200, 600)), (2400, 1080));
    }

    #[test]
    fn stream_frames_are_delimited_and_reject_large_chunks() {
        let mut frame = b"\x89PNG\r\n\x1a\n".to_vec();
        frame.extend(0u32.to_be_bytes());
        frame.extend(b"IEND");
        frame.extend([0u8; 4]);
        let mut two = frame.clone();
        two.extend(&frame);
        let mut input = std::io::Cursor::new(two);
        assert_eq!(next_png(&mut input).unwrap(), frame);
        assert_eq!(next_png(&mut input).unwrap(), frame);
        let mut invalid = b"\x89PNG\r\n\x1a\n".to_vec();
        invalid.extend((16u32 * 1024 * 1024 + 1).to_be_bytes());
        invalid.extend(b"IDAT");
        assert!(next_png(&mut std::io::Cursor::new(invalid)).is_err());
    }
}

pub type DeviceAccess = std::sync::Arc<std::sync::atomic::AtomicBool>;

pub struct DeviceTool {
    access: DeviceAccess,
}

impl DeviceTool {
    pub fn new(access: DeviceAccess) -> Self {
        Self { access }
    }
}

#[async_trait::async_trait]
impl micro_tools::Tool for DeviceTool {
    fn definition(&self) -> micro_types::ToolDefinition {
        micro_types::ToolDefinition {
            name: "device".into(),
            description: "Inspect and control local iOS simulators, Android emulators, and authorized Android devices when device agent access is enabled in settings. List devices first. Capture returns the current screen. Touch coordinates use iOS points or Android pixels. Actions affect the selected local device.".into(),
            parameters: serde_json::json!({"type":"object","properties":{
                "action":{"type":"string","enum":["list","capture","boot","stop","tap","swipe","home","back","rotate","text"]},
                "device_id":{"type":"string"}, "x":{"type":"integer","minimum":0}, "y":{"type":"integer","minimum":0},
                "end_x":{"type":"integer","minimum":0}, "end_y":{"type":"integer","minimum":0}, "text":{"type":"string"}
            },"required":["action"],"additionalProperties":false}),
            constrained_sampling: None,
        }
    }

    fn execution_mode(&self) -> Option<micro_types::ToolExecutionMode> {
        Some(micro_types::ToolExecutionMode::Sequential)
    }

    async fn execute_content(
        &self,
        arguments: &serde_json::Value,
        _: &micro_tools::Progress,
    ) -> Result<Vec<micro_types::ContentBlock>, String> {
        if arguments["action"] != "capture" {
            return self
                .execute(arguments)
                .await
                .map(|text| vec![micro_types::ContentBlock::text(text)]);
        }
        if !self.access.load(std::sync::atomic::Ordering::SeqCst) {
            return Err("Device agent access is disabled in Settings → Devices.".into());
        }
        let id = arguments["device_id"]
            .as_str()
            .ok_or("A device_id is required")?
            .to_owned();
        let access = self.access.clone();
        let bytes = tokio::task::spawn_blocking(move || {
            if !access.load(std::sync::atomic::Ordering::SeqCst) {
                return Err("Device agent access is disabled in Settings → Devices.".into());
            }
            let (devices, _) = discover();
            let device = devices
                .iter()
                .find(|device| device.id == id && device.booted)
                .ok_or("Device is not running")?;
            screen(device)
        })
        .await
        .map_err(|error| error.to_string())??;
        Ok(vec![micro_types::ContentBlock::Image {
            data: base64::engine::general_purpose::STANDARD.encode(bytes),
            mime_type: "image/png".into(),
        }])
    }

    async fn execute(&self, arguments: &serde_json::Value) -> Result<String, String> {
        if !self.access.load(std::sync::atomic::Ordering::SeqCst) {
            return Err("Device agent access is disabled in Settings → Devices.".into());
        }
        let arguments = arguments.clone();
        let access = self.access.clone();
        tokio::task::spawn_blocking(move || {
            if !access.load(std::sync::atomic::Ordering::SeqCst) {
                return Err("Device agent access is disabled in Settings → Devices.".into());
            }
            let action = arguments["action"].as_str().ok_or("An action is required")?;
            let (devices, errors) = discover();
            if action == "list" {
                let list: Vec<_> = devices.iter().map(|device| serde_json::json!({
                    "id":device.id, "name":device.name, "version":device.version,
                    "physical":device.is_android_hardware(),
                    "platform":if device.platform == Platform::Ios { "ios" } else { "android" }, "booted":device.booted
                })).collect();
                return Ok(serde_json::json!({"devices":list,"errors":errors}).to_string());
            }
            let id = arguments["device_id"].as_str().ok_or("A device_id is required")?;
            let device = devices.iter().find(|device| device.id == id).ok_or("Device is not available")?;
            let coordinate = |name: &str| arguments[name].as_u64().and_then(|value| u32::try_from(value).ok()).ok_or_else(|| format!("A nonnegative {name} is required"));
            match action {
                "boot" if !device.booted => boot(device)?,
                "stop" if device.booted => stop(device)?,
                "tap" if device.booted => tap(device, coordinate("x")?, coordinate("y")?)?,
                "swipe" if device.booted => swipe(device, (coordinate("x")?, coordinate("y")?), (coordinate("end_x")?, coordinate("end_y")?))?,
                "home" if device.booted => button(device, if device.platform == Platform::Ios { "HOME" } else { "3" })?,
                "back" if device.booted && device.platform == Platform::Android => button(device, "4")?,
                "rotate" if device.booted => rotate(device)?,
                "text" if device.booted => keyboard(device, "text", Some(arguments["text"].as_str().ok_or("Text is required")?))?,
                _ => return Err("Action is unavailable for this device or state".into()),
            }
            Ok(format!("{action} completed on {}", device.name))
        }).await.map_err(|error| error.to_string())?
    }
}

pub fn details(device: &Device) -> Result<String, String> {
    if device.platform == Platform::Ios && device.host.is_none() {
        return Ok(format!(
            "Model: {}\nRuntime: {}\nDevice: {}",
            device.name, device.version, device.id
        ));
    }
    match device.platform {
        Platform::Ios => {
            let data = device.command("idb", &["describe", "--udid", &device.id, "--json"])?;
            let value: serde_json::Value =
                serde_json::from_slice(&data).map_err(|error| error.to_string())?;
            serde_json::to_string_pretty(&value).map_err(|error| error.to_string())
        }
        Platform::Android => {
            let mut rows = vec![format!("Serial: {}", device.id)];
            for (label, property) in [
                ("Model", "ro.product.model"),
                ("Android", "ro.build.version.release"),
                ("API level", "ro.build.version.sdk"),
                ("Architecture", "ro.product.cpu.abi"),
            ] {
                let output =
                    device.command("adb", &["-s", &device.id, "shell", "getprop", property])?;
                rows.push(format!(
                    "{label}: {}",
                    String::from_utf8_lossy(&output).trim()
                ));
            }
            Ok(rows.join("\n"))
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HingeState {
    pub angle: f32,
    pub range: Option<(f32, f32)>,
}

pub fn hinge(device: &Device) -> Result<Option<HingeState>, String> {
    if device.is_android_hardware() {
        return Ok(None);
    }
    match device.platform {
        Platform::Ios => {
            #[cfg(target_os = "macos")]
            if device.host.is_none() {
                if let Ok(value) = ios_native::query("hinge", &device.id, &[]) {
                    return parse_hinge(&value).map(Some);
                }
                if !local_idb() {
                    return Ok(None);
                }
            }
            if device.frame_model != FrameModel::IPhoneDuo {
                return Ok(None);
            }
            let data = device.command("idb", &["hinge", "--udid", &device.id, "--json"])?;
            parse_hinge(&data).map(Some)
        }
        Platform::Android => {
            let data = device.command(
                "adb",
                &["-s", &device.id, "emu", "sensor", "get", "hinge-angle0"],
            )?;
            let text = String::from_utf8_lossy(&data);
            if text.contains("sensor is disabled") || text.contains("unknown sensor name") {
                return Ok(None);
            }
            let angle = text
                .lines()
                .find_map(|line| {
                    line.split_once('=')
                        .filter(|(name, _)| name.trim() == "hinge-angle0")
                        .and_then(|(_, angle)| angle.trim().parse::<f32>().ok())
                })
                .filter(|angle| angle.is_finite())
                .ok_or("The emulator returned an invalid hinge angle")?;
            let range = device
                .host
                .is_none()
                .then(|| device.command("adb", &["-s", &device.id, "emu", "avd", "path"]))
                .transpose()
                .ok()
                .flatten()
                .and_then(|bytes| String::from_utf8(bytes).ok())
                .and_then(|text| text.lines().next().map(PathBuf::from))
                .and_then(|path| std::fs::read_to_string(path.join("hardware-qemu.ini")).ok())
                .and_then(|config| {
                    config.lines().find_map(|line| {
                        let (key, value) = line.split_once('=')?;
                        if key.trim() != "hw.sensor.hinge.ranges" {
                            return None;
                        }
                        let first = value.split(',').next()?.trim();
                        let (min, max) = first.split_once('-')?;
                        let (min, max) = (
                            min.trim().parse::<f32>().ok()?,
                            max.trim().parse::<f32>().ok()?,
                        );
                        (min.is_finite() && max.is_finite() && min < max).then_some((min, max))
                    })
                });
            Ok(Some(HingeState { angle, range }))
        }
    }
}

fn parse_hinge(data: &[u8]) -> Result<HingeState, String> {
    let value: serde_json::Value =
        serde_json::from_slice(data).map_err(|error| error.to_string())?;
    let angle = value["angle"]
        .as_f64()
        .filter(|angle| angle.is_finite() && (0. ..=180.).contains(angle))
        .ok_or("The simulator returned an invalid hinge angle")? as f32;
    Ok(HingeState {
        angle,
        range: Some((0., 180.)),
    })
}

pub fn set_hinge(device: &Device, angle: f32) -> Result<HingeState, String> {
    let state = hinge(device)?.ok_or("This device does not report a hinge")?;
    let (min, max) = state
        .range
        .ok_or("This emulator's hinge range is unavailable")?;
    if !angle.is_finite() || !(min..=max).contains(&angle) {
        return Err("Hinge angle is outside the device's supported range".into());
    }
    let value = angle.to_string();
    match device.platform {
        Platform::Ios => {
            #[cfg(target_os = "macos")]
            if device.host.is_none() {
                let native = ios_native::send("set-hinge", &device.id, &[&value]);
                if native.is_ok() || !local_idb() {
                    native?;
                    return observe_ios_hinge(device, angle);
                }
            }
            device.command("idb", &["hinge", &value, "--udid", &device.id, "--json"])?;
            return observe_ios_hinge(device, angle);
        }
        Platform::Android => {
            let output = device.command(
                "adb",
                &[
                    "-s",
                    &device.id,
                    "emu",
                    "sensor",
                    "set",
                    "hinge-angle0",
                    &value,
                ],
            )?;
            if String::from_utf8_lossy(&output).contains("KO:") {
                return Err("The emulator rejected the hinge setting".into());
            }
        }
    }
    let observed = hinge(device)?.ok_or("The device no longer reports a hinge")?;
    if (observed.angle - angle).abs() > 0.125 {
        return Err("The device did not confirm the requested hinge angle".into());
    }
    Ok(observed)
}

fn observe_ios_hinge(device: &Device, angle: f32) -> Result<HingeState, String> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while std::time::Instant::now() < deadline {
        let observed = hinge(device)?.ok_or("The device no longer reports a hinge")?;
        if (observed.angle - angle).abs() <= 0.5 {
            return Ok(observed);
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    Err("The Simulator did not confirm the requested hinge angle".into())
}
