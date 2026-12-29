//! Hands the settings of the feature pages to the features: whenever the
//! [`settings::SettingsStore`] changes (Apply, OK), the editor options,
//! the commit message rules, the debug adapter paths, the notification
//! display types, the file colors, the language servers and the Advanced
//! Settings toggles follow.

use std::collections::HashMap;
use std::path::PathBuf;

use gpui_kit::{App, SharedString};
use settings::{FileColor, SettingsStore, UserSettings};

/// The debug adapters' tool names: Settings › Debugger sets their paths.
const CODELLDB_TOOL: &str = "codelldb";
const JS_DEBUG_TOOL: &str = "js-debug";
const BUN_DEBUG_TOOL: &str = "bun-vscode";

/// Syncs now and after every change.
pub(crate) fn install(cx: &mut App) {
    sync(cx);
    cx.observe_global::<SettingsStore>(sync).detach();
    publish_language_servers(cx);
    trace_keystrokes(cx);
}

fn sync(cx: &mut App) {
    let Some(settings) = cx
        .try_global::<SettingsStore>()
        .map(|store| store.settings().clone())
    else {
        return;
    };
    crate::external_tools::sync(&settings, cx);
    editor::set_editor_options(editor_options(&settings), cx);
    let build = settings.build_tools;
    run::set_build_options(build.release, build.workspace, build.offline, cx);
    vcs::set_commit_message_rules(commit_rules(&settings), cx);
    sync_debugger(&settings, cx);
    workspace::set_notification_display_types(
        settings
            .notifications
            .groups
            .iter()
            .map(|(group, display)| {
                (
                    SharedString::from(group.clone()),
                    settings::display_to(*display),
                )
            }),
        cx,
    );
    project::FileColors::set(file_colors(&settings), cx);
    sync_language_servers(&settings, cx);
    sync_update_checks(&settings, cx);
}

/// Editor › Font, Editor › General.
pub(crate) fn editor_options(settings: &UserSettings) -> editor::EditorOptions {
    let general = &settings.editor_general;
    editor::EditorOptions {
        font_family: settings.editor.font_family.clone(),
        font_size: settings.editor.font_size,
        line_spacing: settings.editor.line_height,
        caret_blinking: general.caret_blinking,
        caret_blink_period_ms: general.caret_blink_period_ms,
        soft_wraps: general.soft_wraps,
        soft_wrap_files: general.soft_wrap_files.clone(),
        smart_home: general.smart_home,
        local_history: general.local_history,
        strip_trailing_spaces: match general.strip_trailing_spaces {
            settings::StripTrailingSpaces::None => editor::StripTrailingSpaces::None,
            settings::StripTrailingSpaces::Modified => editor::StripTrailingSpaces::Modified,
            settings::StripTrailingSpaces::All => editor::StripTrailingSpaces::All,
        },
        keep_trailing_spaces_on_caret_line: general.keep_trailing_spaces_on_caret_line,
        remove_trailing_blank_lines: general.remove_trailing_blank_lines,
        ensure_line_feed: general.ensure_line_feed,
    }
}

fn commit_rules(settings: &UserSettings) -> vcs::CommitMessageRules {
    let commit = &settings.commit;
    vcs::CommitMessageRules {
        blank_line_between_subject_and_body: commit.blank_line_between_subject_and_body,
        subject_limit: commit
            .limit_subject_line
            .then_some(commit.subject_line_length as usize),
        body_limit: commit
            .limit_body_line
            .then_some(commit.body_line_length as usize),
        wrap_body: commit.limit_body_line && commit.wrap_body,
    }
}

fn sync_debugger(settings: &UserSettings, cx: &mut App) {
    let debugger = &settings.debugger;
    let locator = debugger::tool_locator(cx);
    for (tool, path) in [
        (CODELLDB_TOOL, &debugger.codelldb_path),
        (JS_DEBUG_TOOL, &debugger.js_debug_path),
        (BUN_DEBUG_TOOL, &debugger.bun_debug_path),
    ] {
        let path = Some(path.trim())
            .filter(|path| !path.is_empty())
            .map(PathBuf::from);
        locator.set_override(tool, path);
    }
}

fn file_colors(settings: &UserSettings) -> project::FileColors {
    let colors = &settings.file_colors;
    project::FileColors {
        enabled: colors.enabled,
        project_view: colors.use_in_project_view,
        editor_tabs: colors.use_in_editor_tabs,
        rules: colors
            .rules
            .iter()
            .map(|rule| {
                let scope = match rule.scope.as_str() {
                    settings::TESTS_SCOPE => project::FileScope::Tests,
                    settings::NON_PROJECT_SCOPE => project::FileScope::NonProject,
                    name => project::FileScope::Pattern(
                        settings
                            .scopes
                            .get(name)
                            .cloned()
                            .unwrap_or_else(|| name.to_owned()),
                    ),
                };
                let color = match rule.color {
                    FileColor::Yellow => project::FileColorName::Yellow,
                    FileColor::Green => project::FileColorName::Green,
                    FileColor::Orange => project::FileColorName::Orange,
                    FileColor::Rose => project::FileColorName::Rose,
                    FileColor::Violet => project::FileColorName::Violet,
                    FileColor::Blue => project::FileColorName::Blue,
                    _ => project::FileColorName::Gray,
                };
                (scope, color)
            })
            .collect(),
    }
}

fn sync_language_servers(settings: &UserSettings, cx: &mut App) {
    let Some(languages) = crate::Intelicraft::language_servers(cx) else {
        return;
    };
    let overrides: HashMap<SharedString, crate::language_servers::ServerOverride> = settings
        .language_servers
        .servers
        .iter()
        .map(|(id, server)| {
            let path = Some(server.path.trim())
                .filter(|path| !path.is_empty())
                .map(PathBuf::from);
            (
                SharedString::from(id.clone()),
                crate::language_servers::ServerOverride {
                    disabled: !server.enabled,
                    path,
                },
            )
        })
        .collect();
    languages.update(cx, |languages, cx| languages.set_overrides(overrides, cx));
}

/// Lists the language servers on Settings › Language Servers, now and when
/// plugins register more.
fn publish_language_servers(cx: &mut App) {
    let Some(languages) = crate::Intelicraft::language_servers(cx) else {
        return;
    };
    settings::set_language_server_monitor(
        languages.read(cx).manager().clone(),
        |window, cx| {
            let session = crate::Intelicraft::session(window.window_handle(), cx)?;
            Some(session.read(cx).root().to_path_buf())
        },
        |key, cx| {
            if let Some(languages) = crate::Intelicraft::language_servers(cx) {
                languages.update(cx, |languages, cx| languages.restart(key, cx));
            }
        },
        cx,
    );
    let publish = |languages: &gpui_kit::Entity<crate::LanguageServers>, cx: &mut App| {
        let servers = languages
            .read(cx)
            .servers()
            .into_iter()
            .map(|(config, origin)| settings::LanguageServerInfo {
                id: config.id().to_string(),
                command: config.command().display().to_string(),
                origin: origin.to_string(),
            })
            .collect();
        settings::set_language_server_catalog(servers, cx);
    };
    publish(&languages, cx);
    cx.observe(&languages, move |languages, cx| publish(&languages, cx))
        .detach();
}

fn sync_update_checks(settings: &UserSettings, cx: &mut App) {
    let Some(marketplace) =
        crate::Intelicraft::plugins(cx).and_then(|plugins| plugins.marketplace().cloned())
    else {
        return;
    };
    let enabled = settings.advanced.plugin_update_checks;
    marketplace.update(cx, |marketplace, cx| {
        match (enabled, marketplace.is_checking_for_updates()) {
            (true, false) => marketplace.start_update_checks(cx),
            (false, true) => marketplace.stop_update_checks(),
            _ => {}
        }
    });
}

/// Advanced Settings › "Log keystrokes and the actions they run", or
/// `INTELICRAFT_TRACE_KEYS=1`: each keystroke and the action it dispatched,
/// on standard error.
fn trace_keystrokes(cx: &mut App) {
    let from_env = std::env::var_os("INTELICRAFT_TRACE_KEYS").is_some();
    cx.observe_keystrokes(move |event, _, cx| {
        let on = from_env
            || cx
                .try_global::<SettingsStore>()
                .is_some_and(|store| store.settings().advanced.trace_keystrokes);
        if on {
            eprintln!(
                "keystroke {:?} -> {:?}",
                event.keystroke,
                event.action.as_ref().map(|action| action.name())
            );
        }
    })
    .detach();
}

#[cfg(test)]
mod scope_tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn file_colors_resolve_named_scopes_against_each_project_root() {
        let mut settings = UserSettings::default();
        settings.scopes.insert("Manual".into(), "docs/**".into());
        settings.file_colors.rules = vec![settings::FileColorRule::new("Manual", FileColor::Blue)];
        let colors = file_colors(&settings);
        let scope = &colors.rules[0].0;
        let file = Path::new("/app/docs/intro.md");
        assert!(scope.contains(file, Some(Path::new("/app"))));
        assert!(!scope.contains(file, Some(Path::new("/other"))));
        assert!(!scope.contains(Path::new("/app/src/main.rs"), Some(Path::new("/app"))));
    }
}
