//! Infer a suggestion from the open file and the project's root markers.
//! Never fetch an index just to show a recommendation.
use actions::ActionRegistry;
use gpui_kit::{AppContext as _, Context, Global, SharedString, Window};
use serde::Deserialize;
use std::{collections::HashSet, path::Path, sync::LazyLock};

use crate::{FileTab, Intelicraft};

#[derive(Deserialize)]
struct Rules {
    plugin: Vec<Rule>,
}

#[derive(Deserialize)]
struct Rule {
    id: String,
    languages: Vec<String>,
    #[serde(default)]
    project_files: Vec<String>,
}

fn candidate(language: &str, root: &Path) -> Option<&'static str> {
    static RULES: LazyLock<Rules> = LazyLock::new(|| {
        toml::from_str(include_str!("recommendations.toml")).expect("bundled recommendations")
    });
    RULES
        .plugin
        .iter()
        .find(|rule| {
            rule.languages.iter().any(|id| id == language)
                && (rule.project_files.is_empty()
                    || rule
                        .project_files
                        .iter()
                        .any(|name| root.join(name).is_file()))
        })
        .map(|r| r.id.as_str())
}

#[derive(Default)]
struct Suggested(HashSet<&'static str>);
impl Global for Suggested {}

pub(crate) fn for_tab(tab: &FileTab, root: &Path, window: &mut Window, cx: &mut Context<FileTab>) {
    if cx
        .try_global::<settings::SettingsStore>()
        .is_some_and(|store| !store.settings().plugins.suggestions)
    {
        return;
    }
    let Some(plugins) = Intelicraft::plugins(cx) else {
        return;
    };
    let Some(market) = plugins.marketplace() else {
        return;
    };
    if !market.read(cx).is_index_verified() {
        return;
    }
    let editor = tab.editor().read(cx);
    let Some(language) = editor.language() else {
        return;
    };
    let language = language.id().as_str().to_owned();
    let root = root.to_path_buf();
    cx.spawn_in(window, async move |tab, cx| {
        let Some(id) = cx
            .background_spawn(async move { candidate(&language, &root) })
            .await
        else {
            return;
        };
        let _ = tab.update_in(cx, |tab, window, cx| {
            let Some(plugins) = Intelicraft::plugins(cx) else {
                return;
            };
            let Some(market) = plugins.marketplace() else {
                return;
            };
            let market = market.read(cx);
            if !market.is_index_verified()
                || plugins.manager().read(cx).is_installed(id)
                || plugins.manager().read(cx).plugin(id).is_some()
                || tab.editor().read(cx).language_service().is_some()
            {
                return;
            }
            let Some(plugin) = market.index().and_then(|i| i.plugin(id)) else {
                return;
            };
            if !plugin.is_verified()
                || !plugin
                    .latest(false)
                    .is_some_and(|version| version.is_attested())
            {
                return;
            }
            let name = plugin.name().to_owned();
            if !cx.default_global::<Suggested>().0.insert(id) {
                return;
            }
            let action = SharedString::from(format!("Intelicraft.Recommend.{id}"));
            ActionRegistry::global_mut(cx).on_run(action.clone(), move |window, cx| {
                settings::show_plugin(id.into(), window, cx);
            });
            workspace::notify(
                window,
                workspace::Notification::info(
                    format!("{name} plugin available"),
                    format!("Review the {name} plugin for this project in Marketplace."),
                )
                .with_link("View Plugin", action),
                cx,
            );
        });
    })
    .detach();
}

pub(crate) fn check_required(window: &mut Window, cx: &mut gpui_kit::App) {
    let Some(store) = cx.try_global::<settings::SettingsStore>() else {
        return;
    };
    let Some(plugins) = Intelicraft::plugins(cx) else {
        return;
    };
    let manager = plugins.manager().read(cx);
    let missing = store
        .settings()
        .plugins
        .required
        .iter()
        .filter(|id| !manager.plugin(id).is_some_and(|plugin| plugin.is_enabled()))
        .cloned()
        .collect::<Vec<_>>();
    if !missing.is_empty() {
        workspace::notify(
            window,
            workspace::Notification::info("Required plugins are inactive", missing.join(", "))
                .with_link("Show Plugins", settings::SHOW_PLUGINS),
            cx,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn project_specific_recommendations_take_priority() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for (language, plugin) in [
            ("typescript", "lang-typescript"),
            ("python", "lang-python"),
            ("go", "lang-go"),
            ("c", "lang-cpp"),
            ("cpp", "lang-cpp"),
            ("rust", "lang-rust"),
            ("xml", "lang-xml"),
        ] {
            assert_eq!(candidate(language, root), Some(plugin));
        }
        assert_eq!(candidate("text", root), None);
        std::fs::write(root.join("deno.jsonc"), "{}").unwrap();
        for language in ["javascript", "typescript", "tsx"] {
            assert_eq!(candidate(language, root), Some("lang-deno"));
        }
    }
}
