//! `nomd service`: run the server as a per-user background service (systemd
//! user unit on Linux, launchd agent on macOS).
//!
//! Only per-user services exist for now. A system-wide service would be
//! another [`Backend`].

pub mod launchd;
pub mod systemd;

use anyhow::{Context, bail};
use clap::Subcommand;
use nomd_common::config::{self as cfg, ServerConfig};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

#[derive(Subcommand)]
pub enum ServiceCmd {
    /// Install the service for the current binary and server config, enable
    /// it (start at login) and start it
    Install {
        /// Replace a service that differs from the one this would install
        #[arg(long)]
        force: bool,
        /// Only install and enable it; don't start it now
        #[arg(long)]
        no_start: bool,
    },
    /// Stop and remove the service (keeps config and data)
    Uninstall,
    /// Start the service
    Start,
    /// Stop the service (until the next start or login)
    Stop,
    /// Restart the service, e.g. after changing the server config
    Restart,
    /// Show whether the service is installed and running
    Status,
    /// Show the server's log
    Logs {
        /// Keep printing new lines
        #[arg(short, long)]
        follow: bool,
        /// Number of lines
        #[arg(short = 'n', long, default_value_t = 50)]
        lines: usize,
    },
}

/// What the service runs: `<exe> serve --config <config>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spec {
    pub exe: PathBuf,
    pub config: PathBuf,
}

impl Spec {
    /// The running binary, and the (absolute) server config.
    pub fn current(config: Option<PathBuf>) -> anyhow::Result<Self> {
        let exe = current_exe()?;
        let config = std::path::absolute(config.unwrap_or_else(cfg::user_server_config_path))?;
        Ok(Self { exe, config })
    }
}

pub fn current_exe() -> anyhow::Result<PathBuf> {
    let exe = std::env::current_exe().context("cannot determine the nomd binary")?;
    Ok(exe.canonicalize().unwrap_or(exe))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    Systemd,
    Launchd,
}

impl Backend {
    pub fn detect() -> anyhow::Result<Self> {
        match std::env::consts::OS {
            "linux" => {
                systemd::available()?;
                Ok(Self::Systemd)
            }
            "macos" => Ok(Self::Launchd),
            os => bail!("running nomd as a service is not supported on {os}; run `nomd serve` instead"),
        }
    }

    pub fn file(self) -> anyhow::Result<PathBuf> {
        match self {
            Self::Systemd => systemd::file(),
            Self::Launchd => launchd::file(),
        }
    }

    pub fn render(self, spec: &Spec) -> anyhow::Result<String> {
        Ok(match self {
            Self::Systemd => systemd::render(spec),
            Self::Launchd => launchd::render(spec, &launchd::log_file()?),
        })
    }

    pub fn parse(self, text: &str) -> Option<Spec> {
        match self {
            Self::Systemd => systemd::parse(text),
            Self::Launchd => launchd::parse(text),
        }
    }

    /// The installed service file, if any.
    pub fn installed(self) -> anyhow::Result<Option<(PathBuf, String)>> {
        let path = self.file()?;
        match std::fs::read_to_string(&path) {
            Ok(text) => Ok(Some((path, text))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
        }
    }

    fn activate(self, start: bool) -> anyhow::Result<()> {
        match self {
            Self::Systemd => systemd::activate(start),
            Self::Launchd => launchd::activate(start),
        }
    }

    fn deactivate(self) -> anyhow::Result<()> {
        match self {
            Self::Systemd => systemd::deactivate(),
            Self::Launchd => launchd::deactivate(),
        }
    }

    pub fn start(self) -> anyhow::Result<()> {
        match self {
            Self::Systemd => systemd::start(),
            Self::Launchd => launchd::start(),
        }
    }

    pub fn stop(self) -> anyhow::Result<()> {
        match self {
            Self::Systemd => systemd::stop(),
            Self::Launchd => launchd::stop(),
        }
    }

    pub fn restart(self) -> anyhow::Result<()> {
        match self {
            Self::Systemd => systemd::restart(),
            Self::Launchd => launchd::restart(),
        }
    }

    /// Starts at login.
    pub fn enabled(self) -> bool {
        match self {
            Self::Systemd => systemd::enabled(),
            // an installed agent is loaded at login
            Self::Launchd => launchd::file().is_ok_and(|f| f.exists()),
        }
    }

    pub fn running(self) -> bool {
        match self {
            Self::Systemd => systemd::running(),
            Self::Launchd => launchd::running(),
        }
    }

    fn status(self) -> anyhow::Result<()> {
        match self {
            Self::Systemd => systemd::status(),
            Self::Launchd => launchd::status(),
        }
    }

    pub fn logs(self, lines: usize, follow: bool) -> anyhow::Result<Command> {
        match self {
            Self::Systemd => Ok(systemd::logs(lines, follow)),
            Self::Launchd => launchd::logs(lines, follow),
        }
    }

    /// The last lines of the log, for error messages.
    pub fn recent_log(self, lines: usize) -> String {
        self.logs(lines, false)
            .ok()
            .and_then(|mut c| c.stdin(Stdio::null()).stderr(Stdio::null()).output().ok())
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default()
    }
}

impl ServiceCmd {
    pub async fn run(self, config: Option<PathBuf>) -> anyhow::Result<()> {
        let backend = Backend::detect()?;
        match self {
            Self::Install { force, no_start } => {
                let spec = Spec::current(config)?;
                let server = check_config(&spec.config)?;
                match install(backend, &spec, force, !no_start)? {
                    Installed::Unchanged(path) => println!("The service is already installed ({}).", path.display()),
                    Installed::Written(path) => println!("Installed the service: {}", path.display()),
                }
                if !no_start {
                    wait_ready(backend, &server).await?;
                    println!("nomd is running at {}", server.server.public_url);
                }
                hints(backend);
            }
            Self::Uninstall => {
                let used = backend
                    .installed()?
                    .and_then(|(_, text)| backend.parse(&text))
                    .map(|s| s.config)
                    .unwrap_or_else(cfg::user_server_config_path);
                if uninstall(backend)? {
                    let (server, _) = super::read_server_config(&used)?;
                    println!(
                        "Removed the service. Config and data are kept: {} and {}",
                        used.display(),
                        server.server.data_dir.display()
                    );
                } else {
                    println!("The service is not installed.");
                }
            }
            Self::Start => {
                require_installed(backend)?;
                backend.start()?;
                if let Some(server) = installed_config(backend) {
                    wait_ready(backend, &server).await?;
                    println!("nomd is running at {}", server.server.public_url);
                }
            }
            Self::Stop => {
                require_installed(backend)?;
                backend.stop()?;
            }
            Self::Restart => {
                require_installed(backend)?;
                backend.restart()?;
                if let Some(server) = installed_config(backend) {
                    wait_ready(backend, &server).await?;
                    println!("nomd is running at {}", server.server.public_url);
                }
            }
            Self::Status => status(backend)?,
            Self::Logs { follow, lines } => {
                require_installed(backend)?;
                backend.logs(lines, follow)?.status()?;
            }
        }
        Ok(())
    }
}

fn require_installed(backend: Backend) -> anyhow::Result<()> {
    if backend.installed()?.is_none() {
        bail!("the service is not installed; run `nomd service install` (or `nomd setup`)");
    }
    Ok(())
}

/// The server config the installed service uses.
pub fn installed_config(backend: Backend) -> Option<ServerConfig> {
    let (_, text) = backend.installed().ok()??;
    let spec = backend.parse(&text)?;
    super::read_server_config(&spec.config).ok().map(|(c, _)| c)
}

/// Validate the server config the service is going to use.
pub fn check_config(path: &Path) -> anyhow::Result<ServerConfig> {
    let (config, found) = super::read_server_config(path)?;
    if found {
        if let Some(w) = cfg::permission_warning(path) {
            eprintln!("warning: {w}");
        }
    } else {
        eprintln!(
            "note: no server config at {}, the server uses the defaults (create one with `nomd setup`)",
            path.display()
        );
    }
    println!("Server config: {}", path.display());
    println!("Data directory: {}", config.server.data_dir.display());
    Ok(config)
}

pub enum Installed {
    Unchanged(PathBuf),
    Written(PathBuf),
}

/// Install (or update) the service file and make sure it is enabled, and
/// running if `start`. An existing, different service file is only replaced
/// with `force`.
pub fn install(backend: Backend, spec: &Spec, force: bool, start: bool) -> anyhow::Result<Installed> {
    if let Some(w) = location_warning(&spec.exe) {
        eprintln!("warning: {w}");
    }
    let text = backend.render(spec)?;
    let existing = backend.installed()?;
    let path = backend.file()?;
    if let Some((_, old)) = &existing
        && *old == text
    {
        if !backend.enabled() || (start && !backend.running()) {
            backend.activate(start)?;
        }
        return Ok(Installed::Unchanged(path));
    }
    if let Some((_, old)) = &existing
        && !force
    {
        bail!(
            "a different service is installed at {}:\n{}\nReplace it with `nomd service install --force`, \
             or let `nomd doctor --repair` fix it",
            path.display(),
            diff(old, &text)
        );
    }
    write_file(&path, &text)?;
    let was_running = existing.is_some() && backend.running();
    backend.activate(start)?;
    if was_running && backend == Backend::Systemd {
        // `enable --now` doesn't restart a running unit
        backend.restart()?;
    }
    Ok(Installed::Written(path))
}

/// Stop and remove the service. Returns whether one was installed.
pub fn uninstall(backend: Backend) -> anyhow::Result<bool> {
    let Some((path, _)) = backend.installed()? else {
        return Ok(false);
    };
    backend.deactivate()?;
    std::fs::remove_file(&path)?;
    if backend == Backend::Systemd {
        systemd::reload()?;
    }
    Ok(true)
}

fn write_file(path: &Path, text: &str) -> anyhow::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("nomd-tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// The lines only in `old` (`-`) and only in `new` (`+`).
pub fn diff(old: &str, new: &str) -> String {
    let old_lines: Vec<&str> = old.lines().collect();
    let new_lines: Vec<&str> = new.lines().collect();
    let mut out = String::new();
    for l in old_lines.iter().filter(|l| !new_lines.contains(l)) {
        out.push_str(&format!("  - {l}\n"));
    }
    for l in new_lines.iter().filter(|l| !old_lines.contains(l)) {
        out.push_str(&format!("  + {l}\n"));
    }
    out
}

/// A service running a binary from here breaks when the file is cleaned up.
fn location_warning(exe: &Path) -> Option<String> {
    let home = directories::BaseDirs::new()?.home_dir().to_path_buf();
    let s = exe.to_string_lossy();
    let temporary = exe.starts_with(home.join("Downloads"))
        || exe.starts_with(std::env::temp_dir())
        || exe.starts_with("/tmp")
        || s.contains("/target/debug/")
        || s.contains("/target/release/");
    temporary.then(|| {
        format!(
            "the service will run {}, which looks like a temporary location; consider moving it \
             (e.g. to ~/.local/bin) and running `nomd doctor --repair` there",
            exe.display()
        )
    })
}

/// The address to reach the server at from this machine.
pub fn local_url(config: &ServerConfig) -> String {
    let bind = &config.server.bind;
    let (host, port) = bind.rsplit_once(':').unwrap_or((bind, "8080"));
    let host = match host {
        "0.0.0.0" | "" => "127.0.0.1",
        "[::]" => "[::1]",
        h => h,
    };
    format!("http://{host}:{port}")
}

/// Wait until the server answers, or fail with the end of its log.
pub async fn wait_ready(backend: Backend, config: &ServerConfig) -> anyhow::Result<()> {
    let url = format!("{}/api/me", local_url(config));
    let http = reqwest::Client::builder().timeout(Duration::from_secs(2)).build()?;
    for _ in 0..40 {
        if http.get(&url).send().await.is_ok() {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    bail!(
        "the server did not come up at {}. Its log:\n{}\nSee `nomd service logs`, or run `nomd doctor`",
        local_url(config),
        backend.recent_log(20)
    )
}

/// Does a server answer at the config's local address?
pub async fn is_up(config: &ServerConfig) -> bool {
    is_up_at(&local_url(config)).await
}

/// Does a server answer at `base` (a server URL)?
pub async fn is_up_at(base: &str) -> bool {
    probe(base).await.is_some()
}

/// The version of the server answering at the config's local address.
pub async fn server_version(config: &ServerConfig) -> Option<String> {
    probe(&local_url(config)).await
}

/// The server's version (empty if it doesn't say), if it answers.
async fn probe(base: &str) -> Option<String> {
    let url = format!("{}/api/me", base.trim_end_matches('/'));
    let http = reqwest::Client::builder().timeout(Duration::from_secs(2)).build().ok()?;
    let resp = http.get(&url).send().await.ok()?;
    Some(
        resp.headers()
            .get(nomd_server::VERSION_HEADER)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_string(),
    )
}

fn hints(backend: Backend) {
    if backend == Backend::Systemd
        && let Some(h) = systemd::linger_hint()
    {
        println!("{h}");
    }
}

fn status(backend: Backend) -> anyhow::Result<()> {
    let Some((path, text)) = backend.installed()? else {
        println!("The service is not installed (`nomd service install` or `nomd setup`).");
        return Ok(());
    };
    println!("Service: {}", path.display());
    match backend.parse(&text) {
        Some(spec) => {
            let mark = |p: &Path| if p.exists() { "" } else { " (missing! see `nomd doctor --repair`)" };
            println!("Binary: {}{}", spec.exe.display(), mark(&spec.exe));
            println!("Config: {}{}", spec.config.display(), mark(&spec.config));
            if let Ok((config, _)) = super::read_server_config(&spec.config) {
                println!("URL: {}", config.server.public_url);
            }
        }
        None => println!("(not written by nomd; `nomd service install --force` replaces it)"),
    }
    println!("Starts at login: {}", if backend.enabled() { "yes" } else { "no" });
    println!();
    backend.status()
}

/// Run a command, failing with its output if it fails.
pub(crate) fn run_cmd(cmd: &mut Command) -> anyhow::Result<()> {
    let out = cmd
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("running {:?}", cmd.get_program()))?;
    if !out.status.success() {
        let args: Vec<_> = std::iter::once(cmd.get_program())
            .chain(cmd.get_args())
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        bail!(
            "`{}` failed: {}{}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim(),
            String::from_utf8_lossy(&out.stdout).trim()
        );
    }
    Ok(())
}

/// Run a command, only for its exit status.
pub(crate) fn run_status(cmd: &mut Command) -> bool {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_urls() {
        let mut c = ServerConfig::default();
        c.server.bind = "0.0.0.0:9000".into();
        assert_eq!(local_url(&c), "http://127.0.0.1:9000");
        c.server.bind = "[::]:9000".into();
        assert_eq!(local_url(&c), "http://[::1]:9000");
        c.server.bind = "[::1]:6060".into();
        assert_eq!(local_url(&c), "http://[::1]:6060");
        c.server.bind = "127.0.0.1:8080".into();
        assert_eq!(local_url(&c), "http://127.0.0.1:8080");
    }

    #[test]
    fn diffs() {
        assert_eq!(diff("a\nb\nc\n", "a\nx\nc\n"), "  - b\n  + x\n");
    }
}
