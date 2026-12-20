//! The files of a plugin package, staged into a directory or zipped.
//!
//! The layout is the one the host loads and the marketplace serves:
//!
//! ```text
//! plugin.toml
//! plugin.wasm            the component, when the manifest names one
//! README.md, icon.svg    when the plugin has them
//! languages/xml/…        files the manifest declares: `queries` of
//!                        `[[languages]]`, `path` of `[[themes]]`,
//!                        `[[color-schemes]]` and `[[keymaps]]`
//! grammars/xml.wasm      one per `[grammars.<name>]`, built from source
//! grammars/xml.toml      its repository, rev, path, licence, toolchain
//! grammars/xml.LICENSE   the licence text of the grammar's source
//! …                      whatever else was asked for with `include`
//! ```

use std::{
    collections::BTreeMap,
    fs,
    io::Write as _,
    path::{Component, Path, PathBuf},
    process::Command,
};

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use crate::grammar::{self, BuiltGrammar, GrammarSource};

/// The target plugin components are built for.
pub const WASM_TARGET: &str = "wasm32-wasip2";

/// What packing reads of a `plugin.toml`. The host validates the rest.
#[derive(Clone, Debug)]
pub struct Manifest {
    /// The plugin id.
    pub id: String,
    /// The plugin version.
    pub version: String,
    /// Where the package holds the component; `None` without code.
    pub component: Option<String>,
    /// The `[grammars.<name>]` tables, by name.
    pub grammars: Vec<GrammarSource>,
    /// The files and directories the manifest's tables name.
    pub declared: Vec<String>,
}

#[derive(Deserialize)]
struct RawManifest {
    id: String,
    version: String,
    #[serde(default)]
    component: Option<String>,
    #[serde(default)]
    grammars: BTreeMap<String, RawGrammar>,
    #[serde(default)]
    languages: Vec<RawLanguage>,
    #[serde(default)]
    themes: Vec<RawFile>,
    #[serde(default, rename = "color-schemes")]
    color_schemes: Vec<RawFile>,
    #[serde(default)]
    keymaps: Vec<RawFile>,
}

#[derive(Deserialize)]
struct RawGrammar {
    repository: String,
    rev: String,
    #[serde(default)]
    path: Option<String>,
}

#[derive(Deserialize)]
struct RawLanguage {
    #[serde(default)]
    queries: Option<String>,
}

#[derive(Deserialize)]
struct RawFile {
    path: String,
}

impl Manifest {
    /// Reads `<plugin_dir>/plugin.toml`.
    pub fn read(plugin_dir: &Path) -> Result<Self> {
        let path = plugin_dir.join("plugin.toml");
        let text =
            fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
        Self::parse(&text).with_context(|| format!("parsing {}", path.display()))
    }

    /// Parses manifest text.
    pub fn parse(text: &str) -> Result<Self> {
        let raw: RawManifest = toml::from_str(text)?;
        let id_ok = !raw.id.is_empty()
            && raw
                .id
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "-_.".contains(c))
            && !raw.id.starts_with('.');
        if !id_ok {
            bail!("invalid plugin id `{}`", raw.id);
        }
        let version_ok = !raw.version.is_empty()
            && raw
                .version
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-+.".contains(c));
        if !version_ok {
            bail!("invalid version `{}`", raw.version);
        }
        if let Some(component) = &raw.component {
            relative_path(component).context("component")?;
        }
        let mut declared = Vec::new();
        declared.extend(raw.languages.into_iter().filter_map(|l| l.queries));
        for file in raw
            .themes
            .into_iter()
            .chain(raw.color_schemes)
            .chain(raw.keymaps)
        {
            declared.push(file.path);
        }
        for path in &declared {
            relative_path(path)?;
        }
        Ok(Self {
            id: raw.id,
            version: raw.version,
            component: raw.component,
            grammars: raw
                .grammars
                .into_iter()
                .map(|(name, raw)| GrammarSource {
                    name,
                    repository: raw.repository,
                    rev: raw.rev,
                    path: raw.path,
                })
                .collect(),
            declared,
        })
    }
}

/// `path` as a package-relative path with `/` separators; fails for an
/// absolute path or one with `..`.
pub(crate) fn relative_path(path: &str) -> Result<String> {
    let mut parts = Vec::new();
    for component in Path::new(path).components() {
        match component {
            Component::Normal(part) => parts.push(part.to_string_lossy().into_owned()),
            Component::CurDir => {}
            _ => bail!("`{path}` must be a relative path inside the package"),
        }
    }
    if parts.is_empty() || path.contains('\\') {
        bail!("`{path}` must be a relative path inside the package");
    }
    Ok(parts.join("/"))
}

/// A package ready to be written: every file and where it comes from.
#[derive(Debug)]
pub struct Package {
    /// The manifest, as packing reads it.
    pub manifest: Manifest,
    /// The grammars built for it.
    pub grammars: Vec<BuiltGrammar>,
    files: BTreeMap<String, PathBuf>,
}

impl Package {
    /// Gathers the package of the plugin in `plugin_dir`, building its
    /// declared grammars (cached under `cache`).
    ///
    /// `component` is the built component, needed when the manifest names
    /// one ([`build_component`] builds it). `include` lists more files or
    /// directories of `plugin_dir` to pack.
    pub fn collect(
        plugin_dir: &Path,
        component: Option<&Path>,
        include: &[String],
        cache: &Path,
    ) -> Result<Self> {
        let manifest = Manifest::read(plugin_dir)?;
        let mut files = BTreeMap::new();
        files.insert("plugin.toml".to_owned(), plugin_dir.join("plugin.toml"));
        if let Some(name) = &manifest.component {
            let built = component.with_context(|| {
                format!(
                    "the manifest names the component {name}, but the plugin has no Cargo package to build it from"
                )
            })?;
            if !built.is_file() {
                bail!("the component {} was not built", built.display());
            }
            files.insert(relative_path(name)?, built.to_path_buf());
        }
        for extra in ["README.md", "icon.svg"] {
            if plugin_dir.join(extra).is_file() {
                files.insert(extra.to_owned(), plugin_dir.join(extra));
            }
        }
        for (what, items) in [("declared", &manifest.declared[..]), ("include", include)] {
            for item in items {
                let relative = relative_path(item)?;
                let path = plugin_dir.join(&relative);
                if !path.exists() {
                    bail!("{what}: {item} does not exist in {}", plugin_dir.display());
                }
                add_tree(&mut files, &relative, &path)?;
            }
        }
        let mut grammars = Vec::new();
        for source in &manifest.grammars {
            let built = grammar::build(cache, source)?;
            for file in &built.files {
                let name = file.file_name().unwrap_or_default().to_string_lossy();
                files.insert(format!("grammars/{name}"), file.clone());
            }
            grammars.push(built);
        }
        Ok(Self {
            manifest,
            grammars,
            files,
        })
    }

    /// The package's files, `plugin.toml` first and then by name: the
    /// package-relative name with `/` separators, and the file to copy.
    pub fn files(&self) -> impl Iterator<Item = (&str, &Path)> {
        let manifest = self.files.get_key_value("plugin.toml");
        manifest
            .into_iter()
            .chain(self.files.iter().filter(|(name, _)| *name != "plugin.toml"))
            .map(|(name, path)| (name.as_str(), path.as_path()))
    }

    /// `<id>-<version>.zip`, the marketplace's asset name.
    pub fn zip_name(&self) -> String {
        format!("{}-{}.zip", self.manifest.id, self.manifest.version)
    }

    /// Lays the package out in `dest`, replacing what is there.
    pub fn write_dir(&self, dest: &Path) -> Result<()> {
        if dest.exists() {
            fs::remove_dir_all(dest).with_context(|| format!("replacing {}", dest.display()))?;
        }
        for (name, source) in self.files() {
            let target = dest.join(name);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::copy(source, &target).with_context(|| format!("copying {}", source.display()))?;
        }
        Ok(())
    }

    /// Writes `<out_dir>/<id>-<version>.zip` and returns its path. Entry
    /// order, times and modes are fixed, so equal files give equal zips.
    pub fn write_zip(&self, out_dir: &Path) -> Result<PathBuf> {
        fs::create_dir_all(out_dir)?;
        let path = out_dir.join(self.zip_name());
        let file =
            fs::File::create(&path).with_context(|| format!("creating {}", path.display()))?;
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .last_modified_time(zip::DateTime::default())
            .unix_permissions(0o644);
        for (name, source) in self.files() {
            zip.start_file(name, options)?;
            let bytes =
                fs::read(source).with_context(|| format!("reading {}", source.display()))?;
            zip.write_all(&bytes)?;
        }
        zip.finish()?;
        Ok(path)
    }
}

/// Adds the file `path`, or every file below the directory `path`, as
/// `relative`.
fn add_tree(files: &mut BTreeMap<String, PathBuf>, relative: &str, path: &Path) -> Result<()> {
    if !path.is_dir() {
        files.insert(relative.to_owned(), path.to_path_buf());
        return Ok(());
    }
    for entry in fs::read_dir(path).with_context(|| format!("reading {}", path.display()))? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        add_tree(files, &format!("{relative}/{name}"), &entry.path())?;
    }
    Ok(())
}

/// Builds the plugin's component for `wasm32-wasip2` in release mode, when
/// `plugin_dir` has a Cargo package and its manifest names a component;
/// `None` for a plugin without code.
pub fn build_component(plugin_dir: &Path) -> Result<Option<PathBuf>> {
    let manifest = Manifest::read(plugin_dir)?;
    let cargo_toml = plugin_dir.join("Cargo.toml");
    if manifest.component.is_none() || !cargo_toml.is_file() {
        return Ok(None);
    }
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    // Flags meant for a host build must not leak into the wasm one.
    let command = |args: &[&str]| {
        let mut command = Command::new(&cargo);
        command
            .args(args)
            .arg("--manifest-path")
            .arg(&cargo_toml)
            .env_remove("RUSTFLAGS")
            .env_remove("CARGO_ENCODED_RUSTFLAGS")
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("CARGO_BUILD_TARGET");
        command
    };
    let status = command(&["build", "--release", "--target", WASM_TARGET])
        .status()
        .context("running cargo build")?;
    if !status.success() {
        bail!(
            "building the component failed (is the {WASM_TARGET} target installed? `rustup target add {WASM_TARGET}`)"
        );
    }
    let package = cargo_package_name(&cargo_toml)?;
    let output = command(&["metadata", "--format-version", "1", "--no-deps"])
        .output()
        .context("running cargo metadata")?;
    if !output.status.success() {
        bail!("cargo metadata failed");
    }
    let metadata: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    let target = metadata["target_directory"]
        .as_str()
        .context("cargo metadata names no target directory")?;
    Ok(Some(component_path(Path::new(target), &package)))
}

/// Where cargo leaves the release component of `package` below `target`.
pub fn component_path(target: &Path, package: &str) -> PathBuf {
    target
        .join(WASM_TARGET)
        .join("release")
        .join(format!("{}.wasm", package.replace('-', "_")))
}

/// The `[package] name` of a `Cargo.toml`.
pub fn cargo_package_name(cargo_toml: &Path) -> Result<String> {
    let value: toml::Value = toml::from_str(&fs::read_to_string(cargo_toml)?)
        .with_context(|| format!("parsing {}", cargo_toml.display()))?;
    value
        .get("package")
        .and_then(|package| package.get("name"))
        .and_then(|name| name.as_str())
        .map(str::to_owned)
        .with_context(|| format!("{} has no [package] name", cargo_toml.display()))
}
