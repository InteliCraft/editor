//! Installing a pinned tool. Archives are fetched with `curl`, checked
//! against their sha256 before unpacking (`unzip`, `tar`); npm tools are
//! installed with `npm ci` from the committed lockfile.

use std::{
    fs,
    io::Read as _,
    path::{Path, PathBuf},
};

use anyhow::{Context as _, Result, bail};
use sha2::{Digest as _, Sha256};

use crate::{
    pinned::{Archive, Source, Tool},
    resolve::INSTALLED_MARKER,
};

/// Installs `tool` into `<root>/<name>/<version>` and points
/// `<root>/<name>/current` at it. Returns the install directory; an
/// existing complete install is kept. Blocking: run it off the UI thread.
pub fn install(tool: &Tool, root: &Path) -> Result<PathBuf> {
    let base = root.join(tool.name);
    let dest = base.join(tool.version);
    let current = base.join("current");
    // `current` is relative, so the tools root can move.
    let version = Path::new(tool.version);
    if dest.join(INSTALLED_MARKER).is_file() {
        link(&current, version)?;
        return Ok(dest);
    }
    fs::create_dir_all(&base).with_context(|| format!("creating {}", base.display()))?;
    if dest.exists() {
        fs::remove_dir_all(&dest)?;
    }
    fs::create_dir_all(&dest)?;
    let marker = match tool.source {
        Source::Archive { format, .. } => {
            let platform = host_platform()?;
            let Some(download) = tool.download_for(&platform) else {
                bail!("{} has no pinned download for {platform}", tool.name);
            };
            let archive = base.join(format!("{}-{}.download", tool.name, tool.version));
            fetch(download.url, &archive)?;
            let actual = sha256_of(&archive)?;
            if actual != download.sha256 {
                fs::remove_file(&archive).ok();
                bail!(
                    "checksum mismatch for {}: expected {}, got {actual}",
                    download.url,
                    download.sha256
                );
            }
            unpack(format, &archive, &dest)
                .with_context(|| format!("unpacking {}", download.url))?;
            fs::remove_file(&archive)?;
            download.sha256.to_owned()
        }
        Source::Npm {
            package_json,
            package_lock,
        } => {
            fs::write(dest.join("package.json"), package_json)?;
            fs::write(dest.join("package-lock.json"), package_lock)?;
            let npm = crate::find_on_path(if cfg!(windows) { "npm.cmd" } else { "npm" })
                .context("npm is not installed: install Node.js")?;
            let status = process::Spec::new(npm)
                .args([
                    "ci",
                    "--ignore-scripts",
                    "--no-audit",
                    "--no-fund",
                    "--loglevel=error",
                ])
                .cwd(&dest)
                .std_command()
                .status()
                .context("running npm ci")?;
            if !status.success() {
                bail!("npm ci for {} failed ({status})", tool.name);
            }
            format!("npm {}", tool.version)
        }
    };
    for exe in tool.executables {
        match exe.strip_suffix('/') {
            Some(dir) => {
                for entry in fs::read_dir(dest.join(dir)).into_iter().flatten().flatten() {
                    make_executable(&entry.path());
                }
            }
            None => make_executable(&dest.join(exe)),
        }
    }
    fs::write(dest.join(INSTALLED_MARKER), marker)?;
    link(&current, version)?;
    Ok(dest)
}

/// How tool downloads reach the network: Settings › HTTP Proxy.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum DownloadProxy {
    /// curl's own handling of `HTTPS_PROXY`, `NO_PROXY` and the rest.
    #[default]
    Environment,
    /// No proxy, whatever the environment says.
    Direct,
    /// This proxy URL, except for the `no_proxy` hosts.
    Manual { url: String, no_proxy: Vec<String> },
}

static DOWNLOAD_PROXY: std::sync::RwLock<Option<DownloadProxy>> = std::sync::RwLock::new(None);

/// Sets the proxy of tool downloads.
pub fn set_download_proxy(proxy: DownloadProxy) {
    *DOWNLOAD_PROXY
        .write()
        .unwrap_or_else(|error| error.into_inner()) = Some(proxy);
}

/// The curl options for the download proxy in effect.
pub fn curl_proxy_args() -> Vec<String> {
    let proxy = DOWNLOAD_PROXY
        .read()
        .unwrap_or_else(|error| error.into_inner())
        .clone()
        .unwrap_or_default();
    match proxy {
        DownloadProxy::Environment => Vec::new(),
        // An empty `--proxy` turns off the environment's proxy.
        DownloadProxy::Direct => vec!["--proxy".into(), String::new()],
        DownloadProxy::Manual { url, no_proxy } => {
            let mut args = vec!["--proxy".into(), url];
            if !no_proxy.is_empty() {
                args.push("--noproxy".into());
                args.push(no_proxy.join(","));
            }
            args
        }
    }
}

fn fetch(url: &str, to: &Path) -> Result<()> {
    let status = process::Spec::new("curl")
        .args(["--fail", "--location", "--silent", "--show-error"])
        .args(curl_proxy_args())
        .arg("--output")
        .arg(to)
        .arg(url)
        .std_command()
        .status()
        .context("running curl")?;
    if !status.success() {
        bail!("downloading {url} failed");
    }
    Ok(())
}

fn unpack(format: Archive, archive: &Path, dest: &Path) -> Result<()> {
    let status = match format {
        Archive::Zip => process::Spec::new("unzip")
            .arg("-q")
            .arg(archive)
            .arg("-d")
            .arg(dest)
            .std_command()
            .status()
            .context("running unzip")?,
        Archive::TarGz => process::Spec::new("tar")
            .arg("-xzf")
            .arg(archive)
            .arg("-C")
            .arg(dest)
            .std_command()
            .status()
            .context("running tar")?,
    };
    if !status.success() {
        bail!("{status}");
    }
    Ok(())
}

/// The lowercase hex sha256 of a file.
pub fn sha256_of(path: &Path) -> Result<String> {
    let mut file = fs::File::open(path).with_context(|| format!("opening {}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; 1 << 16];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

fn make_executable(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        if let Ok(meta) = fs::metadata(path) {
            let mut permissions = meta.permissions();
            permissions.set_mode(permissions.mode() | 0o755);
            let _ = fs::set_permissions(path, permissions);
        }
    }
    #[cfg(not(unix))]
    let _ = path;
}

fn link(link: &Path, target: &Path) -> Result<()> {
    if link.symlink_metadata().is_ok() {
        fs::remove_file(link)?;
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link)?;
    #[cfg(not(unix))]
    fs::write(link, target.to_string_lossy().as_bytes())?;
    Ok(())
}

/// The host's VS Code (and Node.js) platform name: `linux-x64`.
pub fn host_platform() -> Result<String> {
    let os = match std::env::consts::OS {
        "linux" => "linux",
        "macos" => "darwin",
        "windows" => "win32",
        other => bail!("no tool downloads for {other}"),
    };
    let arch = match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        other => bail!("no tool downloads for the {other} architecture"),
    };
    Ok(format!("{os}-{arch}"))
}
