//! The pinned wasi-sdk whose clang compiles grammars to WebAssembly, the
//! toolchain `tree-sitter build --wasm` uses.
//!
//! The archive comes from the wasi-sdk GitHub releases and is checked
//! against the sha256 below before it is unpacked into
//! `<cache>/wasi-sdk/`. `INTELICRAFT_WASI_SDK` names an unpacked wasi-sdk
//! to use instead (its `bin/clang`); builds are only reproducible with the
//! pinned version. wasi-sdk is a build tool: nothing of it ships.

use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};

/// The wasi-sdk release tag.
pub const WASI_SDK_TAG: &str = "wasi-sdk-35";
/// The version in the archive names.
pub const WASI_SDK_VERSION: &str = "35.0";

/// `(platform, sha256)` of `wasi-sdk-<version>-<platform>.tar.gz`, from
/// <https://github.com/WebAssembly/wasi-sdk/releases/tag/wasi-sdk-35>.
pub const ARCHIVES: &[(&str, &str)] = &[
    (
        "x86_64-linux",
        "92848e3c1e3ba924d88489232ab916af7e7ff143ae9dd5f0e437ee0ba4e88d72",
    ),
    (
        "arm64-linux",
        "9f80f1cf1a9fcbcd205a9ac1f0a73b3e979b1f21a91838969429a4fd6401c76d",
    ),
    (
        "x86_64-macos",
        "6499bc021cfe4d9130505ea54e3fa2334c994db8839051fb400eefbbe55f3b52",
    ),
    (
        "arm64-macos",
        "257b6c4cf1fa06006418c59e7c53a5ccf7d7020a8f18698ddef5550c17db3109",
    ),
    (
        "x86_64-windows",
        "1b7b1a913800d15a033e70ec0d2ea5809023e683e08d0d57fd88c752545935ab",
    ),
    (
        "arm64-windows",
        "954213d3a1dd008ae82d0b028a1721f51dc1dd4c41b1ec12595b8c7ebff4e7c5",
    ),
];

/// What `grammars/<name>.toml` records as the compiler.
pub fn name() -> String {
    format!("wasi-sdk-{WASI_SDK_VERSION}")
}

/// The pinned clang, downloading and unpacking wasi-sdk on first use.
pub fn clang(cache: &Path) -> Result<PathBuf> {
    let exe = if cfg!(windows) { "clang.exe" } else { "clang" };
    if let Some(sdk) = std::env::var_os("INTELICRAFT_WASI_SDK") {
        let clang = PathBuf::from(sdk).join("bin").join(exe);
        if !clang.is_file() {
            bail!("INTELICRAFT_WASI_SDK: {} does not exist", clang.display());
        }
        return Ok(clang);
    }
    let platform = host_platform()?;
    let (_, sha256) = ARCHIVES
        .iter()
        .find(|(name, _)| *name == platform)
        .with_context(|| format!("no pinned wasi-sdk {WASI_SDK_VERSION} for {platform}"))?;
    let top = format!("wasi-sdk-{WASI_SDK_VERSION}-{platform}");
    let dir = cache.join("wasi-sdk");
    let install = dir.join(&top);
    let clang = install.join("bin").join(exe);
    if clang.is_file() {
        return Ok(clang);
    }
    fs::create_dir_all(&dir)?;

    // Unique names, so two processes installing at once do not collide;
    // the one that renames first wins.
    let unique = std::process::id();
    let file = format!("{top}.tar.gz");
    let url =
        format!("https://github.com/WebAssembly/wasi-sdk/releases/download/{WASI_SDK_TAG}/{file}");
    let archive = dir.join(format!("{file}.{unique}.part"));
    eprintln!("downloading {url}");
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
        fs::remove_file(&archive).ok();
        bail!("downloading {url} failed");
    }
    let actual = sha256_of(&archive)?;
    if actual != *sha256 {
        fs::remove_file(&archive).ok();
        bail!("checksum mismatch for {file}: expected {sha256}, got {actual}");
    }

    let unpack = dir.join(format!("unpack-{unique}"));
    if unpack.exists() {
        fs::remove_dir_all(&unpack)?;
    }
    fs::create_dir_all(&unpack)?;
    let status = Command::new("tar")
        .arg("-xzf")
        .arg(&archive)
        .arg("-C")
        .arg(&unpack)
        .status()
        .context("running tar")?;
    fs::remove_file(&archive).ok();
    if !status.success() {
        fs::remove_dir_all(&unpack).ok();
        bail!("unpacking {file} failed");
    }
    if !install.exists() {
        // Losing the race to another process is fine: its copy is the same.
        fs::rename(unpack.join(&top), &install).ok();
    }
    fs::remove_dir_all(&unpack).ok();
    if !clang.is_file() {
        bail!("{} is missing after unpacking {file}", clang.display());
    }
    Ok(clang)
}

fn host_platform() -> Result<String> {
    let arch = match std::env::consts::ARCH {
        "x86_64" => "x86_64",
        "aarch64" => "arm64",
        other => bail!("no pinned wasi-sdk for the {other} architecture"),
    };
    let os = match std::env::consts::OS {
        "linux" => "linux",
        "macos" => "macos",
        "windows" => "windows",
        other => bail!("no pinned wasi-sdk for {other}"),
    };
    Ok(format!("{arch}-{os}"))
}

/// The sha256 of a file, lowercase hex.
pub fn sha256_of(path: &Path) -> Result<String> {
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
    Ok(hex(&hasher.finalize()))
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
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
        assert!(host_platform().is_ok());
    }
}
