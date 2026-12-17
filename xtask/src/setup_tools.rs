//! `cargo xtask setup-tools [NAME...]`: installs the pinned external tools
//! Intelicraft drives (debug adapters) into `.cache/tools/<name>/<version>`,
//! with `.cache/tools/<name>/current` pointing at the installed version.
//!
//! Every archive is checked against the sha256 below before it is unpacked.
//! The app finds the tools here in development builds; release builds
//! install the same pinned versions into the user's data directory.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Context, Result, bail};

use crate::setup_zig::sha256_of;

#[derive(Clone, Copy)]
enum Archive {
    /// A zip (a VS Code `.vsix`).
    Zip,
    TarGz,
}

struct Tool {
    name: &'static str,
    version: &'static str,
    archive: Archive,
    /// `(platform, url, sha256)`; platform `"any"` fits every host.
    downloads: &'static [(&'static str, &'static str, &'static str)],
}

const TOOLS: &[Tool] = &[
    // The Rust debug adapter (MIT; bundles LLVM's lldb).
    Tool {
        name: "codelldb",
        version: "1.12.3",
        archive: Archive::Zip,
        downloads: &[
            (
                "linux-x64",
                "https://github.com/vadimcn/codelldb/releases/download/v1.12.3/codelldb-linux-x64.vsix",
                "1cd7f386598022b51a5b93b9ffa23e812b23f519cfe1833384ec4bef4bfd1be1",
            ),
            (
                "linux-arm64",
                "https://github.com/vadimcn/codelldb/releases/download/v1.12.3/codelldb-linux-arm64.vsix",
                "0887f67d440554617894266f80706b700907c36b95e6e49d23b95a0e05318101",
            ),
            (
                "darwin-arm64",
                "https://github.com/vadimcn/codelldb/releases/download/v1.12.3/codelldb-darwin-arm64.vsix",
                "2f114a990e1b368dd1dbd33c80c0e719767af2d228391ec0df0571c957f9ac91",
            ),
            (
                "darwin-x64",
                "https://github.com/vadimcn/codelldb/releases/download/v1.12.3/codelldb-darwin-x64.vsix",
                "e25cc716b94c62c07fec268ff2785d2b797245b160502baef8b9c970a0c4d8e8",
            ),
            (
                "win32-x64",
                "https://github.com/vadimcn/codelldb/releases/download/v1.12.3/codelldb-win32-x64.vsix",
                "a916e509308dac817732f63ca604a8b93ed29cd16f38a2fa9f0b64ed58e8f51a",
            ),
        ],
    },
    // The Node.js and Deno debug adapter (MIT), a standalone DAP server.
    Tool {
        name: "js-debug",
        version: "1.151.0",
        archive: Archive::TarGz,
        downloads: &[(
            "any",
            "https://github.com/microsoft/vscode-js-debug/releases/download/v1.151.0/js-debug-dap-v1.151.0.tar.gz",
            "e106f4b93e28240a6d02587709c9b243b866f0fa4a2db3fc44d6e7f69bef27d4",
        )],
    },
    // Bun's debug adapter, from its VS Code extension (MIT).
    Tool {
        name: "bun-vscode",
        version: "0.0.32",
        archive: Archive::Zip,
        downloads: &[(
            "any",
            "https://open-vsx.org/api/oven/bun-vscode/0.0.32/file/oven.bun-vscode-0.0.32.vsix",
            "86eb349bbd821b69acb9f8e117adc659978829eda99ddc08a53dc72d43a14702",
        )],
    },
];

pub fn run(root: &Path, names: &[String]) -> Result<()> {
    for name in names {
        if !TOOLS.iter().any(|tool| tool.name == name) {
            bail!("unknown tool {name}; known: {}", known());
        }
    }
    let platform = host_platform()?;
    for tool in TOOLS
        .iter()
        .filter(|tool| names.is_empty() || names.iter().any(|n| n == tool.name))
    {
        install(root, tool, &platform)?;
    }
    Ok(())
}

fn known() -> String {
    TOOLS
        .iter()
        .map(|tool| tool.name)
        .collect::<Vec<_>>()
        .join(", ")
}

fn install(root: &Path, tool: &Tool, platform: &str) -> Result<()> {
    let base = root.join(".cache/tools").join(tool.name);
    let dest = base.join(tool.version);
    let current = base.join("current");
    if dest.join(".installed").is_file() {
        link(&current, &dest)?;
        println!("{} {} already installed", tool.name, tool.version);
        return Ok(());
    }
    let Some((_, url, sha256)) = tool
        .downloads
        .iter()
        .find(|(p, _, _)| *p == platform || *p == "any")
    else {
        println!("{}: no pinned download for {platform}, skipped", tool.name);
        return Ok(());
    };
    fs::create_dir_all(&base)?;
    let archive = base.join(format!("{}-{}.download", tool.name, tool.version));
    println!("downloading {url}");
    let status = Command::new("curl")
        .args([
            "--fail",
            "--location",
            "--silent",
            "--show-error",
            "--output",
        ])
        .arg(&archive)
        .arg(url)
        .status()
        .context("running curl")?;
    if !status.success() {
        bail!("downloading {url} failed");
    }
    let actual = sha256_of(&archive)?;
    if actual != *sha256 {
        fs::remove_file(&archive).ok();
        bail!("checksum mismatch for {url}: expected {sha256}, got {actual}");
    }
    if dest.exists() {
        fs::remove_dir_all(&dest)?;
    }
    fs::create_dir_all(&dest)?;
    let status = match tool.archive {
        Archive::Zip => Command::new("unzip")
            .arg("-q")
            .arg(&archive)
            .arg("-d")
            .arg(&dest)
            .status()
            .context("running unzip")?,
        Archive::TarGz => Command::new("tar")
            .arg("-xzf")
            .arg(&archive)
            .arg("-C")
            .arg(&dest)
            .status()
            .context("running tar")?,
    };
    if !status.success() {
        bail!("unpacking {url} failed");
    }
    fs::remove_file(&archive)?;
    if tool.name == "codelldb" {
        // Zip drops the executable bits.
        for exe in [
            "extension/adapter/codelldb",
            "extension/bin/codelldb-launch",
        ] {
            make_executable(&dest.join(exe));
        }
        for entry in fs::read_dir(dest.join("extension/lldb/bin"))
            .into_iter()
            .flatten()
            .flatten()
        {
            make_executable(&entry.path());
        }
    }
    fs::write(dest.join(".installed"), sha256)?;
    link(&current, &dest)?;
    println!(
        "installed {} {} at {}",
        tool.name,
        tool.version,
        dest.display()
    );
    Ok(())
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

fn link(link: &Path, target: &PathBuf) -> Result<()> {
    if link.symlink_metadata().is_ok() {
        fs::remove_file(link)?;
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link)?;
    #[cfg(not(unix))]
    fs::write(link, target.to_string_lossy().as_bytes())?;
    Ok(())
}

/// The VS Code platform name of the host.
fn host_platform() -> Result<String> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_download_is_pinned() {
        for tool in TOOLS {
            assert!(!tool.downloads.is_empty(), "{}", tool.name);
            for (platform, url, sha256) in tool.downloads {
                assert!(url.contains(tool.version), "{} {platform}", tool.name);
                assert_eq!(sha256.len(), 64, "{} {platform}", tool.name);
            }
        }
    }
}
