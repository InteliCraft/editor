//! `cargo xtask setup-tools [NAME...]`: installs the pinned external tools
//! Intelicraft drives (debug adapters, the TypeScript server) into
//! `.cache/tools/<name>/<version>`, with `.cache/tools/<name>/current`
//! pointing at the installed version.
//!
//! The table lives in the `toolchain` crate, which the application installs
//! from too, so versions and checksums cannot drift. Every archive is
//! checked against its sha256 before it is unpacked; npm tools install with
//! `npm ci` from their committed lockfile under `tools/<name>/`.

use std::path::Path;

use anyhow::{Result, bail};
use toolchain::{Source, TOOLS, Tool};

pub fn run(root: &Path, names: &[String]) -> Result<()> {
    for name in names {
        if toolchain::tool(name).is_none() {
            bail!("unknown tool {name}; known: {}", known());
        }
    }
    let platform = toolchain::host_platform()?;
    let tools_root = root.join(".cache/tools");
    for tool in TOOLS
        .iter()
        .filter(|tool| names.is_empty() || names.iter().any(|n| n == tool.name))
    {
        install(tool, &tools_root, &platform)?;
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

fn install(tool: &Tool, root: &Path, platform: &str) -> Result<()> {
    let dest = root.join(tool.name).join(tool.version);
    if dest.join(".installed").is_file() {
        toolchain::install(tool, root)?;
        println!("{} {} already installed", tool.name, tool.version);
        return Ok(());
    }
    match tool.source {
        Source::Archive { .. } => match tool.download_for(platform) {
            Some(download) => println!("downloading {}", download.url),
            None => {
                println!("{}: no pinned download for {platform}, skipped", tool.name);
                return Ok(());
            }
        },
        Source::Npm { .. } => println!("npm ci {} {}", tool.name, tool.version),
    }
    let dest = toolchain::install(tool, root)?;
    println!(
        "installed {} {} at {}",
        tool.name,
        tool.version,
        dest.display()
    );
    Ok(())
}
