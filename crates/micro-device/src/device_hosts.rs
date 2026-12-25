use std::{
    fs::File,
    io::Read,
    path::PathBuf,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};

const HOST_PATH: &str = r#"PATH="$PATH:/opt/homebrew/bin:/usr/local/bin:$HOME/Library/Android/sdk/platform-tools:$HOME/Library/Android/sdk/emulator:$HOME/Android/Sdk/platform-tools:$HOME/Android/Sdk/emulator"; export PATH; "#;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct SshDeviceHost {
    pub id: String,
    pub label: String,
    pub target: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity_file: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_file: Option<PathBuf>,
}

impl SshDeviceHost {
    pub fn validate(&self) -> Result<(), String> {
        if self.label.trim().is_empty() {
            return Err("Enter a name for the device source.".into());
        }
        let target = &self.target;
        let (user, host) = target
            .rsplit_once('@')
            .map_or((None, target.as_str()), |(user, host)| (Some(user), host));
        let word = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.');
        if target.len() > 255
            || host.is_empty()
            || host.starts_with('-')
            || !host
                .bytes()
                .all(|byte| word(byte) || matches!(byte, b':' | b'[' | b']' | b'%'))
            || user.is_some_and(|user| user.is_empty() || !user.bytes().all(word))
        {
            return Err("Enter an SSH alias, hostname, or user@host.".into());
        }
        if self.port == Some(0) {
            return Err("Enter a port between 1 and 65535.".into());
        }
        Ok(())
    }

    fn ssh(&self) -> Result<Command, String> {
        self.validate()?;
        let mut ssh = Command::new("/usr/bin/ssh");
        ssh.args([
            "-T",
            "-x",
            "-a",
            "-o",
            "BatchMode=yes",
            "-o",
            "StrictHostKeyChecking=yes",
            "-o",
            "UpdateHostKeys=no",
            "-o",
            "ConnectTimeout=6",
            "-o",
            "ServerAliveInterval=5",
            "-o",
            "ServerAliveCountMax=2",
            "-o",
            "ClearAllForwardings=yes",
            "-o",
            "PermitLocalCommand=no",
        ]);
        if let Some(path) = &self.config_file {
            ssh.arg("-F").arg(expand_home(path)?);
        }
        if let Some(port) = self.port {
            ssh.arg("-p").arg(port.to_string());
        }
        if let Some(path) = &self.identity_file {
            ssh.arg("-i").arg(expand_home(path)?);
        }
        Ok(ssh)
    }

    pub(crate) fn process(&self, program: &str, args: &[&str]) -> Result<Command, String> {
        let mut ssh = self.ssh()?;
        ssh.args(["--", &self.target, &remote_command(program, args)])
            .stdin(Stdio::null());
        Ok(ssh)
    }

    pub fn check(&self) -> Result<(), String> {
        self.run("true", &[]).map(|_| ())
    }

    pub(crate) fn run(&self, program: &str, args: &[&str]) -> Result<Vec<u8>, String> {
        self.run_with_input(program, args, None)
    }

    pub(crate) fn run_with_input(
        &self,
        program: &str,
        args: &[&str],
        input: Option<File>,
    ) -> Result<Vec<u8>, String> {
        let mut command = self.process(program, args)?;
        if let Some(input) = input {
            command.stdin(Stdio::from(input));
        }
        match captured(command, Duration::from_secs(15)) {
            Ok(bytes) => Ok(bytes),
            Err(error) if error.contains("Host key verification failed") || error.contains("REMOTE HOST IDENTIFICATION HAS CHANGED") => {
                Err(format!("{}: {error}\nVerify the host key independently and update your SSH known_hosts before connecting.", self.label))
            }
            Err(error) if error.contains("Permission denied") => {
                Err(format!("{}: {error}\nCheck the SSH user, identity file, and keys loaded in your SSH agent.", self.label))
            }
            Err(error) => Err(format!("{} · {program}: {error}", self.label)),
        }
    }
}

fn expand_home(path: &std::path::Path) -> Result<PathBuf, String> {
    if let Ok(relative) = path.strip_prefix("~") {
        let home = std::env::var_os("HOME").ok_or("The home directory is unavailable.")?;
        Ok(PathBuf::from(home).join(relative))
    } else {
        Ok(path.to_owned())
    }
}

fn remote_command(program: &str, args: &[&str]) -> String {
    let quoted = std::iter::once(program)
        .chain(args.iter().copied())
        .map(|part| format!("'{}'", part.replace('\'', "'\"'\"'")))
        .collect::<Vec<_>>()
        .join(" ");
    format!("{HOST_PATH}exec {quoted}")
}

fn captured(mut command: Command, timeout: Duration) -> Result<Vec<u8>, String> {
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| error.to_string())?;
    let stdout = child.stdout.take().ok_or("SSH did not expose stdout")?;
    let stderr = child.stderr.take().ok_or("SSH did not expose stderr")?;
    let read = |pipe: Box<dyn Read + Send>, max| {
        thread::spawn(move || {
            let mut bounded = pipe.take(max);
            let mut bytes = Vec::new();
            bounded.read_to_end(&mut bytes).map(|_| bytes)
        })
    };
    let stdout = read(Box::new(stdout), 24 * 1024 * 1024 + 1);
    let stderr = read(Box::new(stderr), 64 * 1024 + 1);
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) if started.elapsed() < timeout => thread::sleep(Duration::from_millis(25)),
            Ok(None) => break Err("The SSH command timed out.".to_owned()),
            Err(error) => break Err(error.to_string()),
        }
    };
    if status.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    let stdout = stdout
        .join()
        .map_err(|_| "Failed to read SSH output")?
        .map_err(|error| error.to_string())?;
    let stderr = stderr
        .join()
        .map_err(|_| "Failed to read SSH errors")?
        .map_err(|error| error.to_string())?;
    let status = status?;
    if status.success() {
        if stdout.len() > 24 * 1024 * 1024 {
            Err("The SSH response was too large.".into())
        } else {
            Ok(stdout)
        }
    } else {
        let error = String::from_utf8_lossy(&stderr);
        let detail = error.trim();
        Err(if detail.is_empty() {
            format!("SSH exited with {status}.")
        } else {
            detail.to_owned()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host(target: &str) -> SshDeviceHost {
        SshDeviceHost {
            id: "fixture".into(),
            label: "Fixture".into(),
            target: target.into(),
            port: Some(2222),
            identity_file: None,
            config_file: None,
        }
    }

    #[test]
    fn ssh_scopes_host_and_keeps_remote_argument_boundaries() {
        for target in ["-F", "a; b", "a@b@c", "a\nF"] {
            assert!(host(target).validate().is_err(), "{target:?}");
        }
        let ssh = host("test@[::1]")
            .process("printf", &["%s", "literal ' \" ; $P"])
            .unwrap();
        let args: Vec<_> = ssh.get_args().map(|arg| arg.to_string_lossy()).collect();
        assert!(args.contains(&"StrictHostKeyChecking=yes".into()));
        assert!(args.contains(&"BatchMode=yes".into()));
        assert_eq!(args[args.len() - 3..][..2], ["--", "test@[::1]"]);
        let output = Command::new("/bin/sh")
            .args(["-c", &args[args.len() - 1]])
            .output()
            .unwrap();
        assert!(output.status.success());
        assert_eq!(output.stdout, b"literal ' \" ; $P");
    }
}
