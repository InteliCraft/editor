//! Settings changes only update the menu. A tool gets the current file
//! and project when its action is explicitly invoked in that window.

use actions::{ActionRegistry, ActionSpec, GroupAnchor, TOOLS_MENU};
use anyhow::{Context as _, Result};
use gpui_kit::component::WindowExt as _;
use gpui_kit::{App, Global, Window};
use run::{RunConfiguration, RunController, ShellSettings};
use settings::{SettingsPage, SettingsStore, UserSettings};

use crate::{FileTab, Workspace};

#[derive(Default)]
struct RegisteredTools(Vec<String>);
impl Global for RegisteredTools {}

pub(crate) fn sync(settings: &UserSettings, cx: &mut App) {
    const CONFIGURE: &str = "Intelicraft.ConfigureExternalTools";
    let entries = settings
        .external_tools
        .keys()
        .map(|name| format!("Intelicraft.ExternalTool.{name}"))
        .collect::<Vec<_>>();
    let old = std::mem::replace(
        &mut cx.default_global::<RegisteredTools>().0,
        entries.clone(),
    );
    let registry = ActionRegistry::global_mut(cx);
    for id in old {
        registry.unregister(&id);
    }
    registry.register(ActionSpec::new(CONFIGURE, "Configure External Tools…"));
    registry.on_run(CONFIGURE, |window, cx| {
        settings::open_settings(SettingsPage::ExternalTools, window, cx)
    });
    registry.add_to_group(TOOLS_MENU, CONFIGURE, GroupAnchor::Last);
    for (name, id) in settings.external_tools.keys().cloned().zip(entries) {
        registry.register(
            ActionSpec::new(id.clone(), format!("Run {name}"))
                .with_description("Run external tool in this project"),
        );
        registry.add_to_group(TOOLS_MENU, id.clone(), GroupAnchor::Last);
        registry.on_run(id, move |window, cx| {
            if let Err(error) = launch(&name, window, cx) {
                let message = format!("{error:#}");
                window.open_alert_dialog(cx, move |dialog, _, _| {
                    dialog
                        .title("Cannot Run External Tool")
                        .description(message.clone())
                });
            }
        });
    }
}

fn launch(name: &str, window: &mut Window, cx: &mut App) -> Result<()> {
    let controller =
        RunController::for_window(window, cx).context("Open a project before running tools.")?;
    let file = Workspace::for_window(window, cx)
        .and_then(|workspace| workspace.read(cx).active_item(cx))
        .and_then(|item| FileTab::of(item.as_ref()))
        .map(|tab| tab.read(cx).path().to_owned());
    let settings = SettingsStore::global(cx).settings();
    let tool = settings
        .external_tools
        .get(name)
        .context("This tool has been removed.")?;
    let (script, cwd) = tool.command(
        controller.read(cx).root(),
        file.as_deref(),
        &settings.path_variables,
    )?;
    let config = RunConfiguration::shell(
        format!("External Tool — {name}"),
        ShellSettings::new(script),
    )
    .working_dir(cwd);
    controller.update(cx, |controller, cx| controller.run(config, window, cx));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui_kit::test]
    fn applying_tools_registers_and_removes_menu_actions(cx: &mut gpui_kit::TestAppContext) {
        cx.update(|cx| {
            actions::init(cx);
            let mut settings = UserSettings::default();
            settings
                .external_tools
                .insert("Check File".into(), Default::default());
            sync(&settings, cx);
            sync(&settings, cx);
            let id = "Intelicraft.ExternalTool.Check File";
            let registry = ActionRegistry::global(cx);
            assert!(registry.has_handler(id));
            assert_eq!(
                registry
                    .group_additions(TOOLS_MENU)
                    .iter()
                    .filter(|(action, _)| action.as_str() == id)
                    .count(),
                1
            );
            settings.external_tools.clear();
            sync(&settings, cx);
            assert!(!ActionRegistry::global(cx).has_handler(id));
        });
    }
}
