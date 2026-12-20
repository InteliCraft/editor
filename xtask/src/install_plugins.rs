//! `cargo xtask install-plugins [--dest DIR] [NAME...]`: builds the sample
//! plugins in `plugins/` and installs each as the package directory
//! `<dest>/<id>/`, the way `cargo xtask plugin-pack` lays a package out:
//! the manifest, the component of a plugin with code (built for
//! `wasm32-wasip2`), the grammars the manifest declares (built from their
//! repository with the pinned wasi-sdk, see `plugin-pack`) and the
//! package's other directories. A plugin without code needs no cargo
//! build.
//!
//! The default destination is the application's plugins directory,
//! `<data dir>/intelicraft/plugins`. `test-probe`, `queries-probe`,
//! `compat-v01` and `compat-v02` are test fixtures and are only installed
//! when named.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Context, Result, bail};
use plugin_pack::package::{
    Manifest, Package, WASM_TARGET as TARGET, cargo_package_name, component_path,
};

/// Packages that exist for tests and are skipped unless asked for by name.
const FIXTURES: &[&str] = &["test-probe", "queries-probe", "compat-v01", "compat-v02"];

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
    let mut wanted = Vec::new();
    for entry in fs::read_dir(&plugins)? {
        let dir = entry?.path();
        let manifest_path = dir.join("plugin.toml");
        if !manifest_path.is_file() {
            continue;
        }
        let name = dir.file_name().unwrap().to_string_lossy().into_owned();
        let selected = if only.is_empty() {
            !FIXTURES.contains(&name.as_str())
        } else {
            only.contains(&name)
        };
        if !selected {
            continue;
        }
        let manifest = Manifest::read(&dir)?;
        wanted.push((dir, manifest));
    }
    if wanted.is_empty() {
        bail!("no plugin matched");
    }

    // Only plugins with code need the wasm build.
    if wanted
        .iter()
        .any(|(_, manifest)| manifest.component.is_some())
    {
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
    }

    let cache = root.join(".cache");
    for (dir, manifest) in wanted {
        let component = match &manifest.component {
            Some(_) => {
                let package = cargo_package_name(&dir.join("Cargo.toml"))?;
                Some(component_path(&plugins.join("target"), &package))
            }
            None => None,
        };
        // Every directory of the plugin but its sources goes along, as a
        // development install always did.
        let mut include = Vec::new();
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if entry.path().is_dir() && !["src", "target", "grammars"].contains(&name.as_str()) {
                include.push(name);
            }
        }
        let package = Package::collect(&dir, component.as_deref(), &include, &cache)
            .with_context(|| format!("packing {}", manifest.id))?;
        let dest = dest.join(&manifest.id);
        package.write_dir(&dest)?;
        println!("installed {} → {}", manifest.id, dest.display());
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
