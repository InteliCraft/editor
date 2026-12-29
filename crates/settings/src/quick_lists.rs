//! Settings › Quick Lists. Each list joins Tools and Find Action as a
//! command that opens a menu using the original editor's action context.

use std::collections::BTreeMap;

use actions::{ActionRegistry, ActionSpec, GroupAnchor, TOOLS_MENU};
use gpui_kit::component::input::Input;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Global, SharedString, Window, div, point};
use ij_assets::icons;
use ij_theme::{ActiveIjTheme as _, ij_px};
use ij_ui::{ActionButton, MenuItem};

use crate::dialog::SettingsDialog;
use crate::proxy::element_id;
use crate::widgets::{PushButton, comment};

const NAME: &str = "settings-quick-list-name";
const SEARCH: &str = "settings-quick-list-search";
const PREFIX: &str = "QuickList.";

#[derive(Default)]
struct InstalledLists(BTreeMap<String, Vec<String>>);
impl Global for InstalledLists {}

pub(crate) fn sync_quick_lists(lists: &BTreeMap<String, Vec<String>>, cx: &mut App) {
    let previous = cx.default_global::<InstalledLists>();
    if previous.0 == *lists {
        return;
    }
    let old = std::mem::replace(&mut previous.0, lists.clone());
    let registry = cx.default_global::<ActionRegistry>();
    for name in old.keys() {
        registry.unregister(&format!("{PREFIX}{name}"));
    }
    for (name, commands) in lists {
        if commands.is_empty() || name.trim().is_empty() {
            continue;
        }
        let id = format!("{PREFIX}{name}");
        registry.register(
            ActionSpec::new(id.clone(), name.clone()).with_description("Open quick list"),
        );
        registry.add_to_group(TOOLS_MENU, id.clone(), GroupAnchor::Last);
        registry.set_group_path(id.clone(), ["Tools", "Quick Lists"]);
        let commands = commands.clone();
        registry.on_run(id, move |window, cx| {
            let size = window.viewport_size();
            ij_ui::open_context_menu(
                point(size.width / 3., size.height / 5.),
                window,
                cx,
                |mut menu, window, cx| {
                    for command in &commands {
                        let text = actions::action_text(command, cx)
                            .unwrap_or_else(|| command.clone().into());
                        let enabled = !command.starts_with(PREFIX)
                            && actions::is_action_enabled(command, window, cx);
                        menu = menu.item(
                            MenuItem::run_action(command, text, cx)
                                .checked(actions::toggle_state(command, cx).unwrap_or(false))
                                .disabled(!enabled),
                        );
                    }
                    menu
                },
            );
        });
    }
}

impl SettingsDialog {
    pub(crate) fn create_quick_list_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for (id, placeholder) in [
            (NAME, "List name"),
            (SEARCH, "Find an action by name or ID"),
        ] {
            self.text_input(id, "", window, cx, |_, _| {});
            self.input(id).unwrap().update(cx, |input, cx| {
                input.set_placeholder(placeholder, window, cx)
            });
        }
    }

    pub(crate) fn render_quick_lists(&self, cx: &mut Context<Self>) -> AnyElement {
        let tokens = *cx.ij_tokens().settings();
        let gap = ij_px(tokens.label_gap(), cx);
        let muted = cx.ij_tokens().text().info_foreground();
        let name_field = self.input(NAME).unwrap();
        let search = self.input(SEARCH).unwrap();
        let name = name_field.read(cx).value().trim().to_owned();
        let query = search.read(cx).value().trim().to_lowercase();
        let row = || div().flex().items_center().gap(gap);
        let mut page = div().flex().flex_col().gap(ij_px(tokens.row_gap(), cx))
            .child(comment(&[
                "Name a list and add commands in menu order. Open it from Tools or Find Action.",
                "Select a saved list to add commands. Removing its last command deletes the list.",
            ], cx))
            .child(row()
                .child(div().w(ij_px(tokens.combo_width(), cx)).child(Input::new(name_field).id(NAME)))
                .child(div().flex_1().min_w_0().child(Input::new(search).id(SEARCH))));
        let registry = ActionRegistry::global(cx);
        let mut hits = registry
            .specs()
            .filter(|spec| !spec.id().starts_with(PREFIX) && registry.has_implementation(spec.id()))
            .filter_map(|spec| {
                let text = spec.text().to_lowercase();
                let id = spec.id().to_lowercase();
                (id.contains(&query) || text.contains(&query)).then(|| {
                    (
                        id != query && text != query,
                        !text.starts_with(&query),
                        text,
                        spec,
                    )
                })
            })
            .collect::<Vec<_>>();
        hits.sort_by(|a, b| (&a.0, &a.1, &a.2).cmp(&(&b.0, &b.1, &b.2)));
        let hits: Vec<_> = hits
            .into_iter()
            .map(|(_, _, _, spec)| {
                let id = spec.id().to_string();
                let included = self
                    .pending
                    .quick_lists
                    .get(&name)
                    .is_some_and(|ids| ids.contains(&id));
                (id, spec.text().clone(), included)
            })
            .collect();
        let dialog = cx.weak_entity();
        let count = hits.len();
        let height = ij_px(
            cx.ij_tokens().button().minimum_size().height + tokens.small_gap(),
            cx,
        );
        let width = ij_px(tokens.combo_width(), cx);
        let results = div()
            .border_1()
            .border_color(tokens.grid_color())
            .p(gap)
            .when(count == 0, |results| results.child("No matching commands"))
            .when(count > 0, |results| {
                results.child(
                    gpui_kit::uniform_list(
                        "settings-quick-list-results",
                        count,
                        move |range, _, _| {
                            range
                                .map(|index| {
                                    let (id, label, included) = hits[index].clone();
                                    let target = dialog.clone();
                                    let list = name.clone();
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(gap)
                                        .h(height)
                                        .child(
                                            div().flex_1().min_w_0().text_ellipsis().child(label),
                                        )
                                        .child(
                                            div()
                                                .max_w(width)
                                                .text_ellipsis()
                                                .text_color(muted)
                                                .child(id.clone()),
                                        )
                                        .child(
                                            PushButton::new(
                                                element_id("settings-quick-add", &id),
                                                if included { "Added" } else { "Add" },
                                            )
                                            .disabled(list.is_empty() || included)
                                            .on_click(
                                                move |_, _, cx| {
                                                    let _ = target.update(cx, |this, cx| {
                                                        let commands = this
                                                            .pending
                                                            .quick_lists
                                                            .entry(list.clone())
                                                            .or_default();
                                                        if !commands.contains(&id) {
                                                            commands.push(id.clone());
                                                            cx.notify();
                                                        }
                                                    });
                                                },
                                            ),
                                        )
                                })
                                .collect::<Vec<_>>()
                        },
                    )
                    .w_full()
                    .h(height * count.min(6)),
                )
            });
        page = page.child(results);
        for (list, commands) in &self.pending.quick_lists {
            let edit = list.clone();
            page = page.child(row().child(
                PushButton::new(element_id("settings-quick-edit", list), list.clone()).on_click(
                    cx.listener(move |this, _, window, cx| {
                        this.input(NAME)
                            .unwrap()
                            .update(cx, |input, cx| input.set_value(edit.clone(), window, cx));
                    }),
                ),
            ));
            for (index, id) in commands.iter().enumerate() {
                let key = format!("{}-{list}-{id}", list.len());
                let target = list.clone();
                let remove = list.clone();
                let label = registry
                    .spec(id)
                    .map(|spec| spec.text().clone())
                    .unwrap_or_else(|| SharedString::from(format!("{id} (unavailable)")));
                page = page.child(
                    row()
                        .pl(gap)
                        .child(div().flex_1().min_w_0().text_ellipsis().child(label))
                        .child(
                            PushButton::new(element_id("settings-quick-up", &key), "Move Up")
                                .disabled(index == 0)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(items) = this.pending.quick_lists.get_mut(&target)
                                        && index > 0
                                        && index < items.len()
                                    {
                                        items.swap(index - 1, index);
                                        cx.notify();
                                    }
                                })),
                        )
                        .child(
                            ActionButton::new(
                                element_id("settings-quick-remove", &key),
                                icons::general::REMOVE,
                            )
                            .tooltip("Remove Command")
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    if let Some(items) = this.pending.quick_lists.get_mut(&remove)
                                        && index < items.len()
                                    {
                                        items.remove(index);
                                        if items.is_empty() {
                                            this.pending.quick_lists.remove(&remove);
                                        }
                                        cx.notify();
                                    }
                                },
                            )),
                        ),
                );
            }
        }
        page.into_any_element()
    }
}

impl SettingsDialog {
    pub(crate) fn render_presentation_assistant(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap(ij_px(cx.ij_tokens().settings().row_gap(), cx))
            .child(crate::widgets::line(
                crate::widgets::CheckBox::new("settings-presentation-assistant")
                    .label("Show action names and shortcuts")
                    .checked(self.pending.presentation_assistant)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.pending.presentation_assistant = *checked;
                        cx.notify();
                    })),
            ))
            .child(comment(
                &[
                    "Project windows show each command for two seconds.",
                    "Shortcuts follow your active keymap.",
                ],
                cx,
            ))
            .into_any_element()
    }
}
