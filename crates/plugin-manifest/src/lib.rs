//! What Intelicraft knows about a plugin without running it: its manifest
//! (`plugin.toml`, with its settings schema) and the marketplace index that
//! lists it.
//!
//! The plugin host and the marketplace server both build on this crate; it
//! has no WebAssembly runtime or UI dependencies.

pub mod index;
pub mod manifest;
pub mod schema;

pub use manifest::{
    API_VERSION, ActionShortcuts, Contributions, DownloadRule, EditorAccess, FsAccess, FsRequest,
    FsRootKind, GrammarSource, LanguageDecl, LanguageServerOptions, MANIFEST_FILE_NAME,
    ManifestError, PluginManifest, ProcessRule, RequestedCapabilities, is_api_supported,
};
pub use schema::{
    EnumOption, MAX_SETTINGS_FIELDS, SchemaError, SettingField, SettingKind, SettingsSchema,
};
