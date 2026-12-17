//! The Cargo packages of a project, from `cargo metadata`, and the run
//! configurations the Rust plugin creates for them.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};
use futures::StreamExt as _;
use serde::Deserialize;

use crate::config::{CargoCommand, CargoSettings, CargoTarget, RunConfiguration};

/// What kind of target a Cargo target is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TargetKind {
    Bin,
    Lib,
    Test,
    Example,
    Bench,
    /// Build scripts and anything else.
    Other,
}

/// One target of a package.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TargetInfo {
    name: String,
    kind: TargetKind,
    src_path: PathBuf,
}

impl TargetInfo {
    /// The target name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The target kind.
    pub fn kind(&self) -> TargetKind {
        self.kind
    }

    /// The crate root file.
    pub fn src_path(&self) -> &Path {
        &self.src_path
    }

    /// The selector of this target on a Cargo command line.
    pub fn cargo_target(&self) -> Option<CargoTarget> {
        let name = self.name.clone();
        match self.kind {
            TargetKind::Bin => Some(CargoTarget::Bin(name)),
            TargetKind::Lib => Some(CargoTarget::Lib),
            TargetKind::Test => Some(CargoTarget::Test(name)),
            TargetKind::Example => Some(CargoTarget::Example(name)),
            TargetKind::Bench => Some(CargoTarget::Bench(name)),
            TargetKind::Other => None,
        }
    }
}

/// One package of the workspace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackageInfo {
    name: String,
    targets: Vec<TargetInfo>,
}

impl PackageInfo {
    /// The package name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Its targets, in manifest order.
    pub fn targets(&self) -> &[TargetInfo] {
        &self.targets
    }
}

/// The workspace's own packages (`--no-deps`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CargoWorkspace {
    packages: Vec<PackageInfo>,
}

#[derive(Deserialize)]
struct RawMetadata {
    packages: Vec<RawPackage>,
}

#[derive(Deserialize)]
struct RawPackage {
    name: String,
    targets: Vec<RawTarget>,
}

#[derive(Deserialize)]
struct RawTarget {
    name: String,
    kind: Vec<String>,
    src_path: PathBuf,
}

fn target_kind(kinds: &[String]) -> TargetKind {
    let has = |kind: &str| kinds.iter().any(|k| k == kind);
    if has("bin") {
        TargetKind::Bin
    } else if has("test") {
        TargetKind::Test
    } else if has("example") {
        TargetKind::Example
    } else if has("bench") {
        TargetKind::Bench
    } else if kinds.iter().any(|k| {
        matches!(
            k.as_str(),
            "lib" | "rlib" | "dylib" | "cdylib" | "staticlib" | "proc-macro"
        )
    }) {
        TargetKind::Lib
    } else {
        TargetKind::Other
    }
}

impl CargoWorkspace {
    /// Parses `cargo metadata --format-version 1` output.
    pub fn parse(json: &[u8]) -> Result<Self> {
        let raw: RawMetadata =
            serde_json::from_slice(json).context("parsing the cargo metadata output")?;
        Ok(Self {
            packages: raw
                .packages
                .into_iter()
                .map(|package| PackageInfo {
                    name: package.name,
                    targets: package
                        .targets
                        .into_iter()
                        .map(|target| TargetInfo {
                            kind: target_kind(&target.kind),
                            name: target.name,
                            src_path: target.src_path,
                        })
                        .collect(),
                })
                .collect(),
        })
    }

    /// The packages.
    pub fn packages(&self) -> &[PackageInfo] {
        &self.packages
    }

    /// The default configurations, as the Rust plugin creates them: "Run
    /// <bin>" for each binary, then "Test <package>" for each package.
    pub fn default_configurations(&self) -> Vec<RunConfiguration> {
        let mut runs = Vec::new();
        let mut tests = Vec::new();
        for package in &self.packages {
            for target in package.targets.iter().filter(|t| t.kind == TargetKind::Bin) {
                runs.push(RunConfiguration::cargo(
                    format!("Run {}", target.name),
                    CargoSettings::new(CargoCommand::Run)
                        .package(&package.name)
                        .target(CargoTarget::Bin(target.name.clone())),
                ));
            }
            tests.push(RunConfiguration::cargo(
                format!("Test {}", package.name),
                CargoSettings::new(CargoCommand::Test).package(&package.name),
            ));
        }
        runs.extend(tests);
        runs
    }

    /// The package and target whose sources hold `file`, and the module
    /// path of `file` inside that target (`foo::bar` for `src/foo/bar.rs`).
    pub fn locate(&self, file: &Path) -> Option<(&PackageInfo, &TargetInfo, Vec<String>)> {
        let mut best: Option<(&PackageInfo, &TargetInfo, usize)> = None;
        for package in &self.packages {
            for target in &package.targets {
                if target.kind == TargetKind::Other {
                    continue;
                }
                let Some(dir) = target.src_path.parent() else {
                    continue;
                };
                let exact = target.src_path == file;
                if !exact && !file.starts_with(dir) {
                    continue;
                }
                // The crate root itself wins; otherwise the deepest root
                // directory, and a library over binaries sharing `src/`.
                let mut score = dir.components().count() * 4;
                if exact {
                    score += 1000;
                } else if target.kind == TargetKind::Lib {
                    score += 2;
                } else if target.kind == TargetKind::Bin {
                    score += 1;
                }
                if best.is_none_or(|(_, _, s)| score > s) {
                    best = Some((package, target, score));
                }
            }
        }
        let (package, target, _) = best?;
        Some((package, target, module_path(&target.src_path, file)))
    }
}

/// The module path of `file` in the crate rooted at `root`.
fn module_path(root: &Path, file: &Path) -> Vec<String> {
    if root == file {
        return Vec::new();
    }
    let Some(relative) = root.parent().and_then(|dir| file.strip_prefix(dir).ok()) else {
        return Vec::new();
    };
    let mut parts: Vec<String> = relative
        .with_extension("")
        .components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect();
    if parts.last().is_some_and(|last| last == "mod") {
        parts.pop();
    }
    parts
}

/// Runs `cargo metadata --format-version 1 --no-deps` in `root`.
pub async fn cargo_metadata(root: PathBuf) -> Result<CargoWorkspace> {
    let spec = process::Spec::new("cargo")
        .args(["metadata", "--format-version", "1", "--no-deps"])
        .cwd(root);
    let mut streaming = process::stream(&spec)?;
    let io = std::mem::replace(&mut streaming.io, Box::pin(async {}));
    let output = streaming.output.clone();
    let collect = async move {
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let mut exit = None;
        let mut output = std::pin::pin!(output);
        while let Some(event) = output.next().await {
            match event {
                process::Output::Stdout(bytes) => stdout.extend(bytes),
                process::Output::Stderr(bytes) => stderr.extend(bytes),
                process::Output::Exited(code) => {
                    exit = Some(code);
                    break;
                }
            }
        }
        (stdout, stderr, exit)
    };
    let ((), (stdout, stderr, exit)) = futures::join!(io, collect);
    drop(streaming);
    if exit != Some(Some(0)) {
        bail!(
            "cargo metadata failed: {}",
            String::from_utf8_lossy(&stderr).trim()
        );
    }
    CargoWorkspace::parse(&stdout)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = include_str!("../tests/fixtures/metadata.json");

    #[test]
    fn metadata_becomes_default_configurations() {
        let workspace = CargoWorkspace::parse(FIXTURE.as_bytes()).unwrap();
        assert_eq!(workspace.packages().len(), 2);
        let names: Vec<_> = workspace
            .default_configurations()
            .into_iter()
            .map(|config| (config.name.clone(), config.spec(Path::new("/w")).display()))
            .collect();
        assert_eq!(
            names,
            [
                (
                    "Run inventory".to_owned(),
                    "cargo run --package inventory --bin inventory".to_owned()
                ),
                (
                    "Run inventory-cli".to_owned(),
                    "cargo run --package inventory --bin inventory-cli".to_owned()
                ),
                (
                    "Test inventory".to_owned(),
                    "cargo test --package inventory".to_owned()
                ),
                (
                    "Test store".to_owned(),
                    "cargo test --package store".to_owned()
                ),
            ]
        );
    }

    #[test]
    fn files_map_to_targets_and_modules() {
        let workspace = CargoWorkspace::parse(FIXTURE.as_bytes()).unwrap();
        let locate = |path: &str| {
            let (package, target, module) = workspace.locate(Path::new(path)).unwrap();
            (
                package.name().to_owned(),
                target.cargo_target(),
                module.join("::"),
            )
        };
        assert_eq!(
            locate("/w/src/main.rs"),
            (
                "inventory".into(),
                Some(CargoTarget::Bin("inventory".into())),
                String::new()
            )
        );
        assert_eq!(
            locate("/w/src/store/mod.rs"),
            ("inventory".into(), Some(CargoTarget::Lib), "store".into())
        );
        assert_eq!(
            locate("/w/src/bin/cli/args.rs"),
            (
                "inventory".into(),
                Some(CargoTarget::Bin("inventory-cli".into())),
                "args".into()
            )
        );
        assert_eq!(
            locate("/w/tests/smoke.rs"),
            (
                "inventory".into(),
                Some(CargoTarget::Test("smoke".into())),
                String::new()
            )
        );
        assert_eq!(
            locate("/w/store/src/codec.rs"),
            ("store".into(), Some(CargoTarget::Lib), "codec".into())
        );
        assert!(workspace.locate(Path::new("/elsewhere/a.rs")).is_none());
    }
}
