#[cfg(test)]
use super::command;
use super::{Device, Platform};

pub type ToolResult<T> = std::result::Result<T, String>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Setting {
    Appearance,
    TextSize,
    Orientation,
    ReduceMotion,
    IncreaseContrast,
    ReduceTransparency,
    ShowBorders,
    VoiceOver,
    LiquidGlass,
    ColorFilter,
    Network,
}

#[derive(Clone, Default)]
pub struct Details {
    pub foreground: Option<String>,
    pub appearance: Option<String>,
    pub text_size: Option<String>,
    pub reduce_motion: Option<bool>,
    pub contrast: Option<bool>,
    pub reduce_transparency: Option<bool>,
    pub show_borders: Option<bool>,
    pub voice_over: Option<bool>,
    pub liquid_glass: Option<String>,
    pub color_filter: Option<String>,
    pub network: Option<bool>,
}

#[derive(Clone)]
pub enum Action {
    Open(String),
    Launch(String),
    Terminate(String),
    Configure(Setting, &'static str),
    Location(String, String),
    ClearLocation,
    Permission {
        app: String,
        service: &'static str,
        decision: &'static str,
    },
    Push {
        app: String,
        alert: String,
    },
}

fn checked_id(value: &str) -> ToolResult<&str> {
    let value = value.trim();
    if value.is_empty()
        || value.starts_with('-')
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
    {
        return Err("Enter a valid app identifier.".into());
    }
    Ok(value)
}

pub(super) fn output(bytes: Vec<u8>) -> String {
    String::from_utf8_lossy(&bytes).trim().to_owned()
}

fn sim(device: &Device, operation: &str, args: &[&str]) -> ToolResult<String> {
    let mut argv = vec!["simctl", operation, &device.id];
    argv.extend_from_slice(args);
    device.command("xcrun", &argv).map(output)
}

fn shell(device: &Device, args: &[&str]) -> ToolResult<String> {
    // adb shell takes one remote command line, even when called with separate host arguments.
    let quoted = args
        .iter()
        .map(|arg| format!("'{}'", arg.replace('\'', "'\\''")))
        .collect::<Vec<_>>()
        .join(" ");
    let result = output(device.command("adb", &["-s", &device.id, "shell", &quoted])?);
    if result
        .lines()
        .any(|line| line.starts_with("Error:") || line.contains("No activities found to run"))
    {
        return Err(result);
    }
    Ok(result)
}

fn foreground_android(device: &Device) -> Option<String> {
    let dump = shell(device, &["dumpsys", "window"]).ok()?;
    dump.lines()
        .filter(|line| line.contains("mCurrentFocus=") || line.contains("mFocusedApp="))
        .flat_map(str::split_whitespace)
        .filter_map(|token| token.split_once('/'))
        .find_map(|(app, _)| checked_id(app).ok().map(str::to_owned))
}

pub fn inspect(device: &Device) -> ToolResult<Details> {
    if !device.booted {
        return Err("Start the device to inspect it.".into());
    }
    match device.platform {
        Platform::Ios => {
            let appearance = sim(device, "ui", &["appearance"])?;
            let content = sim(device, "ui", &["content_size"]).ok();
            let text_size = content.map(|s| {
                if s.starts_with("accessibility") {
                    "Extra large"
                } else if ["small", "medium", "extra-small"].contains(&s.as_str()) {
                    "Small"
                } else if s.contains("extra") {
                    "Large"
                } else {
                    "Default"
                }
                .to_owned()
            });
            let accessibility = super::ios_accessibility::run(device, &["status"])
                .ok()
                .and_then(|value| serde_json::from_str::<serde_json::Value>(&value).ok());
            let get = |key: &str| {
                accessibility
                    .as_ref()?
                    .get(key)?
                    .as_str()
                    .map(str::to_owned)
            };
            let toggle = |key| match get(key).as_deref() {
                Some("on") => Some(true),
                Some("off") => Some(false),
                _ => None,
            };
            Ok(Details {
                reduce_motion: toggle("reduce-motion"),
                reduce_transparency: toggle("reduce-transparency"),
                show_borders: toggle("show-borders"),
                voice_over: toggle("voiceover"),
                liquid_glass: get("liquid-glass"),
                color_filter: get("color-filter"),
                appearance: Some(appearance),
                text_size,
                contrast: sim(device, "ui", &["increase_contrast"])
                    .ok()
                    .map(|s| s == "enabled"),
                ..Details::default()
            })
        }
        Platform::Android => {
            let night = shell(device, &["cmd", "uimode", "night"])?;
            let get = |namespace, key| shell(device, &["settings", "get", namespace, key]).ok();
            let text_size = get("system", "font_scale")
                .and_then(|s| s.parse::<f32>().ok())
                .map(|v| {
                    if v <= 0.9 {
                        "Small"
                    } else if v >= 1.25 {
                        "Extra large"
                    } else if v >= 1.1 {
                        "Large"
                    } else {
                        "Default"
                    }
                    .to_owned()
                });
            Ok(Details {
                foreground: foreground_android(device),
                appearance: if night.contains("yes") {
                    Some("dark".into())
                } else if night.contains("no") {
                    Some("light".into())
                } else {
                    None
                },
                text_size,
                reduce_motion: get("global", "animator_duration_scale")
                    .and_then(|v| v.parse::<f32>().ok())
                    .map(|v| v == 0.),
                network: get("global", "wifi_on").and_then(|v| match v.as_str() {
                    "0" => Some(false),
                    "1" => Some(true),
                    _ => None,
                }),
                ..Details::default()
            })
        }
    }
}

fn configure(device: &Device, setting: Setting, value: &str) -> ToolResult<()> {
    let ios = device.platform == Platform::Ios;
    let on = value == "on";
    match setting {
        Setting::Appearance if ["light", "dark"].contains(&value) => {
            if ios {
                sim(device, "ui", &["appearance", value])?;
            } else {
                shell(
                    device,
                    &[
                        "cmd",
                        "uimode",
                        "night",
                        if value == "dark" { "yes" } else { "no" },
                    ],
                )?;
            }
        }
        Setting::TextSize => {
            let (category, scale) = match value {
                "Small" => ("small", "0.85"),
                "Default" => ("large", "1.0"),
                "Large" => ("extra-extra-large", "1.15"),
                "Extra large" => ("accessibility-large", "1.3"),
                _ => return Err("Unknown text size.".into()),
            };
            if ios {
                sim(device, "ui", &["content_size", category])?;
            } else {
                shell(device, &["settings", "put", "system", "font_scale", scale])?;
            }
        }
        Setting::IncreaseContrast if ios => {
            sim(
                device,
                "ui",
                &["increase_contrast", if on { "enabled" } else { "disabled" }],
            )?;
        }
        Setting::ReduceMotion
        | Setting::ReduceTransparency
        | Setting::ShowBorders
        | Setting::VoiceOver
        | Setting::LiquidGlass
        | Setting::ColorFilter
            if ios =>
        {
            let key = match setting {
                Setting::ReduceMotion => "reduce-motion",
                Setting::ReduceTransparency => "reduce-transparency",
                Setting::ShowBorders => "show-borders",
                Setting::VoiceOver => "voiceover",
                Setting::LiquidGlass => "liquid-glass",
                Setting::ColorFilter => "color-filter",
                _ => unreachable!(),
            };
            super::ios_accessibility::run(device, &["set", key, value])?;
        }
        Setting::Network if !ios => {
            shell(
                device,
                &["svc", "wifi", if on { "enable" } else { "disable" }],
            )?;
        }
        Setting::ReduceMotion if !ios => {
            for key in [
                "window_animation_scale",
                "transition_animation_scale",
                "animator_duration_scale",
            ] {
                shell(
                    device,
                    &["settings", "put", "global", key, if on { "0" } else { "1" }],
                )?;
            }
        }
        Setting::Orientation if !ios && !device.is_android_hardware() => {
            let gravity = match value {
                "Portrait" => "0:9.81:0",
                "Landscape left" => "9.81:0:0",
                "Upside down" => "0:-9.81:0",
                "Landscape right" => "-9.81:0:0",
                _ => return Err("Unknown orientation.".into()),
            };
            shell(
                device,
                &["settings", "put", "system", "accelerometer_rotation", "1"],
            )?;
            device.command(
                "adb",
                &[
                    "-s",
                    &device.id,
                    "emu",
                    "sensor",
                    "set",
                    "acceleration",
                    gravity,
                ],
            )?;
        }
        _ => return Err("This setting is unavailable on the device.".into()),
    }
    Ok(())
}

pub fn perform(device: &Device, action: &Action) -> ToolResult<()> {
    let ios = device.platform == Platform::Ios;
    match action {
        Action::Configure(setting, value) => configure(device, *setting, value)?,
        Action::Open(value) => {
            let url = url::Url::parse(value.trim()).map_err(|_| "Enter a URL with a scheme.")?;
            if ios {
                sim(device, "openurl", &[url.as_str()])?;
            } else {
                shell(
                    device,
                    &[
                        "am",
                        "start",
                        "-a",
                        "android.intent.action.VIEW",
                        "-d",
                        url.as_str(),
                    ],
                )?;
            }
        }
        Action::Launch(value) => {
            let app = checked_id(value)?;
            if ios {
                sim(device, "launch", &[app])?;
            } else {
                shell(
                    device,
                    &[
                        "am",
                        "start",
                        "-W",
                        "-a",
                        "android.intent.action.MAIN",
                        "-c",
                        "android.intent.category.LAUNCHER",
                        "-p",
                        app,
                    ],
                )?;
            }
        }
        Action::Terminate(value) => {
            let app = checked_id(value)?;
            if ios {
                sim(device, "terminate", &[app])?;
            } else {
                shell(device, &["am", "force-stop", app])?;
            }
        }
        Action::Location(lat, lon) => {
            if device.is_android_hardware() {
                return Err("Setting a simulated location requires an emulator.".into());
            }
            let coordinate = |value: &str, limit: f64| {
                value
                    .trim()
                    .parse::<f64>()
                    .ok()
                    .filter(|v| v.is_finite() && v.abs() <= limit)
                    .map(|v| v.to_string())
                    .ok_or("Enter valid latitude and longitude.")
            };
            let lat = coordinate(lat, 90.)?;
            let lon = coordinate(lon, 180.)?;
            if ios {
                sim(device, "location", &["set", &format!("{lat},{lon}")])?;
            } else {
                device.command("adb", &["-s", &device.id, "emu", "geo", "fix", &lon, &lat])?;
            }
        }
        Action::ClearLocation if ios => {
            sim(device, "location", &["clear"])?;
        }
        Action::Permission {
            app,
            service,
            decision,
        } => {
            let app = checked_id(app)?;
            if !["grant", "revoke", "reset"].contains(decision) {
                return Err("Unknown permission decision.".into());
            }
            if ios {
                sim(device, "privacy", &[decision, service, app])?;
            } else {
                if *decision == "reset" {
                    return Err("Reset is unavailable on Android.".into());
                }
                let keys: &[&str] = match *service {
                    "camera" => &["CAMERA"],
                    "microphone" => &["RECORD_AUDIO"],
                    "photos" => &["READ_MEDIA_IMAGES", "READ_EXTERNAL_STORAGE"],
                    "contacts" => &["READ_CONTACTS", "WRITE_CONTACTS"],
                    "calendar" => &["READ_CALENDAR", "WRITE_CALENDAR"],
                    "location" => &["ACCESS_FINE_LOCATION", "ACCESS_COARSE_LOCATION"],
                    "notifications" => &["POST_NOTIFICATIONS"],
                    "motion" => &["ACTIVITY_RECOGNITION"],
                    _ => return Err("Unsupported permission.".into()),
                };
                let results: Vec<_> = keys
                    .iter()
                    .map(|key| {
                        shell(
                            device,
                            &["pm", decision, app, &format!("android.permission.{key}")],
                        )
                    })
                    .collect();
                if results.iter().all(Result::is_err) {
                    return Err(results
                        .into_iter()
                        .find_map(|v| v.err())
                        .unwrap_or_default());
                }
            }
        }
        Action::Push { app, alert } if ios => {
            let app = checked_id(app)?;
            let payload = tempfile::Builder::new()
                .suffix(".apns")
                .tempfile()
                .map_err(|e| e.to_string())?;
            serde_json::to_writer(
                payload.as_file(),
                &serde_json::json!({"aps":{"alert":alert}}),
            )
            .map_err(|e| e.to_string())?;
            if let Some(host) = &device.host {
                const PUSH: &str = r#"
directory=$(mktemp -d -t micro-device-notification) || exit
payload="$directory/payload.apns"
trap 'rm -f -- "$payload"; rmdir -- "$directory"' EXIT HUP INT TERM
cat > "$payload" || exit
xcrun simctl push "$1" "$2" "$payload"
"#;
                let input = payload.reopen().map_err(|error| error.to_string())?;
                host.run_with_input(
                    "/bin/sh",
                    &["-c", PUSH, "micro-device-push", &device.id, app],
                    Some(input),
                )?;
            } else {
                sim(
                    device,
                    "push",
                    &[
                        app,
                        payload.path().to_str().ok_or("Invalid push payload path")?,
                    ],
                )?;
            }
        }
        _ => return Err("This action is unavailable on this device.".into()),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::discover;

    #[test]
    fn identifiers_and_location_are_checked_before_device_io() {
        assert!(checked_id("com.android.settings").is_ok());
        assert!(checked_id("-app").is_err());
        assert!(checked_id("org.example app").is_err());
        let device = Device {
            id: "emulator-5554".into(),
            name: "".into(),
            version: "".into(),
            platform: Platform::Android,
            frame_model: crate::device::FrameModel::Generic,
            booted: true,
            host: None,
        };
        assert!(
            perform(&device, &Action::Location("NaN".into(), "0".into()))
                .unwrap_err()
                .contains("latitude")
        );
        assert!(
            perform(&device, &Action::Location("1".into(), "-181".into()))
                .unwrap_err()
                .contains("longitude")
        );
    }

    #[test]
    #[ignore = "requires a disposable AVD named Harness_Device_QA"]
    fn inspector_controls_disposable_android() {
        let serial =
            std::env::var("MICRO_TEST_DEVICE_SERIAL").expect("Set the disposable AVD serial");
        assert!(serial.starts_with("emulator-"));
        assert!(
            output(command("adb", &["-s", &serial, "emu", "avd", "name"]).unwrap())
                .lines()
                .any(|name| name == "Harness_Device_QA")
        );
        let device = discover()
            .0
            .into_iter()
            .find(|d| d.id == serial && d.booted)
            .unwrap();
        perform(&device, &Action::Launch("com.android.settings".into())).unwrap();
        let start = std::time::Instant::now();
        while inspect(&device).unwrap().foreground.as_deref() != Some("com.android.settings") {
            assert!(
                start.elapsed() < std::time::Duration::from_secs(8),
                "Settings did not appear in the foreground"
            );
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        perform(&device, &Action::Configure(Setting::Appearance, "dark")).unwrap();
        perform(&device, &Action::Configure(Setting::TextSize, "Large")).unwrap();
        perform(&device, &Action::Configure(Setting::ReduceMotion, "on")).unwrap();
        let state = inspect(&device).unwrap();
        assert_eq!(state.appearance.as_deref(), Some("dark"));
        assert_eq!(state.text_size.as_deref(), Some("Large"));
        assert_eq!(state.reduce_motion, Some(true));
        perform(&device, &Action::Location("40.4".into(), "-3.7".into())).unwrap();
        perform(&device, &Action::Configure(Setting::ReduceMotion, "off")).unwrap();
        perform(&device, &Action::Configure(Setting::TextSize, "Default")).unwrap();
        perform(&device, &Action::Configure(Setting::Appearance, "light")).unwrap();
    }
}
