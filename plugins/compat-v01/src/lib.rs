//! Test fixture: a plugin built against the frozen API 0.1 WIT
//! (`crates/plugin-host/wit/0.1`), so the host test can check that 0.1
//! components still load and work. Not a sample to copy.

wit_bindgen::generate!({
    path: "../../crates/plugin-host/wit/0.1",
    world: "plugin-world",
});

use exports::intelicraft::plugin::plugin::Guest;
use intelicraft::plugin::{
    actions, notifications, settings,
    types::{ActionSpec, Notification, NotificationKind, PluginContext, UiEvent},
};

fn report(title: &str, body: String) {
    notifications::show(&Notification {
        kind: NotificationKind::Information,
        title: title.to_owned(),
        body,
        actions: Vec::new(),
    });
}

struct Compat;

impl Guest for Compat {
    fn activate(context: PluginContext) -> Result<(), String> {
        actions::register(&ActionSpec {
            id: "compat.ping".into(),
            text: "Compat: Ping".into(),
            description: None,
            icon: None,
            contexts: Vec::new(),
        })
        .map_err(|error| format!("{error:?}"))?;
        report("compat.activated", context.api_version);
        Ok(())
    }

    fn deactivate() {}

    fn on_action(id: String) {
        let count = settings::get("count")
            .and_then(|json| json.parse::<u32>().ok())
            .unwrap_or(0)
            + 1;
        let stored = settings::set("count", &count.to_string());
        report(&id, format!("pong {count} {}", stored.is_ok()));
    }

    fn on_ui_event(_tool_window_id: String, _node_id: String, _event: UiEvent) {}

    fn on_settings_changed(key: String, value: Option<String>) {
        report(
            "settings-changed",
            format!("{key}={}", value.unwrap_or_default()),
        );
    }
}

export!(Compat);
