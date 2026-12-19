//! `cargo xtask install-plugins [--dest DIR] [NAME...]`: builds the sample
//! plugins in `plugins/` for `wasm32-wasip2` and installs each as
//! `<dest>/<id>/{plugin.toml, plugin.wasm}`, plus the package's other
//! directories (such as `lang-xml/grammar/`). A plugin without code (a
//! manifest without `component`, and no `Cargo.toml`) is not built: its
//! manifest and directories are copied as they are.
//!
//! The default destination is the application's plugins directory,
//! `<data dir>/intelicraft/plugins`. `test-probe`, `compat-v01` and `compat-v02` are test
//! fixtures and are only installed when named.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Context, Result, bail};
use serde::Deserialize;

const TARGET: &str = "wasm32-wasip2";
/// Packages that exist for tests and are skipped unless asked for by name.
const FIXTURES: &[&str] = &["test-probe", "compat-v01", "compat-v02"];

#[derive(Deserialize)]
struct Manifest {
    id: String,
    #[serde(default)]
    component: Option<String>,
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
        let manifest: Manifest = toml::from_str(&fs::read_to_string(&manifest_path)?)
            .with_context(|| format!("parsing {}", manifest_path.display()))?;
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

    for (dir, manifest) in wanted {
        let package = dest.join(&manifest.id);
        fs::create_dir_all(&package)?;
        fs::copy(dir.join("plugin.toml"), package.join("plugin.toml"))?;
        if let Some(component) = &manifest.component {
            let cargo: CargoManifest =
                toml::from_str(&fs::read_to_string(dir.join("Cargo.toml"))?)?;
            let wasm = plugins
                .join("target")
                .join(TARGET)
                .join("release")
                .join(format!("{}.wasm", cargo.package.name.replace('-', "_")));
            if !wasm.is_file() {
                bail!("{} was not built", wasm.display());
            }
            fs::copy(&wasm, package.join(component))?;
        }
        for entry in fs::read_dir(&dir)? {
            let path = entry?.path();
            if path.is_dir() && path.file_name().is_some_and(|name| name != "src") {
                copy_dir(&path, &package.join(path.file_name().unwrap()))?;
            }
        }
        println!("installed {} → {}", manifest.id, package.display());
    }
    Ok(())
}

/// Copies the files of `from` into `to`, recursively.
fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let path = entry?.path();
        let target = to.join(path.file_name().unwrap());
        if path.is_dir() {
            copy_dir(&path, &target)?;
        } else {
            fs::copy(&path, &target)?;
        }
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
