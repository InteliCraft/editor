//! `cargo xtask setup-zig`: installs the Zig toolchain that builds
//! libghostty-vt (the terminal emulator) into `.cache/zig/`.
//!
//! Linux has no prebuilt libghostty-vt, so `ghostty-vt-sys` compiles the
//! pinned Ghostty source with Zig 0.17.x, found through the `ZIG` variable
//! that `.cargo/config.toml` points at `.cache/zig/zig`. The archive comes
//! from ziglang.org and is checked against the sha256 below before use.
//! Zig is only a build tool here; nothing of it ships with Intelicraft.

use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};

/// The Zig release `ghostty-vt-sys` 0.9 asks for (0.17.x).
const ZIG_VERSION: &str = "0.17.1";

/// `(zig platform, sha256)` of the release archives, from
/// <https://ziglang.org/download/index.json>.
const ARCHIVES: &[(&str, &str)] = &[
    (
        "x86_64-linux",
        "3581863e3cbcfd0fce0efc682ce7e9e93da96668a977791d356a26d2a7e9b17a",
    ),
    (
        "aarch64-linux",
        "a1546d5646eb184437918d6635ca6b762a0e889eac09cef720ee7a1ed3fe7795",
    ),
    (
        "x86_64-macos",
        "9af07b20319fbd0c92ee46ad23e81d6a782b1aaea2cfb8dcbff35f1d2c7ddbb7",
    ),
    (
        "aarch64-macos",
        "75f1bc7a1e9852f17ec9a0c1895f767c4ec56d46bc8a834920eece1d0359dd8d",
    ),
];

pub fn run(root: &Path) -> Result<()> {
    let platform = host_platform()?;
    let (_, sha256) = ARCHIVES
        .iter()
        .find(|(name, _)| *name == platform)
        .with_context(|| format!("no pinned Zig {ZIG_VERSION} archive for {platform}"))?;

    let zig_dir = root.join(".cache/zig");
    let install = zig_dir.join(ZIG_VERSION);
    let link = zig_dir.join("zig");
    if install.join("zig").is_file() {
        point_link(&link, &install.join("zig"))?;
        println!(
            "Zig {ZIG_VERSION} already installed at {}",
            install.display()
        );
        return Ok(());
    }
    fs::create_dir_all(&zig_dir)?;

    let file = format!("zig-{platform}-{ZIG_VERSION}.tar.xz");
    let url = format!("https://ziglang.org/download/{ZIG_VERSION}/{file}");
    let archive = zig_dir.join(&file);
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
        .arg(&url)
        .status()
        .context("running curl")?;
    if !status.success() {
        bail!("downloading {url} failed");
    }

    let actual = sha256_of(&archive)?;
    if actual != *sha256 {
        fs::remove_file(&archive).ok();
        bail!("checksum mismatch for {file}: expected {sha256}, got {actual}");
    }

    let unpack = zig_dir.join(format!("unpack-{ZIG_VERSION}"));
    if unpack.exists() {
        fs::remove_dir_all(&unpack)?;
    }
    fs::create_dir_all(&unpack)?;
    let status = Command::new("tar")
        .arg("-xJf")
        .arg(&archive)
        .arg("-C")
        .arg(&unpack)
        .status()
        .context("running tar")?;
    if !status.success() {
        bail!("unpacking {file} failed");
    }
    // The archive holds one top-level folder, zig-<platform>-<version>.
    let top = unpack.join(format!("zig-{platform}-{ZIG_VERSION}"));
    if install.exists() {
        fs::remove_dir_all(&install)?;
    }
    fs::rename(&top, &install)?;
    fs::remove_dir_all(&unpack)?;
    fs::remove_file(&archive)?;
    point_link(&link, &install.join("zig"))?;
    println!("installed Zig {ZIG_VERSION} at {}", install.display());
    Ok(())
}

fn host_platform() -> Result<String> {
    let arch = match std::env::consts::ARCH {
        "x86_64" => "x86_64",
        "aarch64" => "aarch64",
        other => bail!("no pinned Zig archive for the {other} architecture"),
    };
    let os = match std::env::consts::OS {
        "linux" => "linux",
        "macos" => "macos",
        other => bail!(
            "no pinned Zig archive for {other} (Windows links the prebuilt libghostty-vt and needs no Zig)"
        ),
    };
    Ok(format!("{arch}-{os}"))
}

pub(crate) fn sha256_of(path: &Path) -> Result<String> {
    let mut file = fs::File::open(path)?;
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

/// `.cache/zig/zig` → the installed binary, the path `.cargo/config.toml`
/// gives `ghostty-vt-sys` as `ZIG`.
fn point_link(link: &Path, target: &PathBuf) -> Result<()> {
    if link.symlink_metadata().is_ok() {
        fs::remove_file(link)?;
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link)?;
    #[cfg(not(unix))]
    fs::copy(target, link).map(|_| ())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_archive_has_a_sha256() {
        for (platform, sha256) in ARCHIVES {
            assert_eq!(sha256.len(), 64, "{platform}");
            assert!(sha256.bytes().all(|b| b.is_ascii_hexdigit()), "{platform}");
        }
    }

    #[test]
    fn sha256_matches_a_known_value() {
        let dir = std::env::temp_dir().join("xtask-sha256-test");
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("abc");
        fs::write(&file, "abc").unwrap();
        assert_eq!(
            sha256_of(&file).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
