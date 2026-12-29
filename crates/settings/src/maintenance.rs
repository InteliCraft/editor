//! User-controlled plugin recommendations and a local settings restore point.
use gpui_kit::component::WindowExt as _;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, SharedString, div};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::Path;

use crate::{
    SettingsDialog, SettingsStore, UserSettings,
    widgets::{CheckBox, PushButton, group_title},
};

/// Plugin preferences saved alongside other IDE settings.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginPreferences {
    pub suggestions: bool,
    pub required: BTreeSet<String>,
}
impl Default for PluginPreferences {
    fn default() -> Self {
        Self {
            suggestions: true,
            required: BTreeSet::new(),
        }
    }
}

fn backup(path: &Path, settings: &UserSettings) -> anyhow::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?
    }
    let mut options = std::fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let tmp = path.with_extension(format!("bak-{}", std::process::id()));
    let mut file = options.open(&tmp)?;
    let result = file
        .write_all(settings.to_toml().as_bytes())
        .and_then(|_| file.sync_all())
        .and_then(|_| std::fs::rename(&tmp, path));
    if result.is_err() {
        let _ = std::fs::remove_file(tmp);
    }
    Ok(result?)
}

impl SettingsDialog {
    pub(crate) fn render_mcp(&self, cx: &mut Context<Self>) -> AnyElement {
        let page = div().flex().flex_col().gap_3();
        if self.page() == crate::SettingsPage::McpServer {
            return page
                .child(
                    CheckBox::new("enable-local-mcp")
                        .label("Allow local MCP clients to query editor metadata")
                        .checked(self.pending.mcp_enabled)
                        .on_click(cx.listener(|this, enabled: &bool, _, cx| {
                            this.pending.mcp_enabled = *enabled;
                            cx.notify();
                        })),
                )
                .child("Clients can list built-in languages and installed plugin IDs and versions. Each client starts a local process over standard input and output. Project files and commands are unavailable.")
                .child("Changes apply when the client starts its next server process.")
                .child(PushButton::new("configure-mcp-clients", "Client Setup").on_click(cx.listener(|this, _, _, cx| this.select_page(crate::SettingsPage::McpClients, cx))))
                .into_any_element();
        }
        let Ok(path) = std::env::current_exe() else {
            return page
                .child("Cannot locate the editor executable.")
                .into_any_element();
        };
        let config = serde_json::json!({"mcpServers":{"intelicraft":{"command":path.to_string_lossy(),"args":["--mcp"]}}});
        let text = serde_json::to_string_pretty(&config).expect("a JSON object");
        page.child(group_title("Local Client Setup", cx))
            .child("For clients that use mcpServers, merge this entry into your client configuration. Enable MCP Server, apply the setting, then restart your client.")
            .child(text.clone())
            .child(PushButton::new("copy-mcp-config", "Copy Configuration").on_click(move |_, _, cx| cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(text.clone()))))
            .into_any_element()
    }

    pub(crate) fn render_required_plugins(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut items = BTreeMap::new();
        if let Some(slot) = crate::plugins::slot(cx) {
            let manager = slot.manager.read(cx);
            for info in manager.plugins() {
                let state = if info.is_enabled() {
                    "Enabled"
                } else {
                    "Inactive"
                };
                items.insert(
                    info.id().to_owned(),
                    format!("{} · {state}", info.manifest().name()),
                );
            }
        }
        for id in &self.pending.plugins.required {
            items
                .entry(id.clone())
                .or_insert_with(|| format!("{id} · Missing"));
        }
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                CheckBox::new("plugin-suggestions")
                    .label("Recommend plugins for files I open")
                    .checked(self.pending.plugins.suggestions)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.pending.plugins.suggestions = *checked;
                        cx.notify();
                    })),
            )
            .child(group_title("Required Plugins", cx))
            .child("Notify me when a project opens if a selected plugin is missing or disabled.")
            .when(items.is_empty(), |el| {
                el.child("Install a plugin to add it here.")
            })
            .children(items.into_iter().map(|(id, label)| {
                CheckBox::new(SharedString::from(format!("require-{id}")))
                    .label(label)
                    .checked(self.pending.plugins.required.contains(&id))
                    .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                        if *checked {
                            this.pending.plugins.required.insert(id.clone());
                        } else {
                            this.pending.plugins.required.remove(&id);
                        }
                        cx.notify();
                    }))
            }))
            .into_any_element()
    }

    pub(crate) fn render_backups(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(store) = cx.try_global::<SettingsStore>() else {
            return div()
                .child("Settings storage is unavailable.")
                .into_any_element();
        };
        let Some(path) = store.path().map(crate::backup_path) else {
            return div()
                .child("Settings are kept in memory for this session.")
                .into_any_element();
        };
        let settings = store.settings().clone();
        let target = path.clone();
        let view = cx.weak_entity();
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(group_title("Local Settings Backup", cx))
            .child("Save the applied settings on this machine. A new backup replaces the previous one. Plugins, keymaps and project files are separate.")
            .child(path.display().to_string())
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_2()
                    .child(PushButton::new("save-settings-backup", "Back Up Settings").on_click(cx.listener(move |this, _, window, cx| {
                        let target = target.clone();
                        let settings = settings.clone();
                        this.backup_message = Some("Saving…".into());
                        cx.notify();
                        cx.spawn_in(window, async move |view, cx| {
                            let result = cx.background_spawn(async move { backup(&target, &settings) }).await;
                            let _ = view.update(cx, |dialog, cx| {
                                dialog.backup_message = Some(match result {
                                    Ok(()) => "Backup saved".into(),
                                    Err(e) => format!("Could not save backup. {e}").into(),
                                });
                                cx.notify();
                            });
                        })
                        .detach();
                    })))
                    .child(PushButton::new("restore-settings-backup", "Restore Backup…").on_click(move |_, window, cx| {
                        let path = path.clone();
                        let view = view.clone();
                        window.open_alert_dialog(cx, move |alert, _, _| {
                            let path = path.clone();
                            let view = view.clone();
                            alert
                                .title("Restore the local settings backup?")
                                .description("This replaces the applied settings and closes Settings. Unsaved settings changes will be lost.")
                                .show_cancel(true)
                                .ok_text("Restore")
                                .on_ok(move |_, window, cx| {
                                    let result = std::fs::read_to_string(&path)
                                        .map_err(anyhow::Error::from)
                                        .and_then(|text| UserSettings::parse(&text))
                                        .and_then(|settings| crate::apply_settings(settings, cx));
                                    let view = view.clone();
                                    window.defer(cx, move |window, cx| {
                                        let _ = view.update(cx, |dialog, cx| match result {
                                            Ok(()) => dialog.close(window, cx),
                                            Err(e) => {
                                                dialog.backup_message = Some(format!("Could not restore backup. {e}").into());
                                                cx.notify();
                                            }
                                        });
                                    });
                                    true
                                })
                        });
                    })),
            )
            .children(self.backup_message.clone().map(|message| div().child(message)))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn backup_roundtrips_and_replaces_preferences() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.bak");
        let mut settings = UserSettings::default();
        backup(&file, &settings).unwrap();
        settings.plugins.suggestions = false;
        settings.plugins.required.insert("lang-go".into());
        backup(&file, &settings).unwrap();
        assert_eq!(
            UserSettings::parse(&std::fs::read_to_string(file).unwrap()).unwrap(),
            settings
        );
    }
}
