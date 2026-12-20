//! `cargo xtask plugin-pack <plugin-dir> [--out DIR] [--include PATH]...`:
//! packs a plugin as the marketplace does, into `<out>/<id>-<version>.zip`
//! (`out` defaults to the current directory).
//!
//! - A plugin with code (a `component` in `plugin.toml` and a `Cargo.toml`
//!   next to it) is built for `wasm32-wasip2` in release mode.
//! - Every `[grammars.<name>]` is fetched at its commit, checked for an
//!   allowed licence (MIT, Apache-2.0, BSD-2-Clause, BSD-3-Clause, ISC,
//!   Zlib, Unlicense) and compiled to `grammars/<name>.wasm` with the
//!   pinned wasi-sdk, downloaded into `.cache/wasi-sdk/` on first use.
//! - `README.md`, `icon.svg` and the files the manifest declares are
//!   packed; `--include` adds more files or directories.
//!
//! The publish action (`InteliCraft/actions/publish`) produces the same
//! zip in CI. The code is the `plugin-pack` crate.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use plugin_pack::{Package, build_component};

pub fn run(root: &Path, args: Vec<String>) -> Result<()> {
    let mut plugin_dir: Option<PathBuf> = None;
    let mut out = PathBuf::from(".");
    let mut include = Vec::new();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--out" => out = args.next().context("--out needs a directory")?.into(),
            "--include" => include.push(args.next().context("--include needs a path")?),
            dir if !dir.starts_with('-') && plugin_dir.is_none() => plugin_dir = Some(dir.into()),
            other => bail!("unknown argument {other}"),
        }
    }
    let plugin_dir = plugin_dir
        .context("usage: cargo xtask plugin-pack <plugin-dir> [--out DIR] [--include PATH]...")?;
    let zip = pack(&plugin_dir, &include, &root.join(".cache"), &out)?;
    println!("packed {}", zip.display());
    Ok(())
}

/// Builds and packs the plugin in `plugin_dir` into `out`.
pub fn pack(plugin_dir: &Path, include: &[String], cache: &Path, out: &Path) -> Result<PathBuf> {
    let component = build_component(plugin_dir)?;
    let package = Package::collect(plugin_dir, component.as_deref(), include, cache)?;
    for grammar in &package.grammars {
        println!("grammar {}: {}", grammar.name, grammar.licence);
    }
    package.write_zip(out)
}
