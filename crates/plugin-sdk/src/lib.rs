//! Guest-side SDK for Intelicraft plugins, API 0.3.
//!
//! An Intelicraft plugin is a WebAssembly component targeting the
//! `intelicraft:plugin@0.3.0` `plugin-world` world (see `/wit`); put
//! `api = "0.3"` in its `plugin.toml`. (A plugin made only of declarations,
//! such as a theme or a grammar, needs no component and no SDK.) This crate wraps the
//! `wit-bindgen` bindings for that world with a [`Plugin`] trait, the
//! [`export_plugin!`] macro and builders for the common records.
//!
//! ```ignore
//! use plugin_sdk::{Plugin, PluginContext, actions::Action, notifications::Notification};
//!
//! struct Hello;
//!
//! impl Plugin for Hello {
//!     fn activate(_context: &PluginContext) -> Result<Self, String> {
//!         Action::new("hello.greet", "Hello: Greet").register()?;
//!         Ok(Self)
//!     }
//!
//!     fn on_action(&mut self, id: &str) {
//!         if id == "hello.greet" {
//!             Notification::info("Hello", "Hello from WebAssembly").show();
//!         }
//!     }
//! }
//!
//! plugin_sdk::export_plugin!(Hello);
//! ```
//!
//! Build with `cargo build --target wasm32-wasip2 --release` from a crate
//! with `crate-type = ["cdylib"]`; the output is already a component.

/// The raw `wit-bindgen` bindings of the `plugin` world. Prefer the wrappers
/// in the sibling modules; this is the escape hatch.
#[allow(missing_docs, clippy::all)]
pub mod bindings {
    wit_bindgen::generate!({
        path: "../../wit",
        world: "plugin-world",
        pub_export_macro: true,
        export_macro_name: "__export_plugin_world",
        default_bindings_module: "plugin_sdk::bindings",
    });
}

pub mod actions;
pub mod downloads;
pub mod editor;
pub mod events;
pub mod fs;
pub mod language;
pub mod log;
pub mod menus;
pub mod notifications;
pub mod process;
pub mod settings;
pub mod status_bar;
pub mod tool_windows;
pub mod ui;

pub use bindings::intelicraft::plugin::types::{
    Capabilities, EditorAccess, FsAccess, FsRoot, FsRootKind, HostError, PluginContext, Position,
    Range, TextEdit, UiEvent,
};

/// Result of a host call.
pub type HostResult<T> = Result<T, HostError>;

impl From<HostError> for String {
    fn from(error: HostError) -> Self {
        error.to_string()
    }
}

/// A plugin's behavior. Implement it and pass the type to [`export_plugin!`].
///
/// The host calls one method at a time, on the plugin's own thread. Each call
/// has a deadline (a few seconds); do long work in small steps.
pub trait Plugin: Send + Sized + 'static {
    /// Creates the plugin and registers its contributions. An error disables
    /// the plugin and is shown to the user.
    fn activate(context: &PluginContext) -> Result<Self, String>;

    /// Called before the plugin is disabled or unloaded. The host removes the
    /// plugin's registrations itself.
    fn deactivate(&mut self) {}

    /// An action this plugin registered was run.
    fn on_action(&mut self, id: &str) {
        let _ = id;
    }

    /// The user interacted with a node of one of this plugin's tool windows.
    fn on_ui_event(&mut self, tool_window_id: &str, node_id: &str, event: UiEvent) {
        let _ = (tool_window_id, node_id, event);
    }

    /// A setting was changed from outside the plugin; `value` is JSON text,
    /// or `None` when the setting was removed.
    fn on_settings_changed(&mut self, key: &str, value: Option<&str>) {
        let _ = (key, value);
    }

    /// An editor event of a kind the plugin subscribed to with
    /// [`events::subscribe`] (API 0.2).
    fn on_event(&mut self, event: events::EditorEvent) {
        let _ = event;
    }

    /// A download started with [`downloads::Download::start`] ended (API
    /// 0.3): the absolute path of the file or directory it produced, or why
    /// it failed.
    fn on_download_finished(&mut self, id: u64, outcome: Result<&str, &str>) {
        let _ = (id, outcome);
    }
}

/// Exports a [`Plugin`] implementation as the component's `plugin` interface.
///
/// Use it once, at the crate root of a `cdylib` crate.
#[macro_export]
macro_rules! export_plugin {
    ($plugin:ty) => {
        #[doc(hidden)]
        mod __intelicraft_plugin_export {
            use super::*;
            use $crate::bindings::exports::intelicraft::plugin::plugin::Guest;

            static INSTANCE: ::std::sync::Mutex<::core::option::Option<$plugin>> =
                ::std::sync::Mutex::new(::core::option::Option::None);

            fn with(run: impl FnOnce(&mut $plugin)) {
                if let Some(plugin) = INSTANCE.lock().unwrap().as_mut() {
                    run(plugin);
                }
            }

            pub struct Export;

            impl Guest for Export {
                fn activate(
                    context: $crate::PluginContext,
                ) -> ::core::result::Result<(), ::std::string::String> {
                    let plugin = <$plugin as $crate::Plugin>::activate(&context)?;
                    *INSTANCE.lock().unwrap() = Some(plugin);
                    Ok(())
                }

                fn deactivate() {
                    if let Some(mut plugin) = INSTANCE.lock().unwrap().take() {
                        $crate::Plugin::deactivate(&mut plugin);
                    }
                }

                fn on_action(id: ::std::string::String) {
                    with(|plugin| $crate::Plugin::on_action(plugin, &id));
                }

                fn on_ui_event(
                    tool_window_id: ::std::string::String,
                    node_id: ::std::string::String,
                    event: $crate::UiEvent,
                ) {
                    with(|plugin| {
                        $crate::Plugin::on_ui_event(plugin, &tool_window_id, &node_id, event)
                    });
                }

                fn on_settings_changed(
                    key: ::std::string::String,
                    value: ::core::option::Option<::std::string::String>,
                ) {
                    with(|plugin| {
                        $crate::Plugin::on_settings_changed(plugin, &key, value.as_deref())
                    });
                }

                fn on_event(event: $crate::events::EditorEvent) {
                    with(|plugin| $crate::Plugin::on_event(plugin, event));
                }

                fn on_download_finished(
                    id: u64,
                    outcome: ::core::result::Result<::std::string::String, ::std::string::String>,
                ) {
                    with(|plugin| {
                        $crate::Plugin::on_download_finished(
                            plugin,
                            id,
                            outcome.as_deref().map_err(::std::string::String::as_str),
                        )
                    });
                }
            }

            $crate::bindings::__export_plugin_world!(Export with_types_in $crate::bindings);
        }
    };
}
