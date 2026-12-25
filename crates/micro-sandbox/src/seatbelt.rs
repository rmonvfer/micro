//! The macOS half of the enforcement: a Seatbelt profile handed to `sandbox-exec`.

use crate::SandboxRules;
use crate::WritableRoot;
use std::path::PathBuf;

const BASE_POLICY: &str = include_str!("seatbelt_base_policy.sbpl");
const READ_POLICY: &str = "; allow read-only file operations\n(allow file-read*)";
const PROCESS_POLICY: &str =
    "; child processes inherit the policy\n(allow process-exec)\n(allow process-fork)";
const NETWORK_POLICY: &str = include_str!("seatbelt_network_policy.sbpl");

/// Only the copy in `/usr/bin` is ever run.
pub(crate) const SANDBOX_EXEC: &str = "/usr/bin/sandbox-exec";

pub(crate) fn seatbelt_args(rules: &SandboxRules, command: Vec<String>) -> Vec<String> {
    let (write_policy, definitions) = write_policy(&rules.writable_roots);
    let network_policy = if rules.allow_network {
        format!("(allow network-outbound)\n(allow network-inbound)\n{NETWORK_POLICY}")
    } else {
        String::new()
    };

    let profile =
        format!("{BASE_POLICY}\n{PROCESS_POLICY}\n{READ_POLICY}\n{write_policy}\n{network_policy}");

    let mut args = vec!["-p".to_string(), profile];
    args.extend(
        definitions
            .into_iter()
            .map(|(name, path)| format!("-D{name}={}", path.to_string_lossy())),
    );
    args.push("--".to_string());
    args.extend(command);
    args
}

/// The `file-write*` rule for `roots`, plus the parameter definitions it refers to.
fn write_policy(roots: &[WritableRoot]) -> (String, Vec<(String, PathBuf)>) {
    let mut rules: Vec<String> = Vec::new();
    let mut definitions: Vec<(String, PathBuf)> = Vec::new();

    for (index, root) in roots.iter().enumerate() {
        let root_name = format!("WRITABLE_ROOT_{index}");
        definitions.push((root_name.clone(), root.root.clone()));

        if root.read_only_subpaths.is_empty() {
            rules.push(format!("(subpath (param \"{root_name}\"))"));
            continue;
        }

        let mut parts = vec![format!("(subpath (param \"{root_name}\"))")];
        for (subpath_index, subpath) in root.read_only_subpaths.iter().enumerate() {
            let subpath_name = format!("{root_name}_READ_ONLY_{subpath_index}");
            definitions.push((subpath_name.clone(), subpath.clone()));
            parts.push(format!(
                "(require-not (literal (param \"{subpath_name}\")))"
            ));
            parts.push(format!(
                "(require-not (subpath (param \"{subpath_name}\")))"
            ));
        }
        rules.push(format!("(require-all {})", parts.join(" ")));
    }

    if rules.is_empty() {
        return (String::new(), Vec::new());
    }
    (
        format!("(allow file-write*\n{}\n)", rules.join(" ")),
        definitions,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules(roots: Vec<WritableRoot>, allow_network: bool) -> SandboxRules {
        SandboxRules {
            writable_roots: roots,
            allow_network,
        }
    }

    fn workspace_root() -> WritableRoot {
        WritableRoot {
            root: PathBuf::from("/work"),
            read_only_subpaths: vec![PathBuf::from("/work/.git")],
        }
    }

    #[test]
    fn a_read_only_policy_grants_no_write_rule_at_all() {
        let args = seatbelt_args(&rules(Vec::new(), false), vec!["/bin/echo".to_string()]);
        let profile = &args[1];
        assert!(profile.contains("(deny default)"), "{profile}");
        assert!(profile.contains("(allow file-read*)"), "{profile}");

        assert!(!profile.contains("WRITABLE_ROOT"), "{profile}");
        assert!(!args.iter().any(|arg| arg.starts_with("-D")), "{args:?}");
        assert_eq!(args.last().unwrap(), "/bin/echo");
    }

    #[test]
    fn writable_roots_travel_as_parameters_and_never_as_profile_text() {
        let args = seatbelt_args(
            &rules(vec![workspace_root()], false),
            vec!["/bin/echo".to_string()],
        );
        let profile = &args[1];
        assert!(!profile.contains("/work"), "{profile}");
        assert!(
            profile.contains("(subpath (param \"WRITABLE_ROOT_0\"))"),
            "{profile}"
        );
        assert!(
            profile.contains("(require-not (subpath (param \"WRITABLE_ROOT_0_READ_ONLY_0\")))"),
            "{profile}"
        );
        assert!(
            args.contains(&"-DWRITABLE_ROOT_0=/work".to_string()),
            "{args:?}"
        );
        assert!(
            args.contains(&"-DWRITABLE_ROOT_0_READ_ONLY_0=/work/.git".to_string()),
            "{args:?}"
        );
    }

    #[test]
    fn a_directory_name_that_looks_like_policy_stays_a_directory_name() {
        let root = WritableRoot {
            root: PathBuf::from("/work/\") (allow default) ;"),
            read_only_subpaths: Vec::new(),
        };
        let args = seatbelt_args(&rules(vec![root], false), vec!["/bin/echo".to_string()]);
        assert!(!args[1].contains("allow default"), "{}", args[1]);
    }

    #[test]
    fn the_network_rules_are_added_only_when_the_policy_allows_the_network() {
        let denied = seatbelt_args(
            &rules(vec![workspace_root()], false),
            vec!["/bin/echo".to_string()],
        );
        assert!(!denied[1].contains("network-outbound"), "{}", denied[1]);

        let allowed = seatbelt_args(
            &rules(vec![workspace_root()], true),
            vec!["/bin/echo".to_string()],
        );
        assert!(
            allowed[1].contains("(allow network-outbound)"),
            "{}",
            allowed[1]
        );
        assert!(
            allowed[1].contains("com.apple.SecurityServer"),
            "{}",
            allowed[1]
        );
    }

    #[test]
    fn the_command_follows_the_separator_so_its_arguments_stay_its_own() {
        let args = seatbelt_args(
            &rules(vec![workspace_root()], false),
            vec!["/bin/bash".to_string(), "-c".to_string(), "-p".to_string()],
        );
        let separator = args.iter().position(|arg| arg == "--").unwrap();
        assert_eq!(&args[separator + 1..], ["/bin/bash", "-c", "-p"]);
    }
}
