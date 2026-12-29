//! The WebAssembly plugin host of Intelicraft.
//!
//! Plugins are WebAssembly components targeting the `intelicraft:plugin`
//! world defined in `/wit`, described by a `plugin.toml` manifest and run by
//! Wasmtime. They are sandboxed and capability-based: a plugin sees only the
//! directories, editor access and process rights it requested and was
//! granted, never the network.
//!
//! # Threading
//!
//! Each enabled plugin has its own OS thread, `Store` and instance, and
//! Wasmtime is used synchronously there. The UI thread never calls into a
//! plugin and never waits for one:
//!
//! * UI thread to plugin: [`PluginManager`] queues a command (run an action,
//!   deliver a UI event) on the plugin's channel and returns.
//! * Plugin to UI thread: host functions push messages into a channel that a
//!   foreground task of the manager drains, applying each one as an ordinary
//!   GPUI update and emitting a [`PluginEvent`].
//! * Host functions that need an answer from the UI thread (editor access,
//!   claiming an action id) block the plugin's thread, not the UI's.
//!
//! Dedicated threads rather than async Wasmtime on GPUI's executor: a plugin
//! computes for as long as it likes between host calls, so it must not sit
//! on a shared executor thread; and with one call at a time per plugin there
//! is nothing for async to multiplex.
//!
//! # Sandbox
//!
//! Every call into a plugin has a wall-clock deadline enforced by epoch
//! interruption, and memory and tables are capped ([`SandboxLimits`]). A
//! plugin that traps, overruns or fails to activate becomes
//! [`PluginStatus::Failed`], its contributions are removed, and the IDE
//! carries on.
//!
//! # Use
//!
//! ```no_run
//! # use gpui_kit::{App, AppContext as _};
//! # use plugin_host::{PluginHostConfig, PluginManager, PluginEvent};
//! # fn setup(cx: &mut App) {
//! actions::init(cx);
//! let plugins = cx.new(|cx| {
//!     let mut manager = PluginManager::new(PluginHostConfig::for_user(), cx);
//!     // Discovers the packages and starts those the user left enabled.
//!     manager.start(cx);
//!     manager
//! });
//! cx.subscribe(&plugins, |_plugins, event: &PluginEvent, _cx| match event {
//!     PluginEvent::ToolWindowRegistered { tool_window } => { /* add a stripe button */ }
//!     PluginEvent::NotificationRequested { notification, .. } => { /* show a balloon */ }
//!     _ => {}
//! })
//! .detach();
//! # }
//! ```

mod downloads;
// The manifest model lives in `plugin-manifest`, shared with the marketplace
// server; `crate::manifest` and `crate::schema` keep naming it here.
use plugin_manifest::{manifest, schema};
mod hosts;
mod manager;
pub mod marketplace;
mod model;
mod package;
mod rules;
mod runtime;
mod settings;
mod state;
#[cfg(feature = "test-support")]
#[doc(hidden)]
pub mod testing;
mod ui;

pub use hosts::{
    EditorHost, InMemoryEditorHost, LanguageHost, NoEditorHost, NoLanguageHost,
    RecordingLanguageHost, apply_text_edits, offset_of,
};
pub use manager::{
    DOCUMENT_CHANGE_DEBOUNCE, DiscoveryError, InstallOutcome, PermissionRequest, PluginDownload,
    PluginError, PluginEvent, PluginHostConfig, PluginInfo, PluginManager, PluginStatus,
};
pub use manifest::{
    API_VERSION, ActionShortcuts, Contributions, DownloadRule, EditorAccess, FsAccess, FsRequest,
    FsRootKind, GrammarSource, LanguageDecl, LanguageServerOptions, MANIFEST_FILE_NAME,
    ManifestError, PluginManifest, ProcessRule, RequestedCapabilities, is_api_supported,
};
pub use model::{
    AppearanceFile, ColorSchemeFragment, DeclaredLanguage, EditorEvent, EditorEventKind, Grammar,
    HostError, LanguageGrammar, LanguageQueries, LogLevel, LspServerConfig, Notification,
    NotificationAction, NotificationKind, PluginMenu, QueryFiles, SchemeMapping, StatusWidget,
    TextEdit, TextPosition, TextRange, ToolWindow, ToolWindowAnchor,
};
pub use package::{
    ExpectedDigest, InstallError, STAGING_DIR_NAME, StagedPackage, file_digest, stage_dir,
    stage_zip,
};
pub use rules::CapabilityRule;
pub use runtime::SandboxLimits;
pub use schema::{
    EnumOption, MAX_SETTINGS_FIELDS, SchemaError, SettingField, SettingKind, SettingsSchema,
};
pub use state::{PermissionGrant, STATE_FILE_NAME};
pub use ui::{
    FlatUiNode, MAX_UI_DEPTH, MAX_UI_ITEMS, MAX_UI_NODES, UiEvent, UiKind, UiListItem, UiNode,
    UiTreeError, UiTreeItem,
};
