//! Advanced Settings (`AdvancedSettingsConfigurable`): a searchable list of
//! the options that have no page of their own: the plugin repository's
//! index URL and update checks, and the keystroke trace.

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, FontWeight, Window, div};
use ij_theme::{ActiveIjTheme as _, ij_px};
use ij_ui::SearchField;
use plugin_host::marketplace::DEFAULT_INDEX_URL;

use crate::dialog::SettingsDialog;
use crate::sections::AdvancedSettings;
use crate::widgets::{CheckBox, PushButton, comment, line};

pub(crate) const INDEX_URL: &str = "settings-advanced-index-url";

/// One option of the list.
struct AdvancedOption {
    group: &'static str,
    label: &'static str,
    description: &'static str,
    kind: Kind,
}

enum Kind {
    Toggle {
        id: &'static str,
        get: fn(&AdvancedSettings) -> bool,
        set: fn(&mut AdvancedSettings, bool),
    },
    Text(&'static str),
}

const OPTIONS: &[AdvancedOption] = &[
    AdvancedOption {
        group: "Plugins",
        label: "Plugin repository index URL",
        description: "The index.json the Marketplace tab lists plugins from",
        kind: Kind::Text(INDEX_URL),
    },
    AdvancedOption {
        group: "Plugins",
        label: "Check for plugin updates automatically",
        description: "At startup and every 24 hours; a balloon tells about updates",
        kind: Kind::Toggle {
            id: "settings-advanced-plugin-updates",
            get: |advanced| advanced.plugin_update_checks,
            set: |advanced, on| advanced.plugin_update_checks = on,
        },
    },
    AdvancedOption {
        group: "Keymap",
        label: "Log keystrokes and the actions they run",
        description: "Prints each keystroke to standard error, as INTELICRAFT_TRACE_KEYS=1 does",
        kind: Kind::Toggle {
            id: "settings-advanced-trace-keys",
            get: |advanced| advanced.trace_keystrokes,
            set: |advanced, on| advanced.trace_keystrokes = on,
        },
    },
];

impl SettingsDialog {
    pub(crate) fn create_advanced_controls(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let search = cx.new(|cx| InputState::new(window, cx));
        let subscription = cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
            if let InputEvent::Change = event {
                cx.notify();
            }
        });
        self.push_subscription(subscription);
        self.advanced_search = Some(search);
        if let Some(marketplace) = crate::plugins::slot(cx).and_then(|slot| slot.marketplace) {
            self.push_subscription(cx.observe(&marketplace, |_, _, cx| cx.notify()));
        }
        let url = marketplace_index_url(cx);
        self.index_url = url.clone();
        self.text_input(
            INDEX_URL,
            url.as_deref().unwrap_or_default(),
            window,
            cx,
            |_, _| {},
        );
        if let Some(input) = self.input(INDEX_URL) {
            input.update(cx, |input, cx| {
                input.set_placeholder(DEFAULT_INDEX_URL, window, cx)
            });
        }
    }

    /// Whether the index URL field differs from the marketplace's.
    pub(crate) fn index_url_modified(&self, cx: &App) -> bool {
        let Some(input) = self.input(INDEX_URL) else {
            return false;
        };
        let typed = input.read(cx).value().trim().to_owned();
        self.index_url.is_some() && self.index_url.as_deref() != Some(typed.as_str())
    }

    /// Gives the marketplace the typed index URL (it keeps it with the
    /// plugins); an empty field means the default repository.
    pub(crate) fn apply_index_url(&mut self, cx: &mut Context<Self>) {
        if !self.index_url_modified(cx) {
            return;
        }
        let Some(marketplace) = crate::plugins::slot(cx).and_then(|slot| slot.marketplace) else {
            return;
        };
        let typed = self
            .input(INDEX_URL)
            .map(|input| input.read(cx).value().trim().to_owned())
            .unwrap_or_default();
        let url = (!typed.is_empty()).then_some(typed);
        marketplace.update(cx, |marketplace, cx| marketplace.set_index_url(url, cx));
        self.index_url = marketplace_index_url(cx);
    }

    pub(crate) fn render_updates(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap(ij_px(cx.ij_tokens().settings().group_gap(), cx))
            .child(self.render_app_updates(cx))
            .child(self.plugin_updates(cx))
            .into_any_element()
    }

    /// The "Plugins" group of the Updates page.
    fn plugin_updates(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut page = self.advanced_list("", true, cx);
        if let Some(marketplace) = crate::plugins::slot(cx).and_then(|slot| slot.marketplace) {
            let model = marketplace.read(cx);
            let loading = model.is_loading();
            let changed = self.index_url_modified(cx);
            let status = if changed {
                "Apply the repository change before checking for updates.".to_owned()
            } else if loading {
                "Checking for updates…".to_owned()
            } else if let Some(error) = model.load_error() {
                error.to_string()
            } else if model.index().is_none() {
                "No update check yet".to_owned()
            } else {
                match model.updates(cx).len() {
                    0 => "All installed plugins are up to date.".to_owned(),
                    1 => "One plugin update available".to_owned(),
                    count => format!("{count} plugin updates available"),
                }
            };
            page = page
                .child(line(
                    PushButton::new("settings-check-updates", "Check Now")
                        .disabled(changed || loading)
                        .on_click(move |_, _, cx| {
                            marketplace.update(cx, |marketplace, cx| marketplace.refresh(cx));
                        }),
                ))
                .child(status);
        } else {
            page = page.child("Plugin Marketplace is unavailable in this session.");
        }
        page.into_any_element()
    }

    pub(crate) fn render_advanced(&self, cx: &mut Context<Self>) -> AnyElement {
        let tokens = *cx.ij_tokens().settings();
        let query = self
            .advanced_search
            .as_ref()
            .map(|search| search.read(cx).value().trim().to_lowercase())
            .unwrap_or_default();
        div()
            .flex()
            .flex_col()
            .gap(ij_px(tokens.row_gap(), cx))
            .child(
                div()
                    .w(ij_px(tokens.combo_width(), cx) * 1.5)
                    .h(ij_px(tokens.search_field_height(), cx))
                    .children(self.advanced_search.as_ref().map(SearchField::new)),
            )
            .child(self.advanced_list(&query, false, cx))
            .into_any_element()
    }

    fn advanced_list(&self, query: &str, updates: bool, cx: &mut Context<Self>) -> gpui_kit::Div {
        let tokens = *cx.ij_tokens().settings();
        let text = *cx.ij_tokens().text();
        let has_marketplace = self.index_url.is_some();
        let shown: Vec<&AdvancedOption> = OPTIONS
            .iter()
            .filter(|option| !updates || option.group == "Plugins")
            .filter(|option| has_marketplace || !matches!(option.kind, Kind::Text(INDEX_URL)))
            .filter(|option| {
                query.is_empty()
                    || format!("{} {} {}", option.group, option.label, option.description)
                        .to_lowercase()
                        .contains(query)
            })
            .collect();
        let mut list = div().flex().flex_col().gap(ij_px(tokens.row_gap(), cx));
        let mut group = "";
        for option in &shown {
            if option.group != group {
                group = option.group;
                list = list.child(
                    div()
                        .pt(ij_px(tokens.small_gap(), cx))
                        .font_weight(FontWeight::MEDIUM)
                        .child(group),
                );
            }
            let control = match &option.kind {
                Kind::Toggle { id, get, set } => {
                    let set = *set;
                    CheckBox::new(*id)
                        .label(option.label)
                        .checked(get(&self.pending.advanced))
                        .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                            set(&mut this.pending.advanced, *checked);
                            cx.notify();
                        }))
                        .into_any_element()
                }
                Kind::Text(id) => div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(ij_px(tokens.label_gap(), cx))
                    .child(div().flex_none().child(format!("{}:", option.label)))
                    .child(
                        div()
                            .flex_1()
                            .children(self.input(id).map(|input| Input::new(input).id(*id))),
                    )
                    .into_any_element(),
            };
            list = list.child(
                div()
                    .flex()
                    .flex_col()
                    .pl(ij_px(tokens.check_box_indent(), cx))
                    .child(line(control))
                    .child(comment(&[option.description], cx)),
            );
        }
        if shown.is_empty() {
            list = list.child(
                div()
                    .text_color(text.info_foreground())
                    .child("Nothing to show"),
            );
        }
        list
    }
}

fn marketplace_index_url(cx: &App) -> Option<String> {
    crate::plugins::slot(cx)
        .and_then(|slot| slot.marketplace)
        .map(|marketplace| marketplace.read(cx).index_url(cx))
}
