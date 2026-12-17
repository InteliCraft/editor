//! `cargo xtask visual-diff`: render every scene with the headless snapshot
//! renderer and compare it with the IntelliJ reference capture.
//!
//! Outputs go to `tests/visual/actual/` and, for compared scenes,
//! `tests/visual/diff/` (differing pixels in red over a dimmed copy of the
//! reference). `--update` copies the actual renders over the references,
//! which is only for scenes whose reference is our own render.

use std::{fs, path::Path, process::Command};

use anyhow::{Context, Result, bail};
use image::{Rgba, RgbaImage};
use serde::Deserialize;

#[derive(Deserialize)]
struct SceneFile {
    defaults: Defaults,
    scene: Vec<Scene>,
}

#[derive(Deserialize)]
struct Defaults {
    tolerance: u8,
    threshold: f64,
    /// Device pixels per logical pixel of the reference captures.
    scale: f32,
}

#[derive(Deserialize)]
struct Scene {
    name: String,
    size: String,
    themes: Vec<String>,
    tolerance: Option<u8>,
    threshold: Option<f64>,
    scale: Option<f32>,
}

struct Comparison {
    differing: u64,
    total: u64,
    diff: RgbaImage,
}

pub fn run(root: &Path, args: Vec<String>) -> Result<()> {
    let mut only: Option<String> = None;
    let mut update = false;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--scene" => only = Some(args.next().context("--scene needs a name")?),
            "--update" => update = true,
            other => bail!("unknown argument {other}"),
        }
    }

    let visual = root.join("tests/visual");
    let config: SceneFile = toml::from_str(&fs::read_to_string(visual.join("scenes.toml"))?)
        .context("parsing tests/visual/scenes.toml")?;
    for dir in ["actual", "diff"] {
        fs::create_dir_all(visual.join(dir))?;
    }

    build_snapshot(root)?;
    let mut failures = Vec::new();
    for scene in &config.scene {
        if only.as_ref().is_some_and(|name| name != &scene.name) {
            continue;
        }
        for theme in &scene.themes {
            let file = format!("{}-{theme}.png", scene.name);
            let actual = visual.join("actual").join(&file);
            let scale = scene.scale.unwrap_or(config.defaults.scale);
            render(root, scene, theme, scale, &actual)?;
            let reference = visual.join("reference").join(&file);
            if update {
                fs::copy(&actual, &reference)?;
                println!("updated   {file}");
                continue;
            }
            if !reference.exists() {
                println!("rendered  {file} (no reference)");
                continue;
            }
            let tolerance = scene.tolerance.unwrap_or(config.defaults.tolerance);
            let threshold = scene.threshold.unwrap_or(config.defaults.threshold);
            let comparison = compare(&load(&reference)?, &load(&actual)?, tolerance)
                .with_context(|| format!("comparing {file}"))?;
            comparison.diff.save(visual.join("diff").join(&file))?;
            let fraction = comparison.differing as f64 / comparison.total as f64;
            let verdict = if fraction <= threshold { "ok" } else { "FAIL" };
            println!(
                "{verdict:<9} {file}: {:.3}% differing (limit {:.3}%)",
                fraction * 100.,
                threshold * 100.
            );
            if fraction > threshold {
                failures.push(file);
            }
        }
    }
    if !failures.is_empty() {
        bail!(
            "{} scene(s) over threshold: {}",
            failures.len(),
            failures.join(", ")
        );
    }
    Ok(())
}

fn build_snapshot(root: &Path) -> Result<()> {
    let status = Command::new(env!("CARGO"))
        .current_dir(root)
        .args(["build", "--quiet", "-p", "snapshot"])
        .status()?;
    if !status.success() {
        bail!("building snapshot failed");
    }
    Ok(())
}

fn render(root: &Path, scene: &Scene, theme: &str, scale: f32, out: &Path) -> Result<()> {
    let binary = root.join("target/debug/snapshot");
    let status = Command::new(binary)
        .current_dir(root)
        .arg(&scene.name)
        .arg(out)
        .args(["--theme", theme, "--size", &scene.size])
        .args(["--scale", &scale.to_string()])
        .status()
        .context("running snapshot")?;
    if !status.success() {
        bail!("snapshot failed for {} ({theme})", scene.name);
    }
    Ok(())
}

fn load(path: &Path) -> Result<RgbaImage> {
    Ok(image::open(path)
        .with_context(|| format!("opening {}", path.display()))?
        .to_rgba8())
}

fn compare(reference: &RgbaImage, actual: &RgbaImage, tolerance: u8) -> Result<Comparison> {
    if reference.dimensions() != actual.dimensions() {
        bail!(
            "size mismatch: reference {:?}, actual {:?}",
            reference.dimensions(),
            actual.dimensions()
        );
    }
    let mut diff = RgbaImage::new(reference.width(), reference.height());
    let mut differing = 0;
    for (x, y, expected) in reference.enumerate_pixels() {
        let got = actual.get_pixel(x, y);
        let equal = expected
            .0
            .iter()
            .zip(got.0.iter())
            .all(|(a, b)| a.abs_diff(*b) <= tolerance);
        let pixel = if equal {
            let [r, g, b, _] = expected.0;
            Rgba([r / 3, g / 3, b / 3, 255])
        } else {
            differing += 1;
            Rgba([255, 0, 64, 255])
        };
        diff.put_pixel(x, y, pixel);
    }
    Ok(Comparison {
        differing,
        total: u64::from(reference.width()) * u64::from(reference.height()),
        diff,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_images_have_no_differences() {
        let image = RgbaImage::from_pixel(4, 3, Rgba([10, 20, 30, 255]));
        let comparison = compare(&image, &image, 0).unwrap();
        assert_eq!(comparison.differing, 0);
        assert_eq!(comparison.total, 12);
    }

    #[test]
    fn differences_within_tolerance_are_equal() {
        let reference = RgbaImage::from_pixel(2, 2, Rgba([100, 100, 100, 255]));
        let mut actual = reference.clone();
        actual.put_pixel(0, 0, Rgba([108, 100, 100, 255]));
        actual.put_pixel(1, 1, Rgba([140, 100, 100, 255]));
        let comparison = compare(&reference, &actual, 10).unwrap();
        assert_eq!(comparison.differing, 1);
        assert_eq!(*comparison.diff.get_pixel(1, 1), Rgba([255, 0, 64, 255]));
    }

    #[test]
    fn size_mismatch_is_an_error() {
        let a = RgbaImage::new(2, 2);
        let b = RgbaImage::new(3, 2);
        assert!(compare(&a, &b, 0).is_err());
    }
}
