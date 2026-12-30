//! Repository automation. Run with `cargo xtask <command>`.
//!
//! `import-ij` copies the IntelliJ Community data Intelicraft renders from
//! (themes, color schemes, New UI icons, keymaps, fonts) at one pinned commit.
//! The data stays Apache-2.0 (fonts OFL-1.1); `NOTICE` records the commit.

use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Context, Result, bail};

mod appimage;
mod install_plugins;
mod plugin_pack;
mod progress;
mod setup_tools;
mod setup_zig;
mod visual_diff;

/// The intellij-community commit every imported file comes from.
const IJ_COMMIT: &str = "9c02fc96fb332d690f5827141cf5bcccb4fbc327";
const IJ_REPO: &str = "https://github.com/JetBrains/intellij-community.git";

/// Upstream path → destination below `assets/`.
const IMPORTS: &[(&str, &str)] = &[
    ("LICENSE.txt", "ij/LICENSE.txt"),
    ("NOTICE.txt", "ij/NOTICE.txt"),
    (
        "platform/platform-resources/src/themes/darcula.theme.json",
        "ij/themes/darcula.theme.json",
    ),
    (
        "platform/platform-resources/src/themes/intellijlaf.theme.json",
        "ij/themes/intellijlaf.theme.json",
    ),
    (
        "platform/platform-resources/src/themes/islands",
        "ij/themes/islands",
    ),
    (
        "platform/platform-resources/src/themes/expUI",
        "ij/themes/expUI",
    ),
    (
        "platform/platform-resources/src/themes/metadata",
        "ij/themes/metadata",
    ),
    (
        "platform/platform-resources/src/DefaultColorSchemesManager.xml",
        "ij/schemes/DefaultColorSchemesManager.xml",
    ),
    (
        "platform/platform-resources/src/keymaps/$default.xml",
        "ij/keymaps/$default.xml",
    ),
    (
        "platform/platform-resources/src/keymaps/Default for XWin.xml",
        "ij/keymaps/Default for XWin.xml",
    ),
    (
        "platform/platform-resources/src/keymaps/Default for GNOME.xml",
        "ij/keymaps/Default for GNOME.xml",
    ),
    (
        "platform/platform-resources/src/keymaps/Default for KDE.xml",
        "ij/keymaps/Default for KDE.xml",
    ),
    ("platform/icons/src/expui", "ij/icons/expui"),
    (
        "platform/icons/src/PlatformIconMappings.json",
        "ij/icons/PlatformIconMappings.json",
    ),
    // The Terminal tool window's icon is the terminal plugin's own. After
    // the expui import, which replaces the folder.
    (
        "plugins/terminal/resources/icons/expui/toolwindow",
        "ij/icons/expui/terminal",
    ),
    (
        "platform/jewel/int-ui/int-ui-standalone/src/main/resources/fonts",
        "fonts",
    ),
];

fn main() -> Result<()> {
    let command = env::args().nth(1).unwrap_or_default();
    match command.as_str() {
        "import-ij" => import_ij(),
        "setup-zig" => setup_zig::run(&workspace_root()),
        "appimage" => appimage::run(&workspace_root(), env::args().skip(2).collect()),
        "setup-tools" => {
            setup_tools::run(&workspace_root(), &env::args().skip(2).collect::<Vec<_>>())
        }
        "install-plugins" => install_plugins::run(&workspace_root(), env::args().skip(2).collect()),
        "plugin-pack" => plugin_pack::run(&workspace_root(), env::args().skip(2).collect()),
        "visual-diff" => visual_diff::run(&workspace_root(), env::args().skip(2).collect()),
        "progress" => progress::run(&workspace_root(), env::args().skip(2).collect()),
        _ => bail!(
            "usage: cargo xtask <import-ij | setup-zig | appimage [--binary PATH] [--out DIR] [--version V] | setup-tools [NAME...] | install-plugins [--dest DIR] [NAME...] | plugin-pack <plugin-dir> [--out DIR] [--include PATH]... | visual-diff [--scene NAME] [--update] | progress [--check]>"
        ),
    }
}

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask lives in the workspace root")
        .to_path_buf()
}

fn git(dir: &Path, args: &[&str]) -> Result<()> {
    let status = Command::new("git")
        .current_dir(dir)
        .args(args)
        .status()
        .with_context(|| format!("running git {args:?}"))?;
    if !status.success() {
        bail!("git {args:?} failed with {status}");
    }
    Ok(())
}

/// Fetch only the pinned commit and only the imported paths.
fn checkout(cache: &Path) -> Result<()> {
    if !cache.join(".git").exists() {
        fs::create_dir_all(cache)?;
        git(cache, &["init", "--quiet"])?;
        git(cache, &["remote", "add", "origin", IJ_REPO])?;
        git(cache, &["config", "core.sparseCheckout", "true"])?;
    }
    let mut sparse = vec!["sparse-checkout", "set", "--no-cone"];
    let patterns: Vec<String> = IMPORTS.iter().map(|(from, _)| format!("/{from}")).collect();
    sparse.extend(patterns.iter().map(String::as_str));
    git(cache, &sparse)?;
    git(
        cache,
        &[
            "fetch",
            "--quiet",
            "--depth=1",
            "--filter=blob:none",
            "origin",
            IJ_COMMIT,
        ],
    )?;
    git(cache, &["checkout", "--quiet", "--force", IJ_COMMIT])
}

fn copy_recursive(from: &Path, to: &Path) -> Result<usize> {
    if from.is_file() {
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(from, to).with_context(|| format!("copying {}", from.display()))?;
        return Ok(1);
    }
    let mut count = 0;
    for entry in fs::read_dir(from).with_context(|| format!("reading {}", from.display()))? {
        let entry = entry?;
        count += copy_recursive(&entry.path(), &to.join(entry.file_name()))?;
    }
    Ok(count)
}

fn import_ij() -> Result<()> {
    let root = workspace_root();
    let cache = root.join(".cache/intellij-community");
    checkout(&cache)?;

    let assets = root.join("assets");
    for (from, to) in IMPORTS {
        let destination = assets.join(to);
        if destination.exists() && destination.is_dir() {
            fs::remove_dir_all(&destination)?;
        }
        let count = copy_recursive(&cache.join(from), &destination)?;
        println!("{count:>6} files  {from} → assets/{to}");
    }
    fs::write(assets.join("ij/COMMIT"), format!("{IJ_COMMIT}\n"))?;
    Ok(())
}
