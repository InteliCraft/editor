//! `cargo xtask appimage [--binary PATH] [--out DIR] [--version V]`: packs
//! `Intelicraft-<version>-x86_64.AppImage`.
//!
//! The binary (default `target/dist/intelicraft`, built with
//! `cargo build --profile dist -p intelicraft` when missing) links only
//! glibc, libxkbcommon and libxcb; Vulkan, Wayland and fonts are the
//! system's at run time. So the AppDir carries the binary, the desktop
//! files from `packaging/linux/`, and the three libraries a minimal system
//! may lack. The AppImage excludelist leaves libxcb, libXau and libXdmcp to
//! the system, and Vulkan, Mesa and Wayland must never be bundled. The
//! binary finds its libraries through an rpath (`$ORIGIN/../lib`), not
//! `LD_LIBRARY_PATH`, which would leak into every shell and language server
//! the IDE starts.
//!
//! `appimagetool` and the static type-2 runtime (no libfuse2 needed) are
//! pinned and checked against their sha256 in `.cache/appimage/`. Build on
//! an old distribution (CI uses Ubuntu 22.04) so the glibc requirement
//! stays low.
//!
//! The AppImage carries no update information: it updates itself from the
//! signed `latest.json` of the newest release (the `self-update` crate),
//! and its desktop file asks AppImageLauncher to leave it alone.

use std::{
    env, fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Context, Result, bail};

use crate::setup_zig::sha256_of;

const APP_ID: &str = "dev.intelicraft.Intelicraft";
const APPIMAGETOOL: Pinned = Pinned {
    url: "https://github.com/AppImage/appimagetool/releases/download/1.9.1/appimagetool-x86_64.AppImage",
    file: "appimagetool-1.9.1-x86_64.AppImage",
    sha256: "ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0",
};
const RUNTIME: Pinned = Pinned {
    url: "https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64",
    file: "runtime-20251108-x86_64",
    sha256: "2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d",
};
/// The libraries bundled, by soname.
const BUNDLED: &[&str] = &[
    "libxkbcommon.so.0",
    "libxkbcommon-x11.so.0",
    "libxcb-xkb.so.1",
];

struct Pinned {
    url: &'static str,
    file: &'static str,
    sha256: &'static str,
}

pub fn run(root: &Path, args: Vec<String>) -> Result<()> {
    if env::consts::ARCH != "x86_64" {
        bail!("AppImages are built for x86_64 only");
    }
    let mut binary = root.join("target/dist/intelicraft");
    let mut out = root.join("target/appimage");
    let mut version = env!("CARGO_PKG_VERSION").to_owned();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--binary" => binary = args.next().context("--binary needs a path")?.into(),
            "--out" => out = args.next().context("--out needs a directory")?.into(),
            // A release candidate's file name: `--version 0.1.0-rc.1`.
            "--version" => version = args.next().context("--version needs a version")?,
            other => bail!(
                "unknown argument {other} \
                 (cargo xtask appimage [--binary PATH] [--out DIR] [--version V])"
            ),
        }
    }
    // appimagetool runs inside `out`, so relative paths would point
    // elsewhere there.
    let cwd = env::current_dir()?;
    let (binary, out) = (cwd.join(binary), cwd.join(out));
    fs::create_dir_all(&out)?;
    if !binary.is_file() {
        println!("building the dist binary");
        run_command(
            Command::new(env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
                .args(["build", "--profile", "dist", "-p", "intelicraft"])
                .current_dir(root),
        )?;
    }
    let cache = root.join(".cache/appimage");
    let tool = fetch(&cache, &APPIMAGETOOL)?;
    let runtime = fetch(&cache, &RUNTIME)?;

    let appdir = out.join("AppDir");
    if appdir.exists() {
        fs::remove_dir_all(&appdir)?;
    }
    lay_out(root, &binary, &appdir)?;

    let name = format!("Intelicraft-{version}-x86_64.AppImage");
    let image = out.join(&name);
    fs::remove_file(&image).ok();
    run_command(
        Command::new(&tool)
            .arg("--runtime-file")
            .arg(&runtime)
            .arg(&appdir)
            .arg(&image)
            .current_dir(&out)
            .env("ARCH", "x86_64")
            // No FUSE needed to run appimagetool itself (CI containers).
            .env("APPIMAGE_EXTRACT_AND_RUN", "1")
            // appimagetool is an AppImage too. Where AppImageLauncher is
            // installed it starts every AppImage, and fails to under
            // `cargo run`; this makes it step aside.
            .env("APPIMAGELAUNCHER_DISABLE", "1"),
    )?;
    println!("packed {}", image.display());
    Ok(())
}

/// The AppDir: binary with its rpath, bundled libraries, desktop file,
/// metainfo and icons.
fn lay_out(root: &Path, binary: &Path, appdir: &Path) -> Result<()> {
    let linux = root.join("packaging/linux");
    let bin = appdir.join("usr/bin");
    let lib = appdir.join("usr/lib");
    let share = appdir.join("usr/share");
    for dir in [&bin, &lib] {
        fs::create_dir_all(dir)?;
    }
    let exe = bin.join("intelicraft");
    fs::copy(binary, &exe).with_context(|| format!("copying {}", binary.display()))?;
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o755))?;
    run_command(
        Command::new("patchelf")
            .args(["--set-rpath", "$ORIGIN/../lib"])
            .arg(&exe),
    )?;

    let linked = linked_libraries(&exe)?;
    for soname in BUNDLED {
        let path = linked
            .iter()
            .find(|(name, _)| name == soname)
            .map(|(_, path)| path)
            .with_context(|| format!("the binary does not link {soname}; update BUNDLED"))?;
        let bundled = lib.join(soname);
        fs::copy(path, &bundled).with_context(|| format!("copying {}", path.display()))?;
        fs::set_permissions(&bundled, fs::Permissions::from_mode(0o644))?;
        // RUNPATH does not reach a library's own dependencies: each bundled
        // library looks next to itself (libxkbcommon-x11 needs libxcb-xkb).
        run_command(
            Command::new("patchelf")
                .args(["--set-rpath", "$ORIGIN"])
                .arg(&bundled),
        )?;
    }

    let desktop = format!("{APP_ID}.desktop");
    let metainfo = format!("{APP_ID}.metainfo.xml");
    copy(
        &linux.join(&desktop),
        &share.join("applications").join(&desktop),
    )?;
    copy(
        &linux.join(&metainfo),
        &share.join("metainfo").join(&metainfo),
    )?;
    let icons = linux.join("icons");
    copy(
        &icons.join(format!("{APP_ID}.svg")),
        &share.join(format!("icons/hicolor/scalable/apps/{APP_ID}.svg")),
    )?;
    for size in [128, 256, 512] {
        copy(
            &icons.join(format!("{APP_ID}-{size}.png")),
            &share.join(format!("icons/hicolor/{size}x{size}/apps/{APP_ID}.png")),
        )?;
    }
    // appimagetool reads the desktop file and icon from the AppDir root.
    copy(&linux.join(&desktop), &appdir.join(&desktop))?;
    copy(
        &icons.join(format!("{APP_ID}-256.png")),
        &appdir.join(format!("{APP_ID}.png")),
    )?;
    symlink(format!("{APP_ID}.png"), appdir.join(".DirIcon"))?;
    symlink("usr/bin/intelicraft", appdir.join("AppRun"))?;
    Ok(())
}

/// `(soname, path)` of the libraries `ldd` resolves for `binary`.
fn linked_libraries(binary: &Path) -> Result<Vec<(String, PathBuf)>> {
    let output = Command::new("ldd")
        .arg(binary)
        .output()
        .context("running ldd")?;
    if !output.status.success() {
        bail!("ldd {} failed", binary.display());
    }
    Ok(parse_ldd(&String::from_utf8_lossy(&output.stdout)))
}

fn parse_ldd(text: &str) -> Vec<(String, PathBuf)> {
    text.lines()
        .filter_map(|line| {
            let (name, rest) = line.trim().split_once(" => ")?;
            let path = rest.split_whitespace().next()?;
            path.starts_with('/')
                .then(|| (name.to_owned(), PathBuf::from(path)))
        })
        .collect()
}

fn copy(from: &Path, to: &Path) -> Result<()> {
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::copy(from, to).with_context(|| format!("copying {}", from.display()))?;
    Ok(())
}

/// The pinned file in `cache`, downloaded and checked when missing.
fn fetch(cache: &Path, pinned: &Pinned) -> Result<PathBuf> {
    let path = cache.join(pinned.file);
    if path.is_file() && sha256_of(&path)? == pinned.sha256 {
        return Ok(path);
    }
    fs::create_dir_all(cache)?;
    println!("downloading {}", pinned.url);
    run_command(
        Command::new("curl")
            .args([
                "--fail",
                "--location",
                "--silent",
                "--show-error",
                "--output",
            ])
            .arg(&path)
            .arg(pinned.url),
    )?;
    let actual = sha256_of(&path)?;
    if actual != pinned.sha256 {
        fs::remove_file(&path).ok();
        bail!(
            "checksum mismatch for {}: expected {}, got {actual}",
            pinned.file,
            pinned.sha256
        );
    }
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755))?;
    Ok(path)
}

fn run_command(command: &mut Command) -> Result<()> {
    let status = command
        .status()
        .with_context(|| format!("running {:?}", command.get_program()))?;
    if !status.success() {
        bail!("{:?} failed ({status})", command.get_program());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_resolved_libraries_from_ldd() {
        let text = "\tlinux-vdso.so.1 (0x00007ffd)\n\
                    \tlibxkbcommon.so.0 => /usr/lib/libxkbcommon.so.0 (0x00007f01)\n\
                    \tlibmissing.so.1 => not found\n\
                    \t/lib64/ld-linux-x86-64.so.2 (0x00007f02)\n";
        assert_eq!(
            parse_ldd(text),
            [(
                "libxkbcommon.so.0".to_owned(),
                PathBuf::from("/usr/lib/libxkbcommon.so.0")
            )]
        );
    }
}
