//! Finding extensions on disk.

use serde::Deserialize;
use std::path::Path;
use std::path::PathBuf;

/// The directory a project keeps its own extensions in.
pub const PROJECT_DIR: &str = ".micro/extensions";

/// What a `package.json` says about the extensions it carries.
#[derive(Debug, Clone, Default, Deserialize)]
struct Manifest {
    #[serde(default)]
    micro: Option<ManifestSection>,
    #[serde(default)]
    pi: Option<ManifestSection>,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct ManifestSection {
    #[serde(default, deserialize_with = "one_or_many")]
    extensions: Option<Vec<String>>,
    /// Entry points loaded only by the terminal interface.
    #[serde(default, deserialize_with = "one_or_many")]
    tui: Option<Vec<String>>,
    /// Entry points loaded only by the desktop app.
    #[serde(default, deserialize_with = "one_or_many")]
    gui: Option<Vec<String>>,
    skills: Option<Vec<String>>,
    prompts: Option<Vec<String>>,
    themes: Option<Vec<String>>,
}

fn one_or_many<'de, D>(deserializer: D) -> Result<Option<Vec<String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum OneOrMany {
        One(String),
        Many(Vec<String>),
    }
    Ok(
        Option::<OneOrMany>::deserialize(deserializer)?.map(|v| match v {
            OneOrMany::One(s) => vec![s],
            OneOrMany::Many(v) => v,
        }),
    )
}

#[derive(Default)]
pub struct PackageResources {
    pub skills: Vec<PathBuf>,
    pub prompts: Vec<PathBuf>,
    pub themes: Vec<PathBuf>,
}

pub fn package_resources(directory: &Path) -> PackageResources {
    let Some((root, manifest)) = package_manifest(directory) else {
        return PackageResources::default();
    };
    PackageResources {
        skills: select_files(
            &root,
            manifest
                .skills
                .as_deref()
                .unwrap_or(&["skills".to_string()]),
            |path| path.file_name().is_some_and(|name| name == "SKILL.md"),
        ),
        prompts: select_files(
            &root,
            manifest
                .prompts
                .as_deref()
                .unwrap_or(&["prompts".to_string()]),
            |path| path.extension().is_some_and(|extension| extension == "md"),
        ),
        themes: select_files(
            &root,
            manifest
                .themes
                .as_deref()
                .unwrap_or(&["themes".to_string()]),
            |path| {
                path.extension()
                    .is_some_and(|extension| extension == "json")
            },
        ),
    }
}

fn package_manifest(directory: &Path) -> Option<(PathBuf, ManifestSection)> {
    let root = directory.canonicalize().ok()?;
    let raw = std::fs::read_to_string(root.join("package.json")).ok()?;
    let manifest: Manifest = serde_json::from_str(&raw).ok()?;
    Some((root, manifest.micro.or(manifest.pi).unwrap_or_default()))
}

fn select_files(
    root: &Path,
    patterns: &[impl AsRef<str>],
    accepts: impl Fn(&Path) -> bool,
) -> Vec<PathBuf> {
    let patterns: Vec<_> = patterns
        .iter()
        .filter_map(|raw| {
            let raw = raw.as_ref();
            let (include, pattern) = match raw.strip_prefix('!') {
                Some(pattern) => (false, pattern),
                None => (true, raw),
            };
            let pattern = pattern
                .strip_prefix("./")
                .unwrap_or(pattern)
                .trim_end_matches('/');
            let relative = Path::new(pattern);
            if pattern.is_empty()
                || relative
                    .components()
                    .any(|part| !matches!(part, std::path::Component::Normal(_)))
            {
                return None;
            }
            let glob = globset::GlobBuilder::new(pattern)
                .literal_separator(true)
                .build()
                .ok()?
                .compile_matcher();
            Some((include, relative, glob))
        })
        .collect();
    if !patterns.iter().any(|(include, _, _)| *include) {
        return Vec::new();
    }

    let mut found = Vec::new();
    let mut directories = vec![root.to_path_buf()];
    while let Some(directory) = directories.pop() {
        let Ok(entries) = std::fs::read_dir(directory) else {
            continue;
        };
        for entry in entries.flatten() {
            if matches!(entry.file_name().to_str(), Some("node_modules" | ".git")) {
                continue;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if kind.is_dir() {
                directories.push(path);
            } else if kind.is_file() && accepts(&path) {
                let relative = path
                    .strip_prefix(root)
                    .expect("package file is inside its root");
                let mut selected = false;
                for (include, prefix, matcher) in &patterns {
                    if relative.starts_with(prefix) || matcher.is_match(relative) {
                        selected = *include;
                    }
                }
                if selected {
                    found.push(path);
                }
            }
        }
    }
    found.sort();
    found
}

/// The interface-specific entry point list a run mode loads, when it has one.
///
/// `gui` (and its older name `harness`) loads a manifest's `gui` entries and `tui` loads its `tui`
/// entries. Print and RPC runs have no interface, so they load only the shared `extensions`.
pub fn surface_of(mode: &str) -> Option<&'static str> {
    match mode {
        "gui" | "harness" => Some("gui"),
        "tui" => Some("tui"),
        _ => None,
    }
}

/// The entry points a package lists for one interface, beyond its shared `extensions`.
fn surface_entries(directory: &Path, surface: &str) -> Vec<PathBuf> {
    let Some((root, manifest)) = package_manifest(directory) else {
        return Vec::new();
    };
    let patterns = match surface {
        "gui" => manifest.gui,
        "tui" => manifest.tui,
        _ => None,
    };
    select_files(&root, &patterns.unwrap_or_default(), is_extension_file)
}

/// A package's shared entry points followed by the ones for `surface`.
///
/// A package that lists only entries for another interface has nothing to load here, and says so
/// with an empty list rather than `None`, so callers do not go looking for loose files in it.
fn entries_for(directory: &Path, surface: Option<&str>) -> Option<Vec<PathBuf>> {
    let extra = surface
        .map(|surface| surface_entries(directory, surface))
        .unwrap_or_default();
    let listed_surface = package_manifest(directory)
        .map(|(_, manifest)| manifest.gui.is_some() || manifest.tui.is_some())
        .unwrap_or(false);
    let shared = entries_of(directory);
    match (shared, extra.is_empty(), listed_surface) {
        (Some(mut shared), _, _) => {
            shared.extend(extra);
            Some(shared)
        }
        (None, false, _) => Some(extra),
        (None, true, true) => Some(Vec::new()),
        (None, true, false) => None,
    }
}

/// Every extension to load, in the order they should be loaded.
pub fn discover(
    workspace: &Path,
    home: &Path,
    configured: &[String],
    trusted: bool,
) -> Vec<PathBuf> {
    discover_for(workspace, home, configured, trusted, "print")
}

/// Every extension to load for a run `mode`, in the order they should be loaded.
pub fn discover_for(
    workspace: &Path,
    home: &Path,
    configured: &[String],
    trusted: bool,
    mode: &str,
) -> Vec<PathBuf> {
    let surface = surface_of(mode);
    let mut found = Vec::new();
    let mut seen = std::collections::BTreeSet::new();

    let mut add = |paths: Vec<PathBuf>, found: &mut Vec<PathBuf>| {
        for path in paths {
            let resolved = path.canonicalize().unwrap_or(path);
            if seen.insert(resolved.clone()) {
                found.push(resolved);
            }
        }
    };

    if trusted {
        add(
            in_directory_for(&workspace.join(PROJECT_DIR), surface),
            &mut found,
        );
    }
    add(
        in_directory_for(&home.join("extensions"), surface),
        &mut found,
    );

    add(
        configured_entries_for(workspace, configured, mode),
        &mut found,
    );
    found
}

pub fn configured_entries(workspace: &Path, configured: &[String]) -> Vec<PathBuf> {
    configured_entries_for(workspace, configured, "print")
}

/// The configured extensions for a run `mode`.
pub fn configured_entries_for(workspace: &Path, configured: &[String], mode: &str) -> Vec<PathBuf> {
    let surface = surface_of(mode);
    configured
        .iter()
        .flat_map(|path| {
            let path = expand(path, workspace);
            if path.is_dir() {
                entries_for(&path, surface).unwrap_or_else(|| in_directory_for(&path, surface))
            } else {
                vec![path]
            }
        })
        .collect()
}

/// The extensions in one directory, by the rules this module describes.
pub fn in_directory(directory: &Path) -> Vec<PathBuf> {
    in_directory_for(directory, None)
}

/// The extensions in one directory that suit `surface`, when it names one.
fn in_directory_for(directory: &Path, surface: Option<&str>) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return Vec::new();
    };

    let mut names: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .collect();
    names.sort();

    let mut found = Vec::new();
    for path in names {
        if path.is_file() && is_extension_file(&path) {
            found.push(path);
            continue;
        }
        if path.is_dir() {
            if let Some(entries) = entries_for(&path, surface) {
                found.extend(entries);
            }
        }
    }
    found
}

/// Whether a file is one an extension can be written in.
fn is_extension_file(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|extension| extension.to_str()),
        Some("ts") | Some("tsx") | Some("js")
    )
}

/// What a directory offers as its entry points, or nothing when it offers none.
pub fn package_name(directory: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(directory.join("package.json")).ok()?;
    let manifest: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let name = manifest.get("name")?.as_str()?;
    match name.is_empty() {
        true => None,
        false => Some(name.to_string()),
    }
}

pub fn entries_of(directory: &Path) -> Option<Vec<PathBuf>> {
    if let Some((root, manifest)) = package_manifest(directory) {
        if let Some(patterns) = manifest.extensions {
            return Some(select_files(&root, &patterns, is_extension_file));
        }
        let found = in_directory(&root.join("extensions"));
        if !found.is_empty() {
            return Some(found);
        }
    }

    for name in ["index.ts", "index.tsx", "index.js"] {
        let candidate = directory.join(name);
        if candidate.exists() {
            return Some(vec![candidate]);
        }
    }
    None
}

/// A configured path, with `~` and a relative path resolved the way a shell would.
fn expand(path: &str, workspace: &Path) -> PathBuf {
    let trimmed = path.trim();
    if let Some(rest) = trimmed.strip_prefix("~/") {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home).join(rest);
        }
    }
    let path = PathBuf::from(trimmed);
    match path.is_absolute() {
        true => path,
        false => workspace.join(path),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn scratch(label: &str) -> PathBuf {
        static COUNTER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let path = std::env::temp_dir().join(format!(
            "micro-extensions-{label}-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).unwrap();
        path
    }

    fn write(path: &Path, contents: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, contents).unwrap();
    }

    #[test]
    fn package_globs_load_skills_and_prompts_without_enabling_excluded_files() {
        let root = scratch("package-resources");
        write(
            &root.join("package.json"),
            r#"{"pi":{
            "extensions": [],
            "skills": ["skills/**/SKILL.md", "!skills/private/**"],
            "prompts": ["prompts/**/*.md"]
        }}"#,
        );
        write(&root.join("index.ts"), "");
        write(&root.join("skills/public/SKILL.md"), "");
        write(&root.join("skills/private/SKILL.md"), "");
        write(&root.join("prompts/nested/hello.md"), "");
        let package = package_resources(&root);
        assert!(entries_of(&root).unwrap().is_empty());
        assert_eq!(package.skills.len(), 1);
        assert!(package.skills[0].ends_with("skills/public/SKILL.md"));
        assert_eq!(package.prompts.len(), 1);
        assert!(package.prompts[0].ends_with("prompts/nested/hello.md"));
    }

    #[test]
    fn a_loose_tsx_file_is_an_extension() {
        let root = scratch("loose-tsx");
        write(&root.join("view.tsx"), "export default () => {}");
        write(&root.join("notes.md"), "not an extension");

        let found = in_directory(&root);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].ends_with("view.tsx"));
    }

    #[test]
    fn a_loose_file_is_an_extension() {
        let root = scratch("loose");
        write(&root.join("hello.ts"), "export default () => {}");
        write(&root.join("also.js"), "export default () => {}");
        write(&root.join("notes.md"), "not an extension");

        let found = in_directory(&root);
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found.iter().all(|path| is_extension_file(path)));
    }

    #[test]
    fn a_directory_with_an_index_is_one_extension() {
        let root = scratch("index");
        write(&root.join("thing/index.ts"), "export default () => {}");
        write(&root.join("thing/helper.ts"), "export const x = 1");

        let found = in_directory(&root);
        assert_eq!(found.len(), 1, "the helper is not loaded: {found:?}");
        assert!(found[0].ends_with("index.ts"));
    }

    /// A package declaring its entries under `pi` still loads.
    #[test]
    fn a_package_written_for_pi_still_loads() {
        let root = scratch("pi-manifest");
        write(
            &root.join("adapter/package.json"),
            r#"{ "name": "pi-mcp-adapter", "pi": { "extensions": ["index.ts"] } }"#,
        );
        write(&root.join("adapter/index.ts"), "export default () => {}");
        assert_eq!(in_directory(&root).len(), 1);
    }

    /// A manifest is the only way to load something other than an index.
    #[test]
    fn a_manifest_says_what_a_package_loads() {
        let root = scratch("manifest");
        write(
            &root.join("thing/package.json"),
            r#"{ "name": "thing", "micro": { "extensions": ["main.ts", "second.ts", "missing.ts"] } }"#,
        );
        write(&root.join("thing/main.ts"), "export default () => {}");
        write(&root.join("thing/second.ts"), "export default () => {}");
        write(&root.join("thing/index.ts"), "export default () => {}");

        let found = in_directory(&root);
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found[0].ends_with("main.ts"));
        assert!(found[1].ends_with("second.ts"));
    }

    #[test]
    fn a_manifest_naming_nothing_falls_back_to_the_index() {
        let root = scratch("empty-manifest");
        write(&root.join("thing/package.json"), r#"{ "name": "thing" }"#);
        write(&root.join("thing/index.ts"), "export default () => {}");

        let found = in_directory(&root);
        assert_eq!(found.len(), 1);
        assert!(found[0].ends_with("index.ts"));
    }

    fn surface_package(root: &Path) {
        write(
            &root.join("both/package.json"),
            r#"{ "name": "both", "micro": {
                "extensions": ["shared.ts"], "tui": ["tui.ts"], "gui": ["gui.tsx.ts"] } }"#,
        );
        for file in ["shared.ts", "tui.ts", "gui.tsx.ts"] {
            write(&root.join("both").join(file), "export default () => {}");
        }
    }

    fn names(found: &[PathBuf]) -> Vec<String> {
        found
            .iter()
            .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn a_package_loads_the_entries_for_the_interface_that_runs_it() {
        let root = scratch("surfaces");
        surface_package(&root);

        assert_eq!(
            names(&in_directory_for(&root, surface_of("gui"))),
            ["shared.ts", "gui.tsx.ts"]
        );
        assert_eq!(
            names(&in_directory_for(&root, surface_of("harness"))),
            ["shared.ts", "gui.tsx.ts"]
        );
        assert_eq!(
            names(&in_directory_for(&root, surface_of("tui"))),
            ["shared.ts", "tui.ts"]
        );
        assert_eq!(
            names(&in_directory_for(&root, surface_of("print"))),
            ["shared.ts"]
        );
        assert_eq!(names(&in_directory(&root)), ["shared.ts"]);
    }

    #[test]
    fn a_package_for_one_interface_loads_nothing_in_the_other() {
        let root = scratch("surface-only");
        write(
            &root.join("panel/package.json"),
            r#"{ "name": "panel", "micro": { "gui": ["panel.ts"] } }"#,
        );
        write(&root.join("panel/panel.ts"), "export default () => {}");
        write(&root.join("panel/index.ts"), "export default () => {}");

        assert_eq!(
            names(&in_directory_for(&root, surface_of("gui"))),
            ["index.ts", "panel.ts"]
        );

        let only = scratch("surface-only-no-index");
        write(
            &only.join("panel/package.json"),
            r#"{ "name": "panel", "micro": { "gui": ["panel.ts"] } }"#,
        );
        write(&only.join("panel/panel.ts"), "export default () => {}");
        assert_eq!(
            names(&in_directory_for(&only, surface_of("gui"))),
            ["panel.ts"]
        );
        assert!(in_directory_for(&only, surface_of("tui")).is_empty());
        assert!(in_directory(&only).is_empty());
    }

    #[test]
    fn discovery_for_a_mode_reaches_packages_in_the_user_directory() {
        let root = scratch("surface-discover");
        let home = root.join("home");
        surface_package(&home.join("extensions"));
        let workspace = root.join("workspace");
        fs::create_dir_all(&workspace).unwrap();

        let gui = discover_for(&workspace, &home, &[], true, "gui");
        assert_eq!(names(&gui), ["shared.ts", "gui.tsx.ts"]);
        let tui = discover_for(&workspace, &home, &[], true, "tui");
        assert_eq!(names(&tui), ["shared.ts", "tui.ts"]);
        assert_eq!(
            names(&discover(&workspace, &home, &[], true)),
            ["shared.ts"]
        );
    }

    #[test]
    fn nothing_deeper_than_one_level_is_taken() {
        let root = scratch("deep");
        write(&root.join("outer/inner/deep.ts"), "export default () => {}");
        assert!(in_directory(&root).is_empty());
    }

    /// The project's own extensions come before the user's, and a path found twice is loaded once.
    #[test]
    fn the_project_comes_before_the_user_and_nothing_loads_twice() {
        let root = scratch("order");
        let workspace = root.join("workspace");
        let home = root.join("home");
        write(
            &workspace.join(PROJECT_DIR).join("local.ts"),
            "export default () => {}",
        );
        write(
            &home.join("extensions/global.ts"),
            "export default () => {}",
        );

        let found = discover(&workspace, &home, &[], true);
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found[0].ends_with("local.ts"));
        assert!(found[1].ends_with("global.ts"));

        let configured = vec![found[0].display().to_string()];
        assert_eq!(discover(&workspace, &home, &configured, true).len(), 2);
    }

    #[test]
    fn a_configured_file_is_taken_as_it_is_written() {
        let root = scratch("configured");
        let workspace = root.join("workspace");
        fs::create_dir_all(&workspace).unwrap();
        write(&root.join("elsewhere/thing.ts"), "export default () => {}");

        let found = discover(
            &workspace,
            &root.join("home"),
            &[root.join("elsewhere/thing.ts").display().to_string()],
            true,
        );
        assert_eq!(found.len(), 1);
        assert!(found[0].ends_with("thing.ts"));
    }

    #[test]
    fn a_configured_directory_is_searched_the_same_way() {
        let root = scratch("configured-dir");
        let workspace = root.join("workspace");
        fs::create_dir_all(&workspace).unwrap();
        write(&root.join("bundle/one.ts"), "export default () => {}");
        write(&root.join("bundle/two.ts"), "export default () => {}");

        let found = discover(
            &workspace,
            &root.join("home"),
            &[root.join("bundle").display().to_string()],
            true,
        );
        assert_eq!(found.len(), 2, "{found:?}");
    }

    #[test]
    fn a_directory_that_is_not_there_finds_nothing() {
        assert!(in_directory(Path::new("/nowhere-at-all")).is_empty());
        assert!(discover(
            Path::new("/nowhere-at-all"),
            Path::new("/nor-here"),
            &[],
            true
        )
        .is_empty());
    }
}
