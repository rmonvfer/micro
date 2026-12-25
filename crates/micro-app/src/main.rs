//! Standalone entrypoint for the Harness desktop app (`micro-app`).

use anyhow::Result;

fn main() -> Result<()> {
    #[cfg(not(target_os = "macos"))]
    {
        anyhow::bail!("The desktop app is available on macOS");
    }

    #[cfg(target_os = "macos")]
    {
        micro_config::apply_http_proxy(
            micro_config::Config::load()
                .ok()
                .and_then(|config| config.http_proxy)
                .as_deref(),
        );

        let mut session_dir: Option<std::path::PathBuf> = None;
        let mut args = std::env::args().skip(1);
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--session-dir" => {
                    if let Some(dir) = args.next() {
                        session_dir = Some(std::path::PathBuf::from(dir));
                    }
                }
                _ if arg.starts_with("--session-dir=") => {
                    session_dir = Some(std::path::PathBuf::from(
                        arg.trim_start_matches("--session-dir="),
                    ));
                }
                _ => {}
            }
        }

        let sessions = match session_dir {
            Some(dir) => micro_session::SessionStore::new(dir),
            None => micro_session::SessionStore::from_env()?,
        };
        micro_app::run(sessions);
        Ok(())
    }
}
