//! `plugin.toml`: a plugin's identity and the capabilities it requests.
//!
//! ```toml
//! id = "hello-toolwindow"
//! name = "Hello Tool Window"
//! version = "0.1.0"
//! description = "A sample."
//! authors = ["Jane Doe"]
//! license = "MIT OR Apache-2.0"
//! component = "plugin.wasm"
//! api = "0.2"
//!
//! [capabilities]
//! editor = "read"        # "none" (default), "read" or "write"
//! process = false        # run external processes; the user must also grant it
//! network = false        # not available to plugins
//!
//! [[capabilities.fs]]
//! root = "project"       # "project", "data" or "plugin"
//! access = "read"        # "read" or "read-write"; "plugin" is read-only
//!
//! [settings.greeting]    # API 0.2: see `SettingsSchema`
//! type = "string"
//! label = "Greeting:"
//! default = "Hello"
//! ```

use std::{fmt, path::Path, path::PathBuf};

use semver::Version;
use serde::Deserialize;

use crate::schema::{self, RawSchema, SchemaError, SettingsSchema};

/// File name of the manifest inside a plugin package directory.
pub const MANIFEST_FILE_NAME: &str = "plugin.toml";

/// The plugin API version this host implements; the version of the WIT
/// package `intelicraft:plugin`.
pub const API_VERSION: Version = Version::new(0, 2, 0);

const MAX_ID_LEN: usize = 64;

/// A validated `plugin.toml`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginManifest {
    id: String,
    name: String,
    version: Version,
    description: String,
    authors: Vec<String>,
    license: Option<String>,
    component: PathBuf,
    api: Version,
    capabilities: RequestedCapabilities,
    settings: SettingsSchema,
}

impl PluginManifest {
    /// Parses and validates manifest text.
    pub fn parse(text: &str) -> Result<Self, ManifestError> {
        let raw: RawManifest =
            toml::from_str(text).map_err(|error| ManifestError::Syntax(error.to_string()))?;
        raw.validate()
    }

    /// Reads and validates `<dir>/plugin.toml`, and checks that the component
    /// it names exists.
    pub fn load(dir: &Path) -> Result<Self, ManifestError> {
        let path = dir.join(MANIFEST_FILE_NAME);
        let text = std::fs::read_to_string(&path)
            .map_err(|error| ManifestError::Io(format!("{}: {error}", path.display())))?;
        let manifest = Self::parse(&text)?;
        if !dir.join(&manifest.component).is_file() {
            return Err(ManifestError::ComponentMissing(manifest.component.clone()));
        }
        Ok(manifest)
    }

    /// Unique id: lowercase letters, digits, `-`, `_` and `.`.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Display name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The plugin's own version.
    pub fn version(&self) -> &Version {
        &self.version
    }

    /// One-paragraph description; may be empty.
    pub fn description(&self) -> &str {
        &self.description
    }

    /// Authors, as written.
    pub fn authors(&self) -> &[String] {
        &self.authors
    }

    /// SPDX license expression, if declared.
    pub fn license(&self) -> Option<&str> {
        self.license.as_deref()
    }

    /// Path of the component, relative to the package directory.
    pub fn component(&self) -> &Path {
        &self.component
    }

    /// The API version the plugin was built against.
    pub fn api(&self) -> &Version {
        &self.api
    }

    /// What the plugin asks to be allowed to do.
    pub fn capabilities(&self) -> &RequestedCapabilities {
        &self.capabilities
    }

    /// The settings the user can edit on Settings › Tools › <name>; empty
    /// when the manifest has no `[settings]` table.
    pub fn settings(&self) -> &SettingsSchema {
        &self.settings
    }
}

/// The capabilities a manifest requests. The host grants a subset.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RequestedCapabilities {
    fs: Vec<FsRequest>,
    editor: EditorAccess,
    process: bool,
}

impl RequestedCapabilities {
    /// Requested directory roots. The package directory (`plugin`) is
    /// always readable, whether listed or not.
    pub fn fs(&self) -> &[FsRequest] {
        &self.fs
    }

    /// Requested access to open documents.
    pub fn editor(&self) -> EditorAccess {
        self.editor
    }

    /// Whether the plugin asks to run external processes.
    pub fn wants_process(&self) -> bool {
        self.process
    }

    /// Whether this asks for anything `previous` did not: `process`, a new
    /// directory root, write access where it had read, or more editor
    /// access.
    pub fn grew_from(&self, previous: &Self) -> bool {
        let fs_grew = self
            .fs
            .iter()
            .filter(|request| request.root != FsRootKind::Plugin)
            .any(
                |request| match previous.fs.iter().find(|old| old.root == request.root) {
                    None => true,
                    Some(old) => {
                        old.access == FsAccess::Read && request.access == FsAccess::ReadWrite
                    }
                },
            );
        (self.process && !previous.process) || self.editor > previous.editor || fs_grew
    }

    pub(crate) fn from_parts(fs: Vec<FsRequest>, editor: EditorAccess, process: bool) -> Self {
        Self {
            fs,
            editor,
            process,
        }
    }
}

/// One requested directory root.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FsRequest {
    root: FsRootKind,
    access: FsAccess,
}

impl FsRequest {
    pub(crate) fn new(root: FsRootKind, access: FsAccess) -> Self {
        Self { root, access }
    }

    /// Which tree.
    pub fn root(&self) -> FsRootKind {
        self.root
    }

    /// How much access.
    pub fn access(&self) -> FsAccess {
        self.access
    }
}

/// A directory tree a plugin can be granted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FsRootKind {
    /// The open project's root directory.
    Project,
    /// The plugin's own package directory. Always granted read-only;
    /// requesting it (read-only) changes nothing.
    Plugin,
    /// A per-plugin directory for caches and state.
    Data,
}

/// Access level on a directory root.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FsAccess {
    /// Read and list.
    Read,
    /// Read, list and (through WASI) write.
    ReadWrite,
}

/// Access level on open documents.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EditorAccess {
    /// No access.
    #[default]
    None,
    /// Read text and selections.
    Read,
    /// Also apply edits and open files.
    Write,
}

/// Why a manifest was rejected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ManifestError {
    /// The file could not be read.
    Io(String),
    /// Not valid TOML, or a field is missing or has the wrong type.
    Syntax(String),
    /// `id` is empty, too long, or has characters outside `[a-z0-9._-]`.
    InvalidId(String),
    /// `name` is empty.
    EmptyName,
    /// `version` is not a semantic version.
    InvalidVersion(String),
    /// `api` is not `MAJOR.MINOR` or `MAJOR.MINOR.PATCH`.
    InvalidApiVersion(String),
    /// The plugin targets an API this host does not implement.
    IncompatibleApi {
        /// The API the plugin was built against.
        plugin: Version,
        /// The API this host implements.
        host: Version,
    },
    /// `component` is absolute, leaves the package, or is not a `.wasm`.
    InvalidComponentPath(String),
    /// The component file named by the manifest does not exist.
    ComponentMissing(PathBuf),
    /// `network = true`: plugins cannot be granted network access.
    NetworkUnsupported,
    /// The same fs root is requested twice.
    DuplicateFsRoot(FsRootKind),
    /// The `plugin` root was requested with write access; it is read-only.
    PluginRootReadOnly,
    /// The `[settings]` table is malformed.
    InvalidSettings(SchemaError),
}

impl fmt::Display for ManifestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(message) => write!(f, "cannot read the manifest: {message}"),
            Self::Syntax(message) => write!(f, "malformed manifest: {message}"),
            Self::InvalidId(id) => write!(
                f,
                "invalid plugin id `{id}`: use 1 to {MAX_ID_LEN} lowercase letters, digits, `-`, `_` or `.`, starting with a letter or digit"
            ),
            Self::EmptyName => write!(f, "the plugin name is empty"),
            Self::InvalidVersion(version) => {
                write!(f, "`{version}` is not a semantic version such as 1.2.3")
            }
            Self::InvalidApiVersion(version) => {
                write!(f, "`{version}` is not an API version such as 0.1")
            }
            Self::IncompatibleApi { plugin, host } => write!(
                f,
                "the plugin targets API {plugin}, but this IDE implements API {host}"
            ),
            Self::InvalidComponentPath(path) => write!(
                f,
                "`{path}` is not a relative path to a .wasm file inside the plugin package"
            ),
            Self::ComponentMissing(path) => {
                write!(f, "the component `{}` does not exist", path.display())
            }
            Self::NetworkUnsupported => write!(f, "network access is not available to plugins"),
            Self::DuplicateFsRoot(root) => write!(f, "the fs root {root:?} is requested twice"),
            Self::PluginRootReadOnly => write!(
                f,
                "the plugin package directory is read-only; keep writable files under `root = \"data\"`"
            ),
            Self::InvalidSettings(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for ManifestError {}

#[derive(Deserialize)]
struct RawManifest {
    id: String,
    name: String,
    version: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    authors: Vec<String>,
    #[serde(default, alias = "licence")]
    license: Option<String>,
    component: String,
    api: String,
    #[serde(default)]
    capabilities: RawCapabilities,
    #[serde(default)]
    settings: RawSchema,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCapabilities {
    #[serde(default)]
    fs: Vec<RawFsRequest>,
    #[serde(default)]
    editor: EditorAccess,
    #[serde(default)]
    process: bool,
    #[serde(default)]
    network: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFsRequest {
    root: FsRootKind,
    access: FsAccess,
}

impl RawManifest {
    fn validate(self) -> Result<PluginManifest, ManifestError> {
        if !is_valid_id(&self.id) {
            return Err(ManifestError::InvalidId(self.id));
        }
        if self.name.trim().is_empty() {
            return Err(ManifestError::EmptyName);
        }
        let version = Version::parse(&self.version)
            .map_err(|_| ManifestError::InvalidVersion(self.version.clone()))?;
        let api = parse_api_version(&self.api)?;
        if !is_api_compatible(&api, &API_VERSION) {
            return Err(ManifestError::IncompatibleApi {
                plugin: api,
                host: API_VERSION,
            });
        }
        let component = validate_component_path(&self.component)?;

        if self.capabilities.network {
            return Err(ManifestError::NetworkUnsupported);
        }
        let mut fs = Vec::new();
        for request in self.capabilities.fs {
            if request.root == FsRootKind::Plugin && request.access != FsAccess::Read {
                return Err(ManifestError::PluginRootReadOnly);
            }
            if fs.iter().any(|seen: &FsRequest| seen.root == request.root) {
                return Err(ManifestError::DuplicateFsRoot(request.root));
            }
            fs.push(FsRequest {
                root: request.root,
                access: request.access,
            });
        }

        let settings = schema::validate(self.settings).map_err(ManifestError::InvalidSettings)?;

        Ok(PluginManifest {
            id: self.id,
            name: self.name.trim().to_owned(),
            version,
            description: self.description,
            authors: self.authors,
            license: self.license,
            component,
            api,
            capabilities: RequestedCapabilities {
                fs,
                editor: self.capabilities.editor,
                process: self.capabilities.process,
            },
            settings,
        })
    }
}

fn is_valid_id(id: &str) -> bool {
    let allowed = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || "-_.".contains(c);
    !id.is_empty()
        && id.len() <= MAX_ID_LEN
        && id.chars().all(allowed)
        && id.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        // The id names directories; keep `..` out of it.
        && !id.contains("..")
}

/// Whether this host runs plugins built against API `text` (`"0.1"`).
pub fn is_api_supported(text: &str) -> bool {
    parse_api_version(text).is_ok_and(|api| is_api_compatible(&api, &API_VERSION))
}

fn parse_api_version(text: &str) -> Result<Version, ManifestError> {
    let invalid = || ManifestError::InvalidApiVersion(text.to_owned());
    let parts: Vec<&str> = text.split('.').collect();
    if !(2..=3).contains(&parts.len()) {
        return Err(invalid());
    }
    let mut numbers = [0u64; 3];
    for (slot, part) in numbers.iter_mut().zip(&parts) {
        if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
            return Err(invalid());
        }
        *slot = part.parse().map_err(|_| invalid())?;
    }
    Ok(Version::new(numbers[0], numbers[1], numbers[2]))
}

/// Same major and the plugin's minor not newer than the host's. That holds
/// for major 0 as well: the host keeps the bindings of every older 0.x
/// minor (`runtime`), so a 0.1 plugin runs on a 0.2 host.
fn is_api_compatible(plugin: &Version, host: &Version) -> bool {
    plugin.major == host.major && plugin.minor <= host.minor
}

fn validate_component_path(text: &str) -> Result<PathBuf, ManifestError> {
    use std::path::Component;

    let path = Path::new(text);
    let stays_inside = path
        .components()
        .all(|component| matches!(component, Component::Normal(_) | Component::CurDir));
    let is_wasm = path
        .extension()
        .is_some_and(|extension| extension == "wasm");
    if text.is_empty() || !stays_inside || !is_wasm {
        return Err(ManifestError::InvalidComponentPath(text.to_owned()));
    }
    Ok(path.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINIMAL: &str = r#"
        id = "hello"
        name = "Hello"
        version = "1.2.3"
        component = "plugin.wasm"
        api = "0.1"
    "#;

    fn with(replace: &str, by: &str) -> Result<PluginManifest, ManifestError> {
        assert!(MINIMAL.contains(replace));
        PluginManifest::parse(&MINIMAL.replace(replace, by))
    }

    fn with_capabilities(capabilities: &str) -> Result<PluginManifest, ManifestError> {
        PluginManifest::parse(&format!("{MINIMAL}\n{capabilities}"))
    }

    #[test]
    fn parses_a_minimal_manifest_with_safe_defaults() {
        let manifest = PluginManifest::parse(MINIMAL).unwrap();
        assert_eq!(manifest.id(), "hello");
        assert_eq!(manifest.name(), "Hello");
        assert_eq!(manifest.version(), &Version::new(1, 2, 3));
        assert_eq!(manifest.api(), &Version::new(0, 1, 0));
        assert_eq!(manifest.component(), Path::new("plugin.wasm"));
        assert_eq!(manifest.license(), None);
        let capabilities = manifest.capabilities();
        assert!(capabilities.fs().is_empty());
        assert_eq!(capabilities.editor(), EditorAccess::None);
        assert!(!capabilities.wants_process());
    }

    #[test]
    fn parses_a_full_manifest() {
        let manifest = PluginManifest::parse(
            r#"
            id = "lang-rust"
            name = "Rust"
            version = "0.1.0"
            description = "Rust support"
            authors = ["A", "B"]
            licence = "MIT OR Apache-2.0"
            component = "bin/plugin.wasm"
            api = "0.1.0"

            [capabilities]
            editor = "write"
            process = true
            network = false

            [[capabilities.fs]]
            root = "project"
            access = "read"

            [[capabilities.fs]]
            root = "data"
            access = "read-write"
            "#,
        )
        .unwrap();
        assert_eq!(manifest.authors(), ["A", "B"]);
        assert_eq!(manifest.license(), Some("MIT OR Apache-2.0"));
        assert_eq!(manifest.description(), "Rust support");
        let capabilities = manifest.capabilities();
        assert_eq!(capabilities.editor(), EditorAccess::Write);
        assert!(capabilities.wants_process());
        assert_eq!(capabilities.fs().len(), 2);
        assert_eq!(capabilities.fs()[0].root(), FsRootKind::Project);
        assert_eq!(capabilities.fs()[0].access(), FsAccess::Read);
        assert_eq!(capabilities.fs()[1].access(), FsAccess::ReadWrite);
    }

    #[test]
    fn rejects_bad_identity_fields() {
        for id in [
            "",
            "Hello",
            "has space",
            "-leading",
            "a/b",
            "a..b",
            &"x".repeat(65),
        ] {
            assert_eq!(
                with(r#"id = "hello""#, &format!(r#"id = "{id}""#)),
                Err(ManifestError::InvalidId(id.to_owned())),
            );
        }
        assert_eq!(
            with(r#"name = "Hello""#, r#"name = "  ""#),
            Err(ManifestError::EmptyName)
        );
        assert_eq!(
            with(r#"version = "1.2.3""#, r#"version = "1.2""#),
            Err(ManifestError::InvalidVersion("1.2".into()))
        );
        assert!(matches!(
            with(r#"name = "Hello""#, ""),
            Err(ManifestError::Syntax(message)) if message.contains("name")
        ));
        assert!(matches!(
            PluginManifest::parse("id = "),
            Err(ManifestError::Syntax(_))
        ));
    }

    #[test]
    fn checks_the_api_version() {
        for api in ["", "1", "0.x", "0.1.0.0", "0..1", "v0.1"] {
            assert_eq!(
                with(r#"api = "0.1""#, &format!(r#"api = "{api}""#)),
                Err(ManifestError::InvalidApiVersion(api.to_owned())),
            );
        }
        for api in ["0.3", "1.0"] {
            assert!(matches!(
                with(r#"api = "0.1""#, &format!(r#"api = "{api}""#)),
                Err(ManifestError::IncompatibleApi { .. })
            ));
        }
        assert!(with(r#"api = "0.1""#, r#"api = "0.1.7""#).is_ok());
        assert!(with(r#"api = "0.1""#, r#"api = "0.2""#).is_ok());
        assert!(with(r#"api = "0.1""#, r#"api = "0.0.9""#).is_ok());

        let v = Version::new;
        assert!(is_api_compatible(&v(0, 1, 0), &v(0, 2, 0)));
        assert!(!is_api_compatible(&v(0, 3, 0), &v(0, 2, 0)));
        assert!(is_api_compatible(&v(1, 2, 0), &v(1, 3, 0)));
        assert!(!is_api_compatible(&v(1, 4, 0), &v(1, 3, 0)));
        assert!(!is_api_compatible(&v(2, 0, 0), &v(1, 3, 0)));
    }

    #[test]
    fn rejects_component_paths_that_leave_the_package() {
        for path in [
            "",
            "/abs/plugin.wasm",
            "../plugin.wasm",
            "a/../../b.wasm",
            "plugin.so",
        ] {
            assert_eq!(
                with(
                    r#"component = "plugin.wasm""#,
                    &format!(r#"component = "{path}""#)
                ),
                Err(ManifestError::InvalidComponentPath(path.to_owned())),
            );
        }
    }

    #[test]
    fn validates_capabilities() {
        assert_eq!(
            with_capabilities("[capabilities]\nnetwork = true"),
            Err(ManifestError::NetworkUnsupported)
        );
        assert_eq!(
            with_capabilities(
                "[[capabilities.fs]]\nroot = \"project\"\naccess = \"read\"\n\
                 [[capabilities.fs]]\nroot = \"project\"\naccess = \"read-write\""
            ),
            Err(ManifestError::DuplicateFsRoot(FsRootKind::Project))
        );
        assert_eq!(
            with_capabilities("[[capabilities.fs]]\nroot = \"plugin\"\naccess = \"read-write\""),
            Err(ManifestError::PluginRootReadOnly)
        );
        let plugin_root =
            with_capabilities("[[capabilities.fs]]\nroot = \"plugin\"\naccess = \"read\"").unwrap();
        assert_eq!(
            plugin_root.capabilities().fs()[0].root(),
            FsRootKind::Plugin
        );
        assert!(
            !plugin_root
                .capabilities()
                .grew_from(&RequestedCapabilities::default())
        );
        assert!(matches!(
            with_capabilities("[settings.a]\ntype = \"enum\"\nlabel = \"A\""),
            Err(ManifestError::InvalidSettings(_))
        ));
        let with_settings =
            with_capabilities("[settings.a]\ntype = \"bool\"\nlabel = \"A\"").unwrap();
        assert_eq!(with_settings.settings().fields()[0].key(), "a");
        // Typos in capabilities must not silently grant or drop anything.
        for bad in [
            "[capabilities]\nproces = true",
            "[capabilities]\neditor = \"all\"",
            "[[capabilities.fs]]\nroot = \"home\"\naccess = \"read\"",
            "[[capabilities.fs]]\nroot = \"project\"\naccess = \"write\"",
        ] {
            assert!(
                matches!(with_capabilities(bad), Err(ManifestError::Syntax(_))),
                "{bad}"
            );
        }
    }

    #[test]
    fn load_requires_the_component_file() {
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(
            PluginManifest::load(dir.path()),
            Err(ManifestError::Io(_))
        ));
        std::fs::write(dir.path().join(MANIFEST_FILE_NAME), MINIMAL).unwrap();
        assert_eq!(
            PluginManifest::load(dir.path()),
            Err(ManifestError::ComponentMissing("plugin.wasm".into()))
        );
        std::fs::write(dir.path().join("plugin.wasm"), b"").unwrap();
        assert_eq!(PluginManifest::load(dir.path()).unwrap().id(), "hello");
    }
}
