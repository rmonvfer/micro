use std::{
    env, io,
    path::{Path, PathBuf},
    process::Command,
};

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=build.rs");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return Ok(());
    }

    let output_dir = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo provides OUT_DIR"));
    let arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    let arch = match arch.as_str() {
        "aarch64" => "arm64",
        "x86_64" => "x86_64",
        _ => return Err(io::Error::other("Unsupported macOS architecture")),
    };

    let source = "src/device/android_stream.c";
    println!("cargo:rerun-if-changed={source}");
    let object = output_dir.join("android_stream.o");
    let status = Command::new("xcrun")
        .args([
            "--sdk",
            "macosx",
            "clang",
            "-O2",
            "-mmacosx-version-min=13.0",
            "-arch",
            arch,
            "-c",
            source,
            "-o",
        ])
        .arg(&object)
        .status()?;
    if !status.success() {
        return Err(io::Error::other(format!("Could not compile {source}")));
    }
    let status = Command::new("xcrun")
        .args(["libtool", "-static", "-o"])
        .arg(output_dir.join("libmicro_device.a"))
        .arg(&object)
        .status()?;
    if !status.success() {
        return Err(io::Error::other("Could not link native device support"));
    }
    println!("cargo:rustc-link-search=native={}", output_dir.display());
    println!("cargo:rustc-link-lib=static=micro_device");
    for framework in [
        "CoreFoundation",
        "VideoToolbox",
        "CoreMedia",
        "CoreVideo",
        "CoreGraphics",
        "ImageIO",
    ] {
        println!("cargo:rustc-link-lib=framework={framework}");
    }

    println!("cargo:rerun-if-changed=src/device/ios_native_ax.h");
    println!("cargo:rerun-if-changed=src/device/ios_native_hinge.h");
    let source = "src/device/ios_native.m";
    println!("cargo:rerun-if-changed={source}");
    let mut simulator = Command::new("xcrun");
    simulator.args([
        "--sdk",
        "macosx",
        "clang",
        "-O2",
        "-fobjc-arc",
        "-mmacosx-version-min=13.0",
        "-arch",
        arch,
        source,
        "-o",
    ]);
    simulator.arg(output_dir.join("simulator-native"));
    for framework in [
        "Foundation",
        "CoreImage",
        "IOSurface",
        "ImageIO",
        "CoreGraphics",
        "AppKit",
    ] {
        simulator.args(["-framework", framework]);
    }
    if !simulator.status()?.success() {
        return Err(io::Error::other(
            "Could not compile the native iOS Simulator helper",
        ));
    }

    build_simulator_accessibility(&output_dir, arch)
}

fn build_simulator_accessibility(output_dir: &Path, arch: &str) -> io::Result<()> {
    let source = "assets/app/device-tools/sim-ax-settings.m";
    println!("cargo:rustc-check-cfg=cfg(has_simulator_accessibility)");
    println!("cargo:rerun-if-changed={source}");
    println!("cargo:rerun-if-env-changed=DEVELOPER_DIR");
    println!("cargo:rerun-if-env-changed=SDKROOT");

    let sdk = Command::new("xcrun")
        .args(["--sdk", "iphonesimulator", "--show-sdk-path"])
        .output()?;
    let output = output_dir.join("simulator-accessibility");
    if !sdk.status.success() {
        // Keep CLT-only builds usable without the optional Simulator SDK.
        return Ok(());
    }

    let status = Command::new("xcrun")
        .args([
            "--sdk",
            "iphonesimulator",
            "clang",
            "-target",
            &format!("{arch}-apple-ios15.0-simulator"),
            "-framework",
            "CoreFoundation",
            "-O2",
            source,
            "-o",
        ])
        .arg(&output)
        .status()?;
    if !status.success() {
        return Err(io::Error::other(
            "Could not compile the guest iOS Simulator accessibility helper",
        ));
    }
    println!("cargo:rustc-cfg=has_simulator_accessibility");
    Ok(())
}
