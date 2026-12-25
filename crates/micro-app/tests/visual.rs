//! Native snapshots on a Mac with a WindowServer:
//! cargo test -p micro-app --features dev-control --test visual desktop_snapshots -- --ignored
//! Set MICRO_UPDATE_SNAPSHOTS=1 to write baselines for visual review.
#![cfg(all(target_os = "macos", feature = "dev-control"))]

use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use image::{
    imageops::{resize, FilterType},
    RgbImage,
};
use micro_session::SessionStore;
use micro_types::{AssistantMessage, ContentBlock, Message, StopReason};
use serde_json::json;

async fn fixture(dir: &Path, mode: &str, rounds: usize, font_size: u8, density: &str) {
    let project = dir.join("Orchard");
    let config = dir.join("config/harness");
    let sessions = dir.join("sessions");
    // Login shell profiles can print the machine name and user in the terminal.
    let shell = dir.join("test-shell");
    fs::write(&shell, "#!/bin/sh\nexport PS1='$ '\nexec /bin/sh -i\n").unwrap();
    fs::set_permissions(&shell, fs::Permissions::from_mode(0o700)).unwrap();
    fs::create_dir_all(&project).unwrap();
    fs::write(project.join("release.rs"), "fn main() {}\n").unwrap();
    fs::create_dir_all(&config).unwrap();
    fs::create_dir_all(&sessions).unwrap();
    let mut session = SessionStore::new(sessions.clone())
        .create_with_id("visual", &project, "openai/gpt-5.4")
        .await
        .unwrap();
    let title = "Review the release checks";
    for (prompt, answer) in [
        (title, "All three **release checks** passed.\n\n| Check | Result |\n| --- | --- |\n| Formatting | Passed |\n| Tests | Passed |\n| Packaging | Passed |"),
        ("How do I run the tests locally?", "Run the workspace tests from the project root.\n\n```sh\ncargo test --workspace\n```\n\nUse `--lib` to run just the library tests."),
    ].into_iter().cycle().take(rounds * 2) {
        session.append(&Message::user(prompt)).await.unwrap();
        session.append(&Message::Assistant(AssistantMessage {
            content: vec![ContentBlock::text(answer)],
            provider: "openai".into(), model: "gpt-5.4".into(),
            usage: micro_types::Usage { input: 8400, output: 144, ..Default::default() }, charged: None, stop_reason: StopReason::Stop,
            error: None, timestamp: micro_types::now_ms(),
        })).await.unwrap();
    }
    let now = micro_types::now_ms();
    fs::write(
        sessions.join("harness-state.json"),
        json!({
            "recent_projects":[project], "active_thread":"review", "sidebar_open":true,
            "entries":[{"type":"thread","project":project,"state":{
                "key":"review","title":title,"session_id":"visual","created_at":now,
                "updated_at":now,"details_hidden":true,"model":["openai","gpt-5.4"]
            }}]
        })
        .to_string(),
    )
    .unwrap();
    fs::write(config.join("settings.json"), json!({
        "theme":if mode == "dark" { "T3 Code Dark" } else { "T3 Code Light" },"theme_preferences":{"mode":mode,"light":"T3 Code Light","dark":"T3 Code Dark"},
        "shell_integration":false, "live_models":false,"ui_font_size":font_size,"density":density,"panel_animation_duration_ms":0,
        "restore_session":true,"notifications":false,"sidebar_project_folders":false,
        "thread_details_collapsed_sections":["workspace"],"thread_details_items":{"servers":false}
    }).to_string()).unwrap();
}

fn launch(dir: &Path) -> Child {
    Command::new(env!("CARGO_BIN_EXE_micro-app"))
        .current_dir(dir)
        .env("HOME", dir)
        .env("SHELL", dir.join("test-shell"))
        .env_remove("ENV")
        .env_remove("BASH_ENV")
        .env("ZDOTDIR", dir)
        .env("XDG_CONFIG_HOME", dir.join("config"))
        .env("XDG_DATA_HOME", dir.join("data"))
        .env("MICRO_DIR", dir.join("micro"))
        .env("HARNESS_CONTROL_DIR", dir)
        .env("HARNESS_CONTROL_HIDDEN", "1")
        .arg("--session-dir")
        .arg(dir.join("sessions"))
        .stdin(Stdio::null())
        .spawn()
        .unwrap()
}

fn capture(dir: &Path) {
    let mut app = launch(dir);
    let start = Instant::now();
    while !dir.join("out").exists() && start.elapsed() < Duration::from_secs(60) {
        if let Some(status) = app.try_wait().unwrap() {
            panic!("native window exited with {status}");
        }
        thread::sleep(Duration::from_millis(100));
    }
    let _ = app.kill();
    app.wait().unwrap();
    let report = fs::read_to_string(dir.join("out")).expect("timed out waiting for native renders");
    assert!(
        report.ends_with("done") && !report.contains("error "),
        "{report}"
    );
}

fn compare(name: &str, actual: RgbImage) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/screenshots")
        .join(format!("{name}.png"));
    if std::env::var("MICRO_UPDATE_SNAPSHOTS").as_deref() == Ok("1") {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        actual.save(path).unwrap();
        return;
    }
    let expected = image::open(&path).unwrap().to_rgb8();
    assert_eq!(expected.dimensions(), actual.dimensions(), "{name}");
    // Compare local tiles so a missing control can't be hidden by empty canvas.
    for y in (0..actual.height()).step_by(48) {
        for x in (0..actual.width()).step_by(48) {
            let mut changed = 0;
            for dy in y..(y + 48).min(actual.height()) {
                for dx in x..(x + 48).min(actual.width()) {
                    let a = actual.get_pixel(dx, dy);
                    let b = expected.get_pixel(dx, dy);
                    if (0..3).any(|i| a[i].abs_diff(b[i]) > 45) {
                        changed += 1;
                    }
                }
            }
            if changed > 130 {
                let output = std::env::temp_dir().join(format!("micro-{name}-actual.png"));
                actual.save(&output).unwrap();
                panic!(
                    "{name} changed at {x},{y}. Compare {} with {}",
                    output.display(),
                    path.display()
                );
            }
        }
    }
}

#[tokio::test]
#[ignore = "requires a macOS window server"]
async fn desktop_snapshots() {
    for (mode, font_size, density, frames) in [
        (
            "light",
            14,
            "default",
            &[
                ("chat", 1080, 760),
                ("details", 1080, 760),
                ("split", 1080, 760),
                ("focus", 1080, 760),
                ("find", 1080, 760),
                ("diff", 1080, 760),
                ("narrow", 700, 560),
                ("settings", 700, 560),
            ][..],
        ),
        (
            "dark",
            14,
            "default",
            &[
                ("dark", 960, 680),
                ("commands", 960, 680),
                ("palette", 960, 680),
                ("empty", 960, 680),
            ][..],
        ),
        (
            "light",
            14,
            "default",
            &[
                ("files", 1080, 760),
                ("terminal", 1080, 760),
                ("browser", 1080, 760),
                ("browser-settings", 1080, 760),
            ][..],
        ),
        (
            "light",
            12,
            "compact",
            &[("compact", 960, 680), ("compact-header", 580, 560)][..],
        ),
        (
            "dark",
            18,
            "comfortable",
            &[("comfortable", 1080, 760), ("model-picker", 1080, 760)][..],
        ),
        (
            "dark",
            12,
            "compact",
            &[("compact-dark", 960, 680), ("compact-settings", 960, 680)][..],
        ),
        (
            "light",
            18,
            "comfortable",
            &[
                ("comfortable-light", 1080, 760),
                ("comfortable-settings", 1080, 760),
            ][..],
        ),
    ] {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        fixture(dir, mode, 1, font_size, density).await;
        let mut commands = String::from("wait 1200\nmove 1 1\n");
        for &(name, width, height) in frames {
            match name {
                "model-picker" => commands.push_str("key cmd-shift-m\n"),
                "details" => commands.push_str("key cmd-shift-b\ndraw\nmove 890 60\n"),
                "files" => commands.push_str("resize 1080 760\nsurface files\n"),
                "terminal" | "browser" => commands.push_str(&format!("surface {name}\n")),
                "browser-settings" => commands.push_str("key cmd-,\n"),
                "split" => commands.push_str("move 1 1\nkey cmd-shift-b\nkey cmd-shift-\\\n"),
                "focus" => commands.push_str("key cmd-shift-\\\nkey cmd-alt-f\n"),
                "find" => commands.push_str("key cmd-alt-f\nkey cmd-f\ntype checks\n"),
                "diff" => commands.push_str("key escape\nkey cmd-shift-d\n"),
                "narrow" => commands.push_str("key cmd-shift-d\nresize 700 560\n"),
                "settings" | "compact-settings" | "comfortable-settings" => {
                    commands.push_str("key cmd-,\n")
                }
                "commands" => commands.push_str("type /\n"),
                "palette" => commands.push_str("key escape\nkey backspace\nkey cmd-shift-p\n"),
                "empty" => commands.push_str("key escape\nkey cmd-n\n"),
                _ => commands.push_str(&format!("resize {width} {height}\n")),
            }
            commands.push_str(&format!("draw\nwait 300\nshot {name}\n"));
        }
        fs::write(dir.join("cmd"), commands).unwrap();
        capture(dir);
        for &(name, width, height) in frames {
            let frame = image::open(dir.join(format!("{name}.png")))
                .unwrap()
                .to_rgb8();
            let scale = frame.width() / width;
            assert!(
                scale > 0 && (scale * width, scale * height) == frame.dimensions(),
                "{name}: {:?}",
                frame.dimensions()
            );
            compare(name, resize(&frame, width, height, FilterType::Triangle));
        }
    }
}

#[tokio::test]
#[ignore = "native desktop benchmark, run separately with --nocapture"]
async fn long_conversation_profile() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    fixture(dir, "light", 500, 14, "default").await;
    let path = dir.join("sessions/harness-state.json");
    let mut state: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let mut second = state["entries"][0].clone();
    second["state"]["key"] = json!("notes");
    second["state"]["title"] = json!("Notes");
    second["state"]["session_id"] = json!(null);
    state["entries"].as_array_mut().unwrap().push(second);
    fs::write(path, state.to_string()).unwrap();
    fs::write(
        dir.join("cmd"),
        format!(
            "profile-frame 2000\n{}wait 8000\nprofile-input scroll\nprofile-input type\nprofile-input redraw\n",
            "profile-switch\n".repeat(10)
        ),
    )
    .unwrap();
    let start = Instant::now();
    let mut app = launch(dir);
    let sample = || {
        let output = Command::new("ps")
            .args(["-p", &app.id().to_string(), "-o", "time=,rss="])
            .output()
            .unwrap();
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    };
    let mut measured = false;
    while !dir.join("out").exists() && start.elapsed() < Duration::from_secs(55) {
        if !measured && dir.join("frame-ready").exists() {
            measured = true;
            println!("Process start through first controlled draw with 2000 entries (includes control polling): {:?}",start.elapsed());
            thread::sleep(Duration::from_secs(4));
            println!("Idle start (CPU time, KiB RSS): {}", sample());
            thread::sleep(Duration::from_secs(5));
            println!("Idle after 5 s: {}", sample());
        }
        thread::sleep(Duration::from_millis(10));
    }
    let _ = app.kill();
    app.wait().unwrap();
    let report = fs::read_to_string(dir.join("out")).unwrap();
    println!("{report}");
    assert!(
        measured
            && !report.contains("error ")
            && report.matches("2000 cached entries").count() == 5
    );
}

#[tokio::test]
#[ignore = "requires a macOS window server"]
async fn titlebar_glass_tracks_transcript_and_clears_on_new_chat() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    fixture(dir, "light", 4, 14, "default").await;
    fs::write(
        dir.join("cmd"),
        "wait 1200\nresize 1080 760\ndraw\nscroll 630 300 10000\nwait 250\nshot top\n\
         scroll 630 300 -63\nwait 250\nshot scrolled\nkey cmd-n\nwait 350\nshot draft\n",
    )
    .unwrap();
    capture(dir);
    let frame = |name| {
        image::open(dir.join(format!("{name}.png")))
            .unwrap()
            .to_rgb8()
    };
    let top = frame("top");
    let scrolled = frame("scrolled");
    let draft = frame("draft");
    let scale = top.width() / 1080;
    // The first user message is right aligned, clear of the title and controls.
    let strip = |frame: &RgbImage, y, height| {
        image::imageops::crop_imm(frame, 780 * scale, y * scale, 110 * scale, height * scale)
            .to_image()
    };
    assert!(
        strip(&top, 0, 33) != strip(&scrolled, 0, 33),
        "scrolling should show blurred message text"
    );
    assert!(
        strip(&top, 33, 1) == strip(&scrolled, 33, 1),
        "divider moved"
    );
    assert!(
        strip(&top, 0, 34) == strip(&draft, 0, 34),
        "stale backdrop on empty chat"
    );
}
