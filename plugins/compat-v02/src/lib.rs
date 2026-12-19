//! Test fixture: a plugin built against the frozen API 0.2 WIT
//! (`crates/plugin-host/wit/0.2`), so the host test can check that 0.2
//! components, with their editor events, still load and work. Not a sample
//! to copy.

wit_bindgen::generate!({
    path: "../../crates/plugin-host/wit/0.2",
    world: "plugin-world",
});

use exports::intelicraft::plugin::plugin::Guest;
use intelicraft::plugin::{
    actions, events, notifications,
    types::{
        ActionSpec, EditorEvent, EditorEventKind, Notification, NotificationKind, PluginContext,
        UiEvent,
    },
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
            id: "compat2.ping".into(),
            text: "Compat 0.2: Ping".into(),
            description: None,
            icon: None,
            contexts: Vec::new(),
        })
        .map_err(|error| format!("{error:?}"))?;
        events::subscribe(&[EditorEventKind::ActiveEditorChanged])
            .map_err(|error| format!("{error:?}"))?;
        report("compat2.activated", context.api_version);
        Ok(())
    }

    fn deactivate() {}

    fn on_action(id: String) {
        report(&id, "pong".into());
    }

    fn on_ui_event(_tool_window_id: String, _node_id: String, _event: UiEvent) {}

    fn on_settings_changed(_key: String, _value: Option<String>) {}

    fn on_event(event: EditorEvent) {
        if let EditorEvent::ActiveEditorChanged(document) = event {
            report("compat2.active", document.unwrap_or_default());
        }
    }
}

export!(Compat);
