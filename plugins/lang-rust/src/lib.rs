//! Registers rust-analyzer as the language server for Rust files, and
//! downloads it when it is not installed.
//!
//! The order on activation:
//!
//! 1. a rust-analyzer downloaded earlier, in the plugin's data directory;
//! 2. `rust-analyzer` on `PATH`, when `rust-analyzer --version` runs (or
//!    the user did not allow the plugin to check);
//! 3. the latest release from GitHub for this machine, fetched by the host
//!    into `$data/rust-analyzer/rust-analyzer`.

use plugin_sdk::{
    HostError, Plugin, PluginContext,
    downloads::{ArchiveKind, Download},
    language::LspServer,
    notifications::Notification,
    process,
};

/// Where the download goes, relative to the data directory.
const DOWNLOADED: &str = "rust-analyzer/rust-analyzer";
const RELEASES: &str = "https://github.com/rust-lang/rust-analyzer/releases/latest/download";

struct LangRust {
    /// The download of rust-analyzer in flight.
    download: Option<u64>,
}

fn register(command: &str) -> Result<(), HostError> {
    LspServer::new("rust-analyzer", "rust", command)
        .file_glob("*.rs")
        .register()
}

/// The release asset for this machine, from `uname -sm`.
fn release_asset() -> Option<&'static str> {
    let output = process::run("uname", &["-sm"]).ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    let mut words = text.split_whitespace();
    match (words.next()?, words.next()?) {
        ("Linux", "x86_64") => Some("rust-analyzer-x86_64-unknown-linux-gnu.gz"),
        ("Linux", "aarch64" | "arm64") => Some("rust-analyzer-aarch64-unknown-linux-gnu.gz"),
        ("Darwin", "x86_64") => Some("rust-analyzer-x86_64-apple-darwin.gz"),
        ("Darwin", "arm64" | "aarch64") => Some("rust-analyzer-aarch64-apple-darwin.gz"),
        _ => None,
    }
}

impl Plugin for LangRust {
    fn activate(_context: &PluginContext) -> Result<Self, String> {
        let mut plugin = Self { download: None };
        // `/data` is the data directory as the plugin sees it; the host
        // reads `$data/` in a command as the same place.
        if std::fs::metadata(format!("/data/{DOWNLOADED}")).is_ok() {
            register(&format!("$data/{DOWNLOADED}"))?;
            return Ok(plugin);
        }
        // Not on PATH, or rustup's stand-in for a component that is not
        // installed. When the plugin may not run it, assume it is there.
        let missing = match process::run("rust-analyzer", &["--version"]) {
            Ok(output) => output.exit_code != Some(0),
            Err(HostError::NotFound(_)) => true,
            Err(_) => false,
        };
        if missing && let Some(asset) = release_asset() {
            let started = Download::new(format!("{RELEASES}/{asset}"), DOWNLOADED)
                .unpack(ArchiveKind::Gzip)
                .title("Downloading rust-analyzer")
                .start();
            match started {
                Ok(id) => {
                    plugin.download = Some(id);
                    return Ok(plugin);
                }
                Err(error) => println!("cannot download rust-analyzer: {error}"),
            }
        }
        // Installed, or nothing better to offer: the IDE reports a server
        // it cannot start.
        register("rust-analyzer")?;
        Ok(plugin)
    }

    fn on_download_finished(&mut self, id: u64, outcome: Result<&str, &str>) {
        if self.download != Some(id) {
            return;
        }
        self.download = None;
        let registered = match outcome {
            Ok(path) => register(path),
            Err(error) => {
                Notification::warning("rust-analyzer was not downloaded", error).show();
                register("rust-analyzer")
            }
        };
        if let Err(error) = registered {
            Notification::error("Cannot start rust-analyzer", String::from(error)).show();
        }
    }
}

plugin_sdk::export_plugin!(LangRust);
