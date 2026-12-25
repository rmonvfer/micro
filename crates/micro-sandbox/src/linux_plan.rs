//! Platform-independent planning helpers for the Linux Landlock sandbox.

#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use crate::helper::SandboxRules;
use crate::paths;
use crate::WritableRoot;
use std::path::Path;
use std::path::PathBuf;

/// Validate rules that Linux Landlock + seccomp cannot enforce without widening.
pub(crate) fn validate_rules(rules: &SandboxRules) -> Result<(), String> {
    if !rules.allowed_executables.is_empty() {
        return Err(
            "Linux sandbox does not support allowed_executables allowlisting; refusing to widen execution permissions"
                .to_string(),
        );
    }
    Ok(())
}

/// Expand `writable_roots` into Landlock-representable writable paths by carving out any
/// `read_only_subpaths` (Landlock rules are purely additive and cannot express denials).
pub(crate) fn plan_writable_paths(roots: &[WritableRoot]) -> Result<Vec<PathBuf>, String> {
    let mut out = Vec::new();
    for writable_root in roots {
        if !writable_root.root.exists() {
            continue;
        }
        let root = paths::canonicalize_deepest_existing(&writable_root.root);
        let protected: Vec<PathBuf> = writable_root
            .read_only_subpaths
            .iter()
            .map(|subpath| paths::canonicalize_deepest_existing(subpath))
            .filter(|subpath| subpath.starts_with(&root))
            .collect();

        if protected.is_empty() {
            out.push(root);
            continue;
        }
        if protected.iter().any(|subpath| subpath == &root) {
            continue;
        }

        let meta = std::fs::symlink_metadata(&root).map_err(|error| {
            format!(
                "cannot inspect writable root {} to enforce read-only subpaths: {error}",
                root.display()
            )
        })?;
        if !meta.is_dir() {
            return Err(format!(
                "cannot enforce read-only subpaths under non-directory root {}",
                root.display()
            ));
        }

        carve_directory(&root, &protected, &mut out)?;
    }
    out.sort();
    out.dedup();
    Ok(out)
}

fn carve_directory(
    dir: &Path,
    protected: &[PathBuf],
    out: &mut Vec<PathBuf>,
) -> Result<(), String> {
    let entries = std::fs::read_dir(dir).map_err(|error| {
        format!(
            "cannot read {} to enforce read-only subpaths: {error}",
            dir.display()
        )
    })?;

    let mut children: Vec<PathBuf> = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|error| {
            format!(
                "cannot read entry in {} to enforce read-only subpaths: {error}",
                dir.display()
            )
        })?;
        children.push(entry.path());
    }
    children.sort();

    for child in children {
        let meta = std::fs::symlink_metadata(&child).map_err(|error| {
            format!(
                "cannot inspect {} while enforcing read-only subpaths: {error}",
                child.display()
            )
        })?;

        // Never grant Landlock write access through a symlink: opening it follows the link,
        // which could target a protected subpath or escape the writable root.
        if meta.file_type().is_symlink() {
            continue;
        }

        if protected.iter().any(|subpath| child.starts_with(subpath)) {
            continue;
        }

        if protected.iter().any(|subpath| subpath.starts_with(&child)) {
            if meta.is_dir() {
                carve_directory(&child, protected, out)?;
            }
            continue;
        }

        out.push(child);
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("micro-sandbox-linux-plan-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.canonicalize().unwrap()
    }

    #[test]
    fn carves_out_protected_subpaths_and_leaves_siblings_writable() {
        let root = scratch("carve");
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::create_dir_all(root.join(".git/hooks")).unwrap();
        std::fs::write(root.join(".git/config"), "[core]").unwrap();
        std::fs::write(root.join("Cargo.toml"), "[package]").unwrap();

        let planned = plan_writable_paths(&[WritableRoot {
            root: root.clone(),
            read_only_subpaths: vec![root.join(".git"), root.join(".micro")],
        }])
        .unwrap();

        assert!(planned.contains(&root.join("src")), "{planned:?}");
        assert!(planned.contains(&root.join("Cargo.toml")), "{planned:?}");
        assert!(
            !planned.contains(&root),
            "root itself must not be writable when subpaths are protected"
        );
        assert!(
            !planned.iter().any(|p| p.starts_with(root.join(".git"))),
            ".git must stay read-only: {planned:?}"
        );
        assert!(
            !planned.iter().any(|p| p.starts_with(root.join(".micro"))),
            ".micro must stay read-only: {planned:?}"
        );
    }

    #[test]
    fn recurses_into_ancestors_of_nested_protected_subpaths() {
        let root = scratch("nested");
        std::fs::create_dir_all(root.join("home/.micro-data")).unwrap();
        std::fs::write(root.join("home/notes.md"), "hello").unwrap();

        let planned = plan_writable_paths(&[WritableRoot {
            root: root.clone(),
            read_only_subpaths: vec![root.join("home/.micro-data")],
        }])
        .unwrap();

        assert!(planned.contains(&root.join("home/notes.md")), "{planned:?}");
        assert!(!planned.contains(&root.join("home")), "{planned:?}");
        assert!(
            !planned
                .iter()
                .any(|p| p.starts_with(root.join("home/.micro-data"))),
            "{planned:?}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn skips_symlinks_when_carving_so_protected_targets_cannot_be_opened_writable() {
        let root = scratch("symlink");
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::os::unix::fs::symlink(root.join(".git"), root.join("git-link")).unwrap();

        let planned = plan_writable_paths(&[WritableRoot {
            root: root.clone(),
            read_only_subpaths: vec![root.join(".git")],
        }])
        .unwrap();

        assert!(planned.is_empty(), "{planned:?}");
    }

    #[test]
    fn rejects_non_empty_allowed_executables_rather_than_widening() {
        let rules = SandboxRules {
            writable_roots: Vec::new(),
            allow_network: false,
            readable_roots: Some(vec![PathBuf::from("/usr")]),
            allowed_executables: vec![PathBuf::from("/usr/local/bin/bun")],
        };
        let error = validate_rules(&rules).unwrap_err();
        assert!(error.contains("allowed_executables"), "{error}");
    }
}
