use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    process::Command,
    sync::Mutex,
};

use anyhow::{bail, Context, Result};
use git2::{DiffOptions, Repository, StatusOptions};
use serde::Deserialize;

#[derive(Clone, Debug)]
pub(super) struct Checkout {
    pub root: PathBuf,
    pub branch: Option<String>,
    pub commit: Option<String>,
    pub changed: usize,
    pub additions: usize,
    pub deletions: usize,
    pub submodules: Vec<(String, PathBuf)>,
}

impl Checkout {
    pub fn read(cwd: &Path) -> Option<Self> {
        let repo = Repository::discover(cwd).ok()?;
        let root = repo.workdir()?.to_path_buf();
        let head = repo.head().ok();
        let branch = head
            .as_ref()
            .filter(|h| h.is_branch())
            .and_then(|h| h.shorthand().ok())
            .map(str::to_owned)
            .or_else(|| {
                let head = repo.find_reference("HEAD").ok()?;
                head.symbolic_target()
                    .ok()??
                    .strip_prefix("refs/heads/")
                    .map(str::to_owned)
            });
        let commit = head
            .as_ref()
            .and_then(|h| h.target())
            .map(|oid| oid.to_string());
        let tree = head.and_then(|h| h.peel_to_tree().ok());
        let mut options = StatusOptions::new();
        options.include_untracked(true).recurse_untracked_dirs(true);
        let changed = repo.statuses(Some(&mut options)).ok()?.len();
        let mut diff_options = DiffOptions::new();
        diff_options
            .include_untracked(true)
            .recurse_untracked_dirs(true)
            .show_untracked_content(true);
        let stats = repo
            .diff_tree_to_workdir_with_index(tree.as_ref(), Some(&mut diff_options))
            .ok()?
            .stats()
            .ok()?;
        let submodules = repo
            .submodules()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|sub| Some((sub.name().ok()?.to_owned(), root.join(sub.path()))))
            .collect();
        Some(Self {
            root,
            branch,
            commit,
            changed,
            additions: stats.insertions(),
            deletions: stats.deletions(),
            submodules,
        })
    }
}

#[derive(Clone, Deserialize, Debug, PartialEq, Eq)]
pub(super) struct ProjectScript {
    pub name: String,
    pub command: String,
}

fn project_file(cwd: &Path) -> Result<serde_json::Value> {
    let path = cwd.join("t3.json");
    let file = match File::open(&path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(serde_json::json!({}))
        }
        Err(error) => return Err(error.into()),
    };
    if file.metadata()?.len() > 2 * 1024 * 1024 {
        bail!("{} exceeds the 2 MiB limit", path.display());
    }
    serde_json::from_reader(file).with_context(|| format!("Cannot read {}", path.display()))
}

pub(super) fn project_scripts(cwd: &Path) -> Result<Vec<ProjectScript>> {
    let document = project_file(cwd)?;
    let Some(value) = document.get("scripts") else {
        return Ok(Vec::new());
    };
    let scripts: Vec<ProjectScript> =
        serde_json::from_value(value.clone()).context("Invalid project scripts in t3.json")?;
    Ok(scripts
        .into_iter()
        .filter(|s| !s.name.trim().is_empty() && !s.command.trim().is_empty())
        .collect())
}

pub(super) fn add_script(cwd: &Path, name: &str, command: &str) -> Result<()> {
    let name = name.trim();
    let command = command.trim();
    if name.is_empty() || command.is_empty() {
        bail!("Enter a name and a command.");
    }
    static WRITER: Mutex<()> = Mutex::new(());
    let _guard = WRITER
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut document = project_file(cwd)?;
    let object = document
        .as_object_mut()
        .context("t3.json must contain a JSON object")?;
    let scripts = object
        .entry("scripts")
        .or_insert_with(|| serde_json::json!([]))
        .as_array_mut()
        .context("scripts must be a list")?;
    if scripts.len() >= 50 {
        bail!("t3.json supports up to 50 project scripts.");
    }
    if scripts
        .iter()
        .any(|entry| entry["name"].as_str() == Some(name))
    {
        bail!("A script named {name} already exists.");
    }
    scripts.push(serde_json::json!({"name":name,"command":command}));
    let target = cwd.join("t3.json");
    let mut temp = tempfile::NamedTempFile::new_in(cwd)?;
    if let Ok(metadata) = fs::metadata(&target) {
        temp.as_file().set_permissions(metadata.permissions())?;
    }
    serde_json::to_writer_pretty(&mut temp, &document)?;
    temp.write_all(b"\n")?;
    temp.as_file().sync_all()?;
    temp.persist(&target)?;
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct LocalServer {
    pub port: u16,
    pub process: String,
}

pub(super) fn local_servers(cwd: &Path) -> Vec<LocalServer> {
    let Ok(root) = cwd.canonicalize() else {
        return Vec::new();
    };
    let Ok(listeners) = Command::new("lsof")
        .args(["-nP", "-a", "-iTCP", "-sTCP:LISTEN", "-Fpcn"])
        .output()
    else {
        return Vec::new();
    };
    let processes = listening_processes(&String::from_utf8_lossy(&listeners.stdout));
    if processes.is_empty() {
        return Vec::new();
    }
    let pids = processes
        .keys()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(",");
    let Ok(dirs) = Command::new("lsof")
        .args(["-nP", "-a", "-p", &pids, "-d", "cwd", "-Fpn"])
        .output()
    else {
        return Vec::new();
    };
    project_listeners(&root, &processes, &String::from_utf8_lossy(&dirs.stdout))
}

fn listening_processes(listeners: &str) -> BTreeMap<u32, (String, Vec<u16>)> {
    let mut processes = BTreeMap::<u32, (String, Vec<u16>)>::new();
    let mut current = None;
    for line in listeners.lines() {
        if let Some(pid) = line.strip_prefix('p') {
            current = pid.parse::<u32>().ok();
        } else if let Some(pid) = current {
            let item = processes.entry(pid).or_default();
            if let Some(name) = line.strip_prefix('c') {
                item.0 = name.to_owned();
            }
            if let Some(port) = line
                .strip_prefix('n')
                .and_then(|n| n.rsplit_once(':'))
                .and_then(|(_, p)| p.parse().ok())
            {
                item.1.push(port);
            }
        }
    }
    processes
}

fn project_listeners(
    root: &Path,
    processes: &BTreeMap<u32, (String, Vec<u16>)>,
    dirs: &str,
) -> Vec<LocalServer> {
    let mut current = None;
    let mut servers = BTreeMap::new();
    for line in dirs.lines() {
        if let Some(pid) = line.strip_prefix('p') {
            current = pid.parse::<u32>().ok();
        } else if let Some(dir) = line.strip_prefix('n')
            && Path::new(dir).starts_with(root)
            && let Some((name, ports)) = current.and_then(|pid| processes.get(&pid))
        {
            for port in ports {
                servers.insert(*port, name.clone());
            }
        }
    }
    servers
        .into_iter()
        .map(|(port, process)| LocalServer { port, process })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Capacity {
    pub used: u64,
    pub total: u64,
}

impl Capacity {
    fn new(used: u64, total: u64) -> Option<Self> {
        (total > 0).then(|| Self {
            used: used.min(total),
            total,
        })
    }

    pub fn fraction(self) -> f32 {
        self.used as f32 / self.total as f32
    }

    pub fn label(self) -> String {
        format!("{} / {}", format_bytes(self.used), format_bytes(self.total))
    }
}

pub(super) fn format_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1024.;
    for unit in ["KB", "MB", "GB", "TB"] {
        let digits = if (value * 100.).round() < 1_000. {
            2
        } else if (value * 10.).round() < 1_000. {
            1
        } else {
            0
        };
        if value.round() < 1024. || unit == "TB" {
            return format!("{value:.digits$} {unit}");
        }
        value /= 1024.;
    }
    unreachable!()
}

pub(super) fn format_context_tokens(tokens: u64) -> String {
    match tokens {
        0..1_000 => tokens.to_string(),
        1_000..10_000 => format!("{}k", (tokens as f64 / 100.).round() / 10.),
        10_000..999_500 => format!("{:.0}k", (tokens as f64 / 1_000.).round()),
        _ => format!("{}m", (tokens as f64 / 100_000.).round() / 10.),
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct MachineLoad {
    pub cpu: Option<f32>,
    pub memory: Option<Capacity>,
    pub disk: Option<Capacity>,
}

impl MachineLoad {
    pub fn read(cwd: &Path) -> Self {
        let output = |name: &str, args: &[&str]| {
            Command::new(name)
                .args(args)
                .output()
                .ok()
                .filter(|result| result.status.success())
                .and_then(|result| String::from_utf8(result.stdout).ok())
        };
        let cpu = output("ps", &["-A", "-o", "%cpu="]).and_then(|text| {
            let sum: f32 = text
                .lines()
                .filter_map(|s| s.trim().parse::<f32>().ok())
                .sum();
            Some((sum / std::thread::available_parallelism().ok()?.get() as f32).clamp(0., 100.))
        });
        let memory = memory_capacity();
        let disk = cwd
            .to_str()
            .and_then(|path| output("df", &["-Pk", path]))
            .and_then(|text| {
                let mut fields = text.lines().nth(1)?.split_whitespace().skip(1);
                let total = fields.next()?.parse::<u64>().ok()?.checked_mul(1024)?;
                let used = fields.next()?.parse::<u64>().ok()?.checked_mul(1024)?;
                let available = fields.next()?.parse::<u64>().ok()?.checked_mul(1024)?;
                // APFS volumes share their container. Other volumes' allocated space also reduces the space available to this checkout.
                Capacity::new(total.checked_sub(available)?.max(used), total)
            });
        Self { cpu, memory, disk }
    }
}

#[cfg(target_os = "macos")]
fn memory_capacity() -> Option<Capacity> {
    let text = String::from_utf8(Command::new("vm_stat").output().ok()?.stdout).ok()?;
    let page_size: u64 = text
        .lines()
        .next()?
        .split("page size of ")
        .nth(1)?
        .split_whitespace()
        .next()?
        .parse()
        .ok()?;
    let pages: BTreeMap<_, _> = text
        .lines()
        .filter_map(|l| {
            let (key, value) = l.split_once(':')?;
            Some((key, value.trim().trim_end_matches('.').parse::<u64>().ok()?))
        })
        .collect();
    let total: u64 = String::from_utf8(
        Command::new("sysctl")
            .args(["-n", "hw.memsize"])
            .output()
            .ok()?
            .stdout,
    )
    .ok()?
    .trim()
    .parse()
    .ok()?;
    let used = pages.get("Pages active")?
        + pages.get("Pages wired down")?
        + pages.get("Pages occupied by compressor")?;
    Capacity::new(used.checked_mul(page_size)?, total)
}

#[cfg(not(target_os = "macos"))]
fn memory_capacity() -> Option<Capacity> {
    let text = fs::read_to_string("/proc/meminfo").ok()?;
    let value = |key| {
        text.lines()
            .find(|line| line.starts_with(key))?
            .split_whitespace()
            .nth(1)?
            .parse::<u64>()
            .ok()
    };
    let total = value("MemTotal:")?;
    Capacity::new(
        total
            .checked_sub(value("MemAvailable:")?)?
            .checked_mul(1024)?,
        total.checked_mul(1024)?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capacity_and_context_formatting_use_the_card_units() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(1536), "1.50 KB");
        assert_eq!(format_bytes(1_048_575), "1.00 MB");
        assert_eq!(Capacity::new(2048, 1024).unwrap().fraction(), 1.);
        assert_eq!(format_context_tokens(1500), "1.5k");
        assert_eq!(format_context_tokens(12_000), "12k");
        assert_eq!(format_context_tokens(999_500), "1m");
        assert_eq!(format_context_tokens(1_500_000), "1.5m");
    }

    #[test]
    fn t3_project_actions_preserve_unrelated_keys_and_existing_scripts() {
        let temp = tempfile::tempdir().unwrap();
        fs::write(
            temp.path().join("t3.json"),
            r#"{"name":"work","scripts":[{"name":"test","command":"cargo test","icon":"test"}]}"#,
        )
        .unwrap();
        add_script(temp.path(), "check", "cargo check").unwrap();
        assert_eq!(
            project_scripts(temp.path()).unwrap()[1].command,
            "cargo check"
        );
        let doc = project_file(temp.path()).unwrap();
        assert_eq!(doc["name"], "work");
        assert_eq!(doc["scripts"][0]["icon"], "test");
        assert!(add_script(temp.path(), "check", "other").is_err());
    }
    #[test]
    fn concurrent_project_actions_keep_both_entries() {
        let temp = tempfile::tempdir().unwrap();
        std::thread::scope(|scope| {
            scope.spawn(|| add_script(temp.path(), "child", "cargo check").unwrap());
            add_script(temp.path(), "main", "cargo fmt").unwrap();
        });
        assert_eq!(project_scripts(temp.path()).unwrap().len(), 2);
    }

    #[test]
    fn servers_only_include_listeners_under_the_selected_checkout() {
        let listeners =
            listening_processes("p31\ncnode\nn*:3000\nn[::1]:3000\np72\ncruby\nn127.0.0.1:8082");
        assert_eq!(
            project_listeners(
                Path::new("/work/app"),
                &listeners,
                "p31\nn/work/app/web\np72\nn/work/app-other"
            ),
            vec![LocalServer {
                port: 3000,
                process: "node".to_string()
            }]
        );
    }

    #[test]
    fn checkout_reports_working_tree_additions_without_a_commit() {
        let temp = tempfile::tempdir().unwrap();
        assert!(Checkout::read(temp.path()).is_none());
        Repository::init(temp.path()).unwrap();
        fs::write(temp.path().join("file"), "one\ntwo\n").unwrap();
        let checkout = Checkout::read(temp.path()).unwrap();
        assert_eq!((checkout.changed, checkout.additions), (1, 2));
    }
}
