use std::{
    env, fs,
    io::{self, Write},
    path::PathBuf,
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

    println!("cargo:rerun-if-changed=src/device_bezel/body.h");
    let mut objects = Vec::new();
    for source in [
        "src/device_bezel/native.m",
        "src/device_bezel/body.m",
        "src/edit_menu.m",
    ] {
        println!("cargo:rerun-if-changed={source}");
        let path = std::path::Path::new(source);
        let object = output_dir
            .join(path.file_name().unwrap())
            .with_extension("o");
        let status = Command::new("xcrun")
            .args([
                "--sdk",
                "macosx",
                "clang",
                "-O2",
                "-mmacosx-version-min=13.0",
                "-arch",
                arch,
                "-fobjc-arc",
                "-fmodules",
                "-c",
                source,
                "-o",
            ])
            .arg(&object)
            .status()?;
        if !status.success() {
            return Err(io::Error::other(format!("Could not compile {source}")));
        }
        objects.push(object);
    }
    let status = Command::new("xcrun")
        .args(["libtool", "-static", "-o"])
        .arg(output_dir.join("libmicro_bezel.a"))
        .args(objects)
        .status()?;
    if !status.success() {
        return Err(io::Error::other("Could not link native device bezel"));
    }
    println!("cargo:rustc-link-search=native={}", output_dir.display());
    println!("cargo:rustc-link-lib=static=micro_bezel");
    for framework in ["SceneKit", "Metal", "AppKit", "CoreGraphics"] {
        println!("cargo:rustc-link-lib=framework={framework}");
    }

    let mut paths = Vec::new();
    for family in ["icons", "providers", "file-icons"] {
        let directory = PathBuf::from("assets/app").join(family);
        println!("cargo:rerun-if-changed={}", directory.display());
        for entry in fs::read_dir(directory)? {
            let path = entry?.path();
            let name = path
                .file_name()
                .and_then(|s| s.to_str())
                .ok_or_else(|| io::Error::other("Asset filename must be UTF-8"))?;
            let image = matches!(
                path.extension().and_then(|ext| ext.to_str()),
                Some("svg" | "png")
            );
            let attribution = name.starts_with("LICENSE") || name.starts_with("NOTICE");
            if image || attribution {
                paths.push(format!("{family}/{name}"));
            }
        }
    }
    paths.sort_unstable();
    let output = output_dir.join("micro_assets.rs");
    let mut out = io::BufWriter::new(fs::File::create(output)?);
    writeln!(out, "&[")?;
    for path in paths {
        writeln!(
            out,
            "({path:?}, include_bytes!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/assets/app/\", {path:?}))),"
        )?;
    }
    writeln!(out, "]")?;
    out.flush()
}
