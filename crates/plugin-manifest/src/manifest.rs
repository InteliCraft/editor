//! `plugin.toml`: a plugin's identity and the capabilities it requests.
//!
//! ```toml
//! id = "hello-toolwindow"
//! name = "Hello Tool Window"
//! version = "0.1.0"
//! description = "A sample."
//! authors = ["Jane Doe"]
//! license = "MIT OR Apache-2.0"
//! component = "plugin.wasm"  # optional from API 0.3: omit it for a
//!                              # plugin made only of the tables below
//! api = "0.3"
//!
//! [capabilities]
//! editor = "read"        # "none" (default), "read" or "write"
//! network = false        # not available to plugins
//!
//! [[capabilities.fs]]
//! root = "project"       # "project", "data" or "plugin"
//! access = "read"        # "read" or "read-write"; "plugin" is read-only
//!
//! [[capabilities.process]]   # API 0.3; before it, `process = true`, which
//! command = "rust-analyzer"  # means `command = "*"`. The user must grant it.
//! args = ["**"]              # glob per argument; "**" matches the rest
//!
//! [[capabilities.download]]  # API 0.3: files the host may fetch for it
//! host = "github.com"
//! path = "/rust-lang/rust-analyzer/releases/**"
//!
//! [settings.greeting]    # API 0.2: see `SettingsSchema`
//! type = "string"
//! label = "Greeting:"
//! default = "Hello"
//!
//! [grammars.xml]         # API 0.3: built into grammars/xml.wasm when packed
//! repository = "https://github.com/tree-sitter-grammars/tree-sitter-xml"
//! rev = "<40-hex commit>"
//! path = "xml"           # optional subdirectory holding src/
//!
//! [[languages]]          # API 0.3
//! id = "xml"
//! name = "XML"
//! grammar = "xml"
//! files = ["*.xml", "*.svg"]
//! queries = "languages/xml"  # highlights.scm, brackets.scm, indents.scm,
//!                            # outline.scm, injections.scm, folds.scm
//! line-comment = "//"
//! block-comment = ["<!--", "-->"]
//! brackets = [["<", ">"]]
//!
//! [[themes]]             # API 0.3: an IntelliJ .theme.json
//! path = "themes/dusk.theme.json"
//!
//! [[color-schemes]]      # API 0.3: an IntelliJ .icls editor scheme
//! path = "schemes/Dusk.icls"
//!
//! [[keymaps]]            # API 0.3: an IntelliJ keymap XML (name, parent)
//! path = "keymaps/VSCode.xml"
//!
//! [[actions]]            # API 0.3: default shortcuts of the plugin's actions
//! id = "hello.greet"
//! shortcut = "ctrl alt H"    # IntelliJ keystroke syntax; "a, b" for two strokes
//! keymaps = { "Default for KDE" = "ctrl alt shift H" }
//! ```

use std::{collections::BTreeMap, fmt, path::Path, path::PathBuf};

use semver::Version;
use serde::Deserialize;

use crate::schema::{self, RawSchema, SchemaError, SettingsSchema};

/// File name of the manifest inside a plugin package directory.
pub const MANIFEST_FILE_NAME: &str = "plugin.toml";

/// The plugin API version this host implements; the version of the WIT
/// package `intelicraft:plugin`.
pub const API_VERSION: Version = Version::new(0, 3, 0);

const MAX_ID_LEN: usize = 64;

/// Optional project rules for a server registered by a component. These
/// entries only refine a registration and cannot launch a command alone.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct LanguageServerOptions {
    additional_languages: Vec<String>,
    project_files: Vec<String>,
    exclude_project_files: Vec<String>,
    root_markers: Vec<String>,
    tool: Option<String>,
    settings: Option<serde_json::Value>,
}

impl LanguageServerOptions {
    /// Other editor language ids served by this process.
    pub fn additional_languages(&self) -> &[String] {
        &self.additional_languages
    }
    /// At least one of these files must exist at the project root, if specified.
    pub fn project_files(&self) -> &[String] {
        &self.project_files
    }
    /// Any of these files at the project root excludes the server.
    pub fn exclude_project_files(&self) -> &[String] {
        &self.exclude_project_files
    }
    /// Root markers for per-file server lookup.
    pub fn root_markers(&self) -> &[String] {
        &self.root_markers
    }
    /// A compiler managed by the IDE's toolchain.
    pub fn tool(&self) -> Option<&str> {
        self.tool.as_deref()
    }
    /// Settings for workspace/configuration requests.
    pub fn settings(&self) -> Option<&serde_json::Value> {
        self.settings.as_ref()
    }
}

/// A validated `plugin.toml`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginManifest {
    id: String,
    name: String,
    version: Version,
    description: String,
    authors: Vec<String>,
    license: Option<String>,
    component: Option<PathBuf>,
    api: Version,
    capabilities: RequestedCapabilities,
    settings: SettingsSchema,
    contributions: Contributions,
    language_servers: BTreeMap<String, LanguageServerOptions>,
}

impl PluginManifest {
    /// Parses and validates manifest text.
    pub fn parse(text: &str) -> Result<Self, ManifestError> {
        let raw: RawManifest =
            toml::from_str(text).map_err(|error| ManifestError::Syntax(error.to_string()))?;
        raw.validate()
    }

    /// Reads and validates `<dir>/plugin.toml`, and checks that the component
    /// it names, if any, exists.
    pub fn load(dir: &Path) -> Result<Self, ManifestError> {
        let path = dir.join(MANIFEST_FILE_NAME);
        let text = std::fs::read_to_string(&path)
            .map_err(|error| ManifestError::Io(format!("{}: {error}", path.display())))?;
        let manifest = Self::parse(&text)?;
        if let Some(component) = &manifest.component
            && !dir.join(component).is_file()
        {
            return Err(ManifestError::ComponentMissing(component.clone()));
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

    /// Path of the component, relative to the package directory. None for
    /// a plugin without code (API 0.3), made only of declarations.
    pub fn component(&self) -> Option<&Path> {
        self.component.as_deref()
    }

    /// The grammars, languages, themes, colour schemes, keymaps and action
    /// shortcuts the manifest declares (API 0.3).
    pub fn contributions(&self) -> &Contributions {
        &self.contributions
    }

    /// Host-side options for a component's registered language server.
    pub fn language_server(&self, id: &str) -> Option<&LanguageServerOptions> {
        self.language_servers.get(id)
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
    process: Vec<ProcessRule>,
    download: Vec<DownloadRule>,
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
        !self.process.is_empty()
    }

    /// The processes the plugin asks to run. A 0.1 or 0.2 `process = true`
    /// is one rule allowing any command and arguments.
    pub fn process_rules(&self) -> &[ProcessRule] {
        &self.process
    }

    /// The URLs the plugin asks the host to download for it.
    pub fn download_rules(&self) -> &[DownloadRule] {
        &self.download
    }

    /// Whether this asks for anything `previous` did not: a process or
    /// download rule it lacked, a new directory root, write access where it
    /// had read, or more editor access.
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
        let process_grew = self
            .process
            .iter()
            .any(|rule| !previous.process.contains(rule));
        let download_grew = self
            .download
            .iter()
            .any(|rule| !previous.download.contains(rule));
        process_grew || download_grew || self.editor > previous.editor || fs_grew
    }

    pub fn from_parts(
        fs: Vec<FsRequest>,
        editor: EditorAccess,
        process: Vec<ProcessRule>,
        download: Vec<DownloadRule>,
    ) -> Self {
        Self {
            fs,
            editor,
            process,
            download,
        }
    }
}

/// A process the plugin may run (`[[capabilities.process]]`, API 0.3).
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProcessRule {
    command: String,
    #[serde(default = "any_args")]
    args: Vec<String>,
}

fn any_args() -> Vec<String> {
    vec!["**".to_owned()]
}

impl ProcessRule {
    /// The rule a 0.1 or 0.2 `process = true` stands for: anything.
    pub fn any() -> Self {
        Self {
            command: "*".to_owned(),
            args: any_args(),
        }
    }

    /// Creates a rule.
    pub fn new(command: impl Into<String>, args: Vec<String>) -> Self {
        Self {
            command: command.into(),
            args,
        }
    }

    /// The program: a name looked up on `PATH`, an absolute path, `*` for
    /// any, or a path under the plugin's data root as `$data/<glob>`.
    pub fn command(&self) -> &str {
        &self.command
    }

    /// One glob per argument; a final `**` matches any remaining
    /// arguments, including none.
    pub fn args(&self) -> &[String] {
        &self.args
    }

    /// Whether this rule allows anything at all.
    pub fn is_any(&self) -> bool {
        self.command == "*" && self.args == any_args()
    }
}

/// URLs the host may download for the plugin (`[[capabilities.download]]`,
/// API 0.3): `https://<host><path>`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DownloadRule {
    host: String,
    #[serde(default = "any_path")]
    path: String,
}

fn any_path() -> String {
    "/**".to_owned()
}

impl DownloadRule {
    /// Creates a rule.
    pub fn new(host: impl Into<String>, path: impl Into<String>) -> Self {
        Self {
            host: host.into(),
            path: path.into(),
        }
    }

    /// The host name, exact (`github.com`), with no scheme or port.
    pub fn host(&self) -> &str {
        &self.host
    }

    /// A glob over the URL path, starting with `/`; `**` crosses `/`.
    pub fn path(&self) -> &str {
        &self.path
    }
}

/// What a manifest contributes without code (API 0.3).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Contributions {
    grammars: Vec<GrammarSource>,
    languages: Vec<LanguageDecl>,
    themes: Vec<PathBuf>,
    color_schemes: Vec<PathBuf>,
    keymaps: Vec<PathBuf>,
    actions: Vec<ActionShortcuts>,
}

impl Contributions {
    /// `[grammars.<name>]`: tree-sitter grammars built from source when the
    /// plugin is packed, into [`GrammarSource::wasm_path`].
    pub fn grammars(&self) -> &[GrammarSource] {
        &self.grammars
    }

    /// `[[languages]]`.
    pub fn languages(&self) -> &[LanguageDecl] {
        &self.languages
    }

    /// `[[themes]]`: IntelliJ `.theme.json` files, relative to the package.
    pub fn themes(&self) -> &[PathBuf] {
        &self.themes
    }

    /// `[[color-schemes]]`: IntelliJ `.icls` (or scheme `.xml`) files.
    pub fn color_schemes(&self) -> &[PathBuf] {
        &self.color_schemes
    }

    /// `[[keymaps]]`: IntelliJ keymap `.xml` files.
    pub fn keymaps(&self) -> &[PathBuf] {
        &self.keymaps
    }

    /// `[[actions]]`: default shortcuts of actions the component registers.
    pub fn actions(&self) -> &[ActionShortcuts] {
        &self.actions
    }

    /// Whether the manifest declares nothing.
    pub fn is_empty(&self) -> bool {
        self.grammars.is_empty()
            && self.languages.is_empty()
            && self.themes.is_empty()
            && self.color_schemes.is_empty()
            && self.keymaps.is_empty()
            && self.actions.is_empty()
    }
}

/// `[grammars.<name>]`: where a tree-sitter grammar's source lives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrammarSource {
    name: String,
    repository: String,
    rev: String,
    path: Option<PathBuf>,
}

impl GrammarSource {
    /// The grammar's name, as `[[languages]]` refers to it.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The git repository, an `https://` URL.
    pub fn repository(&self) -> &str {
        &self.repository
    }

    /// The full commit hash to build.
    pub fn rev(&self) -> &str {
        &self.rev
    }

    /// The subdirectory holding `src/`, when not the repository root.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Where the packed plugin holds the built grammar:
    /// `grammars/<name>.wasm`.
    pub fn wasm_path(&self) -> PathBuf {
        PathBuf::from("grammars").join(format!("{}.wasm", self.name))
    }
}

/// `[[languages]]`: a language and how the editor treats it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LanguageDecl {
    id: String,
    name: String,
    grammar: Option<String>,
    files: Vec<String>,
    first_line: Option<String>,
    queries: Option<PathBuf>,
    line_comment: Option<String>,
    block_comment: Option<(String, String)>,
    brackets: Vec<(String, String)>,
    indent: Option<String>,
}

impl LanguageDecl {
    /// Language id, for example `xml`.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Display name, for example `XML`.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The grammar, by name: one of `[grammars]`, or a grammar the IDE
    /// bundles.
    pub fn grammar(&self) -> Option<&str> {
        self.grammar.as_deref()
    }

    /// File globs, for example `*.xml`.
    pub fn files(&self) -> &[String] {
        &self.files
    }

    /// A regular expression matched against a file's first line, for files
    /// the globs miss (`#!/usr/bin/env python`).
    pub fn first_line(&self) -> Option<&str> {
        self.first_line.as_deref()
    }

    /// The directory of the query files (`highlights.scm`, `brackets.scm`,
    /// `indents.scm`, `outline.scm`, `injections.scm`, `folds.scm`),
    /// relative to the package.
    pub fn queries(&self) -> Option<&Path> {
        self.queries.as_deref()
    }

    /// The line comment prefix, for example `//`.
    pub fn line_comment(&self) -> Option<&str> {
        self.line_comment.as_deref()
    }

    /// The block comment delimiters.
    pub fn block_comment(&self) -> Option<(&str, &str)> {
        self.block_comment
            .as_ref()
            .map(|(open, close)| (open.as_str(), close.as_str()))
    }

    /// Bracket pairs, for example `("{", "}")`.
    pub fn brackets(&self) -> &[(String, String)] {
        &self.brackets
    }

    /// One indent level, for example four spaces or a tab.
    pub fn indent(&self) -> Option<&str> {
        self.indent.as_deref()
    }
}

/// `[[actions]]`: the default shortcuts of one of the plugin's actions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionShortcuts {
    id: String,
    shortcut: Option<String>,
    keymaps: BTreeMap<String, String>,
}

impl ActionShortcuts {
    /// The action id, as the component registers it.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The shortcut in every keymap not listed in [`Self::keymaps`], in
    /// IntelliJ keystroke syntax (`ctrl alt H`; `ctrl K, ctrl C` for two
    /// strokes).
    pub fn shortcut(&self) -> Option<&str> {
        self.shortcut.as_deref()
    }

    /// Per-keymap shortcuts, by keymap name (`Default for KDE`).
    pub fn keymaps(&self) -> &BTreeMap<String, String> {
        &self.keymaps
    }
}

/// One requested directory root.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FsRequest {
    root: FsRootKind,
    access: FsAccess,
}

impl FsRequest {
    pub fn new(root: FsRootKind, access: FsAccess) -> Self {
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
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, Deserialize)]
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
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FsAccess {
    /// Read and list.
    Read,
    /// Read, list and (through WASI) write.
    ReadWrite,
}

/// Access level on open documents.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, Deserialize,
)]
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
    /// A file a declaration names is absolute, leaves the package, or has
    /// the wrong extension.
    InvalidPath {
        /// The table, for example `themes`.
        table: &'static str,
        /// The path as written.
        path: String,
    },
    /// A grammar's name, repository or rev is malformed.
    InvalidGrammar {
        /// The grammar name.
        name: String,
        /// What is wrong.
        reason: String,
    },
    /// A `[[languages]]` entry is malformed or duplicates another's id.
    InvalidLanguage {
        /// The language id.
        id: String,
        /// What is wrong.
        reason: String,
    },
    /// A process or download rule, or an `[[actions]]` entry, is malformed.
    InvalidRule(String),
    /// The plugin has no component and declares nothing.
    Empty,
    /// The manifest uses a table its `api` version predates.
    NeedsNewerApi {
        /// What needs it, for example `[[themes]]`.
        feature: &'static str,
    },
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
            Self::InvalidPath { table, path } => write!(
                f,
                "`{path}` in [{table}] is not a relative path to a file of the right kind inside the plugin package"
            ),
            Self::InvalidGrammar { name, reason } => write!(f, "grammar `{name}`: {reason}"),
            Self::InvalidLanguage { id, reason } => write!(f, "language `{id}`: {reason}"),
            Self::InvalidRule(reason) => f.write_str(reason),
            Self::Empty => write!(
                f,
                "the plugin has no component and declares no grammars, languages, themes, colour schemes or keymaps"
            ),
            Self::NeedsNewerApi { feature } => {
                write!(f, "{feature} needs `api = \"0.3\"` or newer")
            }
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
    #[serde(default)]
    component: Option<String>,
    api: String,
    #[serde(default)]
    capabilities: RawCapabilities,
    #[serde(default)]
    settings: RawSchema,
    #[serde(default, rename = "language-servers")]
    language_servers: BTreeMap<String, LanguageServerOptions>,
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
    #[serde(default)]
    actions: Vec<RawActionShortcuts>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawGrammar {
    repository: String,
    rev: String,
    #[serde(default)]
    path: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct RawLanguage {
    id: String,
    name: String,
    #[serde(default)]
    grammar: Option<String>,
    #[serde(default)]
    files: Vec<String>,
    #[serde(default)]
    first_line: Option<String>,
    #[serde(default)]
    queries: Option<String>,
    #[serde(default)]
    line_comment: Option<String>,
    #[serde(default)]
    block_comment: Option<(String, String)>,
    #[serde(default)]
    brackets: Vec<(String, String)>,
    #[serde(default)]
    indent: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFile {
    path: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawActionShortcuts {
    id: String,
    #[serde(default)]
    shortcut: Option<String>,
    #[serde(default)]
    keymaps: BTreeMap<String, String>,
}

/// `process = true` (API 0.1 and 0.2) or `[[capabilities.process]]` rules.
#[derive(Deserialize)]
#[serde(untagged)]
enum RawProcess {
    Flag(bool),
    Rules(Vec<ProcessRule>),
}

impl Default for RawProcess {
    fn default() -> Self {
        Self::Flag(false)
    }
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCapabilities {
    #[serde(default)]
    fs: Vec<RawFsRequest>,
    #[serde(default)]
    editor: EditorAccess,
    #[serde(default)]
    process: RawProcess,
    #[serde(default)]
    download: Vec<DownloadRule>,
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
        let component = self
            .component
            .as_deref()
            .map(validate_component_path)
            .transpose()?;
        let v03 = api >= Version::new(0, 3, 0);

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

        let process = match self.capabilities.process {
            RawProcess::Flag(false) => Vec::new(),
            RawProcess::Flag(true) => vec![ProcessRule::any()],
            RawProcess::Rules(rules) => {
                if !v03 {
                    return Err(ManifestError::NeedsNewerApi {
                        feature: "[[capabilities.process]]",
                    });
                }
                for rule in &rules {
                    validate_process_rule(rule)?;
                }
                rules
            }
        };
        if !self.capabilities.download.is_empty() && !v03 {
            return Err(ManifestError::NeedsNewerApi {
                feature: "[[capabilities.download]]",
            });
        }
        for rule in &self.capabilities.download {
            validate_download_rule(rule)?;
        }

        for (id, options) in &self.language_servers {
            let invalid =
                |reason: &str| ManifestError::Syntax(format!("language-servers.{id}: {reason}"));
            if component.is_none() || !v03 {
                return Err(invalid("requires a component and API 0.3"));
            }
            if !is_valid_id(id)
                || options
                    .additional_languages
                    .iter()
                    .any(|id| !is_valid_id(id))
                || options.tool.as_deref().is_some_and(|id| !is_valid_id(id))
            {
                return Err(invalid("invalid server, language or tool id"));
            }
            for file in options
                .project_files
                .iter()
                .chain(&options.exclude_project_files)
                .chain(&options.root_markers)
            {
                if file.trim().is_empty()
                    || file.contains(['/', '\\', ':'])
                    || file.chars().any(char::is_control)
                    || matches!(file.as_str(), "." | "..")
                {
                    return Err(invalid("expected a file name in the project root"));
                }
            }
            if options
                .settings
                .as_ref()
                .is_some_and(|value| !value.is_object())
            {
                return Err(invalid("settings must be a table"));
            }
        }

        let settings = schema::validate(self.settings).map_err(ManifestError::InvalidSettings)?;
        let contributions = validate_contributions(
            self.grammars,
            self.languages,
            self.themes,
            self.color_schemes,
            self.keymaps,
            self.actions,
        )?;
        if !v03 {
            if component.is_none() {
                return Err(ManifestError::Syntax("missing field `component`".into()));
            }
            if !contributions.is_empty() {
                return Err(ManifestError::NeedsNewerApi {
                    feature: "a declarative table ([grammars], [[languages]], [[themes]], [[color-schemes]], [[keymaps]] or [[actions]])",
                });
            }
        }
        if component.is_none() && contributions.is_empty() {
            return Err(ManifestError::Empty);
        }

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
                process,
                download: self.capabilities.download,
            },
            settings,
            contributions,
            language_servers: self.language_servers,
        })
    }
}

fn validate_contributions(
    grammars: BTreeMap<String, RawGrammar>,
    languages: Vec<RawLanguage>,
    themes: Vec<RawFile>,
    color_schemes: Vec<RawFile>,
    keymaps: Vec<RawFile>,
    actions: Vec<RawActionShortcuts>,
) -> Result<Contributions, ManifestError> {
    let mut out = Contributions::default();
    for (name, raw) in grammars {
        let invalid = |reason: &str| ManifestError::InvalidGrammar {
            name: name.clone(),
            reason: reason.to_owned(),
        };
        if !is_valid_id(&name) || name.contains('.') {
            return Err(invalid(
                "use lowercase letters, digits, `-` or `_` for the name",
            ));
        }
        let Some(rest) = raw.repository.strip_prefix("https://") else {
            return Err(invalid("the repository must be an https:// URL"));
        };
        if rest.is_empty() || rest.contains(char::is_whitespace) {
            return Err(invalid("the repository is not a URL"));
        }
        if raw.rev.len() != 40 || !raw.rev.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(invalid(
                "rev must be a full 40-character commit hash, not a branch or tag",
            ));
        }
        let path = match raw.path {
            Some(path) => Some(relative_path(&path, None).ok_or_else(|| {
                invalid("path must be a relative subdirectory of the repository")
            })?),
            None => None,
        };
        out.grammars.push(GrammarSource {
            name,
            repository: raw.repository,
            rev: raw.rev.to_ascii_lowercase(),
            path,
        });
    }

    for raw in languages {
        let invalid = |reason: &str| ManifestError::InvalidLanguage {
            id: raw.id.clone(),
            reason: reason.to_owned(),
        };
        if !is_valid_id(&raw.id) {
            return Err(invalid(
                "use lowercase letters, digits, `-`, `_` or `.` for the id",
            ));
        }
        if out.languages.iter().any(|seen| seen.id == raw.id) {
            return Err(invalid("declared twice"));
        }
        if raw.name.trim().is_empty() {
            return Err(invalid("the name is empty"));
        }
        if raw.files.is_empty() && raw.first_line.is_none() {
            return Err(invalid("give `files` globs or a `first-line` pattern"));
        }
        if raw.files.iter().any(|glob| glob.trim().is_empty()) {
            return Err(invalid("a file glob is empty"));
        }
        let queries = match &raw.queries {
            Some(path) => {
                Some(
                    relative_path(path, None).ok_or_else(|| ManifestError::InvalidPath {
                        table: "languages",
                        path: path.clone(),
                    })?,
                )
            }
            None => None,
        };
        let empty_pair = |(open, close): &(String, String)| open.is_empty() || close.is_empty();
        if raw.block_comment.as_ref().is_some_and(empty_pair) || raw.brackets.iter().any(empty_pair)
        {
            return Err(invalid("a delimiter is empty"));
        }
        out.languages.push(LanguageDecl {
            name: raw.name.trim().to_owned(),
            grammar: raw.grammar,
            files: raw.files,
            first_line: raw.first_line,
            queries,
            line_comment: raw.line_comment,
            block_comment: raw.block_comment,
            brackets: raw.brackets,
            indent: raw.indent,
            id: raw.id,
        });
    }

    let files = |table: &'static str, raw: Vec<RawFile>, extensions: &[&str]| {
        raw.into_iter()
            .map(|file| {
                relative_path(&file.path, Some(extensions)).ok_or(ManifestError::InvalidPath {
                    table,
                    path: file.path,
                })
            })
            .collect::<Result<Vec<_>, _>>()
    };
    out.themes = files("themes", themes, &["json"])?;
    out.color_schemes = files("color-schemes", color_schemes, &["icls", "xml"])?;
    out.keymaps = files("keymaps", keymaps, &["xml"])?;

    for raw in actions {
        if raw.id.trim().is_empty() {
            return Err(ManifestError::InvalidRule(
                "an [[actions]] entry has an empty id".into(),
            ));
        }
        if out
            .actions
            .iter()
            .any(|seen: &ActionShortcuts| seen.id == raw.id)
        {
            return Err(ManifestError::InvalidRule(format!(
                "the action `{}` is listed twice in [[actions]]",
                raw.id
            )));
        }
        let blank = |text: &String| text.trim().is_empty();
        if raw.shortcut.as_ref().is_some_and(blank) || raw.keymaps.values().any(blank) {
            return Err(ManifestError::InvalidRule(format!(
                "the action `{}` has an empty shortcut",
                raw.id
            )));
        }
        out.actions.push(ActionShortcuts {
            id: raw.id,
            shortcut: raw.shortcut,
            keymaps: raw.keymaps,
        });
    }
    Ok(out)
}

fn validate_process_rule(rule: &ProcessRule) -> Result<(), ManifestError> {
    let command = rule.command();
    let ok = !command.trim().is_empty()
        && (command == "*"
            || command.starts_with('/')
            || command.starts_with("$data/")
            || !command.contains(['/', '\\']));
    if !ok {
        return Err(ManifestError::InvalidRule(format!(
            "process command `{command}`: use a program name, an absolute path, `$data/<glob>` or `*`"
        )));
    }
    if let Some(position) = rule.args().iter().position(|arg| arg == "**")
        && position + 1 != rule.args().len()
    {
        return Err(ManifestError::InvalidRule(format!(
            "process command `{command}`: `**` must be the last argument pattern"
        )));
    }
    Ok(())
}

fn validate_download_rule(rule: &DownloadRule) -> Result<(), ManifestError> {
    let host = rule.host();
    let host_ok = !host.is_empty()
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
        && !host.starts_with('.')
        && host.contains('.');
    if !host_ok {
        return Err(ManifestError::InvalidRule(format!(
            "download host `{host}`: give a host name such as github.com, without scheme, port or wildcard"
        )));
    }
    if !rule.path().starts_with('/') {
        return Err(ManifestError::InvalidRule(format!(
            "download path `{}`: it must start with `/`",
            rule.path()
        )));
    }
    Ok(())
}

/// A relative path inside the package, with one of `extensions` when given.
fn relative_path(text: &str, extensions: Option<&[&str]>) -> Option<PathBuf> {
    use std::path::Component;

    let path = Path::new(text);
    let stays_inside = path
        .components()
        .all(|component| matches!(component, Component::Normal(_) | Component::CurDir));
    let extension_ok = extensions.is_none_or(|extensions| {
        path.extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extensions.contains(&extension))
    });
    (!text.is_empty() && stays_inside && extension_ok).then(|| path.to_path_buf())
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
    relative_path(text, Some(&["wasm"]))
        .ok_or_else(|| ManifestError::InvalidComponentPath(text.to_owned()))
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
        assert_eq!(manifest.component(), Some(Path::new("plugin.wasm")));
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
        for api in ["0.4", "1.0"] {
            assert!(matches!(
                with(r#"api = "0.1""#, &format!(r#"api = "{api}""#)),
                Err(ManifestError::IncompatibleApi { .. })
            ));
        }
        assert!(with(r#"api = "0.1""#, r#"api = "0.1.7""#).is_ok());
        assert!(with(r#"api = "0.1""#, r#"api = "0.2""#).is_ok());
        assert!(with(r#"api = "0.1""#, r#"api = "0.3""#).is_ok());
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

    const V03: &str = r#"
        id = "dusk"
        name = "Dusk"
        version = "1.0.0"
        api = "0.3"
    "#;

    fn v03(rest: &str) -> Result<PluginManifest, ManifestError> {
        PluginManifest::parse(&format!("{V03}\n{rest}"))
    }

    #[test]
    fn component_server_options_are_scoped_and_only_accept_root_file_names() {
        let manifest = v03(r#"
            component = "plugin.wasm"
            [language-servers.example]
            additional-languages = ["javascript", "tsx"]
            project-files = ["sample.json", "sample.jsonc"]
            settings.example = { lint = true }
        "#)
        .unwrap();
        let server = manifest.language_server("example").unwrap();
        assert_eq!(server.additional_languages(), ["javascript", "tsx"]);
        assert_eq!(server.project_files(), ["sample.json", "sample.jsonc"]);
        assert_eq!(server.settings().unwrap()["example"]["lint"], true);
        assert!(manifest.language_server("other").is_none());
        assert!(v03("[language-servers.test]").is_err());
        for key in ["project-files", "exclude-project-files", "root-markers"] {
            for file in [
                "..",
                "../outside",
                "/absolute",
                "C:/file",
                "dir\\name",
                "tab\tname",
                "",
            ] {
                let body = format!(
                    r#"component = "plugin.wasm"
                    [language-servers.test]
                    {key} = ['{file}']"#
                );
                assert!(v03(&body).is_err(), "{body}");
            }
        }
    }

    #[test]
    fn parses_a_plugin_without_code() {
        let manifest = v03(r#"
            [grammars.xml]
            repository = "https://github.com/tree-sitter-grammars/tree-sitter-xml"
            rev = "0123456789ABCDEF0123456789abcdef01234567"
            path = "xml"

            [[languages]]
            id = "xml"
            name = "XML"
            grammar = "xml"
            files = ["*.xml", "*.svg"]
            queries = "languages/xml"
            line-comment = "//"
            block-comment = ["<!--", "-->"]
            brackets = [["<", ">"]]
            indent = "  "

            [[themes]]
            path = "themes/dusk.theme.json"

            [[color-schemes]]
            path = "schemes/Dusk.icls"

            [[keymaps]]
            path = "keymaps/VSCode.xml"

            [[actions]]
            id = "dusk.toggle"
            shortcut = "ctrl alt D"
            keymaps = { "Default for KDE" = "ctrl alt shift D" }
            "#)
        .unwrap();
        assert_eq!(manifest.component(), None);
        let c = manifest.contributions();
        let grammar = &c.grammars()[0];
        assert_eq!(grammar.name(), "xml");
        assert_eq!(grammar.rev(), "0123456789abcdef0123456789abcdef01234567");
        assert_eq!(grammar.path(), Some(Path::new("xml")));
        assert_eq!(grammar.wasm_path(), Path::new("grammars/xml.wasm"));
        let language = &c.languages()[0];
        assert_eq!(language.id(), "xml");
        assert_eq!(language.grammar(), Some("xml"));
        assert_eq!(language.files(), ["*.xml", "*.svg"]);
        assert_eq!(language.queries(), Some(Path::new("languages/xml")));
        assert_eq!(language.block_comment(), Some(("<!--", "-->")));
        assert_eq!(language.brackets(), [("<".to_owned(), ">".to_owned())]);
        assert_eq!(c.themes(), [PathBuf::from("themes/dusk.theme.json")]);
        assert_eq!(c.color_schemes(), [PathBuf::from("schemes/Dusk.icls")]);
        assert_eq!(c.keymaps(), [PathBuf::from("keymaps/VSCode.xml")]);
        let action = &c.actions()[0];
        assert_eq!(action.shortcut(), Some("ctrl alt D"));
        assert_eq!(action.keymaps()["Default for KDE"], "ctrl alt shift D");
    }

    #[test]
    fn a_plugin_needs_code_or_declarations() {
        assert_eq!(v03(""), Err(ManifestError::Empty));
        assert!(v03("component = \"plugin.wasm\"").is_ok());
        // Before 0.3 the component is required, and declarations are refused.
        assert!(matches!(
            with(r#"component = "plugin.wasm""#, ""),
            Err(ManifestError::Syntax(message)) if message.contains("component")
        ));
        assert!(matches!(
            with_capabilities("[[themes]]\npath = \"a.theme.json\""),
            Err(ManifestError::NeedsNewerApi { .. })
        ));
    }

    #[test]
    fn validates_declarations() {
        let grammar = |body: &str| v03(&format!("[grammars.xml]\n{body}"));
        let rev = "rev = \"0123456789abcdef0123456789abcdef01234567\"";
        for body in [
            format!("repository = \"http://example.com/g\"\n{rev}"),
            "repository = \"https://example.com/g\"\nrev = \"main\"".to_owned(),
            format!("repository = \"https://example.com/g\"\n{rev}\npath = \"../x\""),
        ] {
            assert!(
                matches!(grammar(&body), Err(ManifestError::InvalidGrammar { .. })),
                "{body}"
            );
        }
        for language in [
            "id = \"Bad\"\nname = \"B\"\nfiles = [\"*.b\"]",
            "id = \"b\"\nname = \" \"\nfiles = [\"*.b\"]",
            "id = \"b\"\nname = \"B\"",
            "id = \"b\"\nname = \"B\"\nfiles = [\"*.b\"]\nbrackets = [[\"(\", \"\"]]",
        ] {
            assert!(
                matches!(
                    v03(&format!("[[languages]]\n{language}")),
                    Err(ManifestError::InvalidLanguage { .. })
                ),
                "{language}"
            );
        }
        let twice = "[[languages]]\nid = \"b\"\nname = \"B\"\nfiles = [\"*.b\"]\n";
        assert!(matches!(
            v03(&format!("{twice}{twice}")),
            Err(ManifestError::InvalidLanguage { .. })
        ));
        for (table, path) in [
            ("themes", "/abs.theme.json"),
            ("themes", "dusk.icls"),
            ("color-schemes", "../Dusk.icls"),
            ("keymaps", "keymap.json"),
        ] {
            assert!(
                matches!(
                    v03(&format!("[[{table}]]\npath = \"{path}\"")),
                    Err(ManifestError::InvalidPath { .. })
                ),
                "{table} {path}"
            );
        }
        assert!(matches!(
            v03("[[actions]]\nid = \"a\"\nshortcut = \" \""),
            Err(ManifestError::InvalidRule(_))
        ));
    }

    #[test]
    fn parses_process_and_download_rules() {
        let manifest = v03(r#"
            component = "plugin.wasm"
            [[capabilities.process]]
            command = "rust-analyzer"
            [[capabilities.process]]
            command = "$data/bin/*"
            args = ["--version"]
            [[capabilities.download]]
            host = "github.com"
            path = "/rust-lang/rust-analyzer/releases/**"
            [[capabilities.download]]
            host = "objects.githubusercontent.com"
            "#)
        .unwrap();
        let capabilities = manifest.capabilities();
        assert!(capabilities.wants_process());
        assert_eq!(
            capabilities.process_rules(),
            [
                ProcessRule::new("rust-analyzer", vec!["**".into()]),
                ProcessRule::new("$data/bin/*", vec!["--version".into()]),
            ]
        );
        assert_eq!(capabilities.download_rules()[1].path(), "/**");

        // `process = true` is the any-rule, in every API version.
        let legacy = with_capabilities("[capabilities]\nprocess = true").unwrap();
        assert!(legacy.capabilities().process_rules()[0].is_any());
        // Rules need 0.3.
        assert!(matches!(
            with_capabilities("[[capabilities.process]]\ncommand = \"git\""),
            Err(ManifestError::NeedsNewerApi { .. })
        ));
        for bad in [
            "[[capabilities.process]]\ncommand = \"bin/tool\"",
            "[[capabilities.process]]\ncommand = \"git\"\nargs = [\"**\", \"x\"]",
            "[[capabilities.download]]\nhost = \"https://github.com\"",
            "[[capabilities.download]]\nhost = \"*.github.com\"",
            "[[capabilities.download]]\nhost = \"github.com\"\npath = \"releases\"",
        ] {
            assert!(
                matches!(
                    v03(&format!("component = \"plugin.wasm\"\n{bad}")),
                    Err(ManifestError::InvalidRule(_))
                ),
                "{bad}"
            );
        }
    }

    #[test]
    fn new_rules_count_as_growth() {
        let any = RequestedCapabilities::from_parts(
            Vec::new(),
            EditorAccess::None,
            vec![ProcessRule::any()],
            Vec::new(),
        );
        let git = RequestedCapabilities::from_parts(
            Vec::new(),
            EditorAccess::None,
            vec![ProcessRule::new("git", vec!["**".into()])],
            Vec::new(),
        );
        let download = RequestedCapabilities::from_parts(
            Vec::new(),
            EditorAccess::None,
            vec![ProcessRule::new("git", vec!["**".into()])],
            vec![DownloadRule::new("github.com", "/**")],
        );
        assert!(git.grew_from(&any));
        assert!(!git.grew_from(&git));
        assert!(download.grew_from(&git));
        assert!(!git.grew_from(&download));
    }
}
