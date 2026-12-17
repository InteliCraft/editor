//! `cargo xtask install-plugins [--dest DIR] [NAME...]`: builds the sample
//! plugins in `plugins/` for `wasm32-wasip2` and installs each as
//! `<dest>/<id>/{plugin.toml, plugin.wasm}`.
//!
//! The default destination is the application's plugins directory,
//! `<data dir>/intelicraft/plugins`. `test-probe` is a test fixture and is
//! only installed when named.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Context, Result, bail};
use serde::Deserialize;

const TARGET: &str = "wasm32-wasip2";
/// Packages that exist for tests and are skipped unless asked for by name.
const FIXTURES: &[&str] = &["test-probe"];

#[derive(Deserialize)]
struct Manifest {
    id: String,
}

#[derive(Deserialize)]
struct CargoManifest {
    package: CargoPackage,
}

#[derive(Deserialize)]
struct CargoPackage {
    name: String,
}

pub fn run(root: &Path, args: Vec<String>) -> Result<()> {
    let mut dest: Option<PathBuf> = None;
    let mut only = Vec::new();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--dest" => dest = Some(args.next().context("--dest needs a directory")?.into()),
            name if !name.starts_with('-') => only.push(name.to_owned()),
            other => bail!("unknown argument {other}"),
        }
    }
    let dest = match dest {
        Some(dest) => dest,
        None => default_plugins_dir()?,
    };

    let plugins = root.join("plugins");
    let status = Command::new(env!("CARGO"))
        .current_dir(&plugins)
        .args(["build", "--release", "--target", TARGET])
        .status()
        .context("running cargo build for the plugins")?;
    if !status.success() {
        bail!(
            "building the plugins failed (is the {TARGET} target installed? `rustup target add {TARGET}`)"
        );
    }

    let mut installed = 0;
    for entry in fs::read_dir(&plugins)? {
        let dir = entry?.path();
        let manifest_path = dir.join("plugin.toml");
        if !manifest_path.is_file() {
            continue;
        }
        let name = dir.file_name().unwrap().to_string_lossy().into_owned();
        let wanted = if only.is_empty() {
            !FIXTURES.contains(&name.as_str())
        } else {
            only.contains(&name)
        };
        if !wanted {
            continue;
        }
        let manifest: Manifest = toml::from_str(&fs::read_to_string(&manifest_path)?)
            .with_context(|| format!("parsing {}", manifest_path.display()))?;
        let cargo: CargoManifest = toml::from_str(&fs::read_to_string(dir.join("Cargo.toml"))?)?;
        let wasm = plugins
            .join("target")
            .join(TARGET)
            .join("release")
            .join(format!("{}.wasm", cargo.package.name.replace('-', "_")));
        if !wasm.is_file() {
            bail!("{} was not built", wasm.display());
        }
        let package = dest.join(&manifest.id);
        fs::create_dir_all(&package)?;
        fs::copy(&manifest_path, package.join("plugin.toml"))?;
        fs::copy(&wasm, package.join("plugin.wasm"))?;
        println!("installed {} → {}", manifest.id, package.display());
        installed += 1;
    }
    if installed == 0 {
        bail!("no plugin matched");
    }
    Ok(())
}

/// `<data dir>/intelicraft/plugins`, as the application reads it.
fn default_plugins_dir() -> Result<PathBuf> {
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
        .context("no data directory: pass --dest")?;
    Ok(data.join("intelicraft/plugins"))
}
