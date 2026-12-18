//! Tools > <plugin name>: a form for the settings a plugin declares in the
//! `[settings]` table of its manifest, laid out like IntelliJ's Kotlin UI
//! DSL pages (a labelled control per row, the description as a comment
//! under it). Edits stay pending until Apply or OK, which store them
//! through [`PluginManager::set_setting`]; the plugin hears of them in
//! `on-settings-changed`.

use std::collections::{BTreeMap, HashSet};

use gpui_kit::component::IndexPath;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, SharedString, Subscription, Window, div};
use ij_theme::{ActiveIjTheme as _, ij_px, ij_radius};
use plugin_host::{PluginEvent, PluginManager, SettingField, SettingKind};
use serde_json::Value;

use crate::dialog::{SettingsDialog, TextSelect};
use crate::page::SettingsPage;
use crate::widgets::{CheckBox, ui_font};

/// A pending value: plugin id and key.
pub(crate) type SettingKey = (SharedString, String);

/// The form of one plugin.
pub(crate) struct PluginForm {
    page: SettingsPage,
    plugin_id: SharedString,
    fields: Vec<FieldControl>,
}

struct FieldControl {
    field: SettingField,
    control: Control,
}

/// The control of a field; text controls keep their own state.
enum Control {
    Bool,
    Text(Entity<InputState>),
    Number(Entity<InputState>),
    Enum(Entity<TextSelect>),
}

/// The forms, the edits not applied yet and the number fields that do not
/// hold a valid value.
#[derive(Default)]
pub(crate) struct PluginSettingsState {
    forms: Vec<PluginForm>,
    pending: BTreeMap<SettingKey, Value>,
    invalid: HashSet<SettingKey>,
    _subscriptions: Vec<Subscription>,
}

impl PluginSettingsState {
    /// The pages under Tools, in plugin order.
    pub(crate) fn pages(&self) -> Vec<SettingsPage> {
        self.forms.iter().map(|form| form.page).collect()
    }

    pub(crate) fn is_modified(&self) -> bool {
        !self.pending.is_empty()
    }
}

fn manager(cx: &App) -> Option<Entity<PluginManager>> {
    crate::plugins::slot(cx).map(|slot| slot.manager)
}

/// What a number shows in its field: whole numbers without a fraction.
fn number_text(value: &Value) -> String {
    match value.as_f64() {
        Some(number) if number.fract() == 0.0 && number.abs() < 1e15 => {
            format!("{}", number as i64)
        }
        Some(number) => number.to_string(),
        None => String::new(),
    }
}

/// The JSON value a number field's text stands for, if it parses.
fn parse_number(text: &str, integer: bool) -> Option<Value> {
    let number: f64 = text.trim().parse().ok().filter(|n: &f64| n.is_finite())?;
    if integer {
        (number.fract() == 0.0).then(|| Value::from(number as i64))
    } else {
        serde_json::Number::from_f64(number).map(Value::Number)
    }
}

impl SettingsDialog {
    /// Builds a form for every plugin with a `[settings]` schema, keeping
    /// pending edits of plugins that are still there.
    pub(crate) fn rebuild_plugin_forms(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(manager) = manager(cx) else {
            return;
        };
        let state = std::mem::take(&mut self.plugin_settings);
        let mut subscriptions = Vec::new();
        let mut forms = Vec::new();
        let plugins: Vec<_> = manager
            .read(cx)
            .plugins_with_settings()
            .map(|info| {
                (
                    SharedString::from(info.id().to_owned()),
                    info.manifest().name().to_owned(),
                    info.manifest().settings().fields().to_vec(),
                )
            })
            .collect();
        for (plugin_id, name, fields) in plugins {
            let mut controls = Vec::new();
            for field in fields {
                let key: SettingKey = (plugin_id.clone(), field.key().to_owned());
                let value = state
                    .pending
                    .get(&key)
                    .cloned()
                    .or_else(|| manager.read(cx).setting_value(&plugin_id, field.key()))
                    .unwrap_or_else(|| field.default_value().clone());
                let control = match field.kind() {
                    SettingKind::Bool => Control::Bool,
                    SettingKind::String => {
                        let input = cx.new(|cx| {
                            let mut input = InputState::new(window, cx);
                            input.set_value(
                                value.as_str().unwrap_or_default().to_owned(),
                                window,
                                cx,
                            );
                            input
                        });
                        let key = key.clone();
                        subscriptions.push(cx.subscribe(
                            &input,
                            move |this, input, event: &InputEvent, cx| {
                                if let InputEvent::Change = event {
                                    let text = input.read(cx).value().to_string();
                                    this.edit_plugin_setting(
                                        key.clone(),
                                        Some(Value::String(text)),
                                        cx,
                                    );
                                }
                            },
                        ));
                        Control::Text(input)
                    }
                    SettingKind::Number { integer, .. } => {
                        let integer = *integer;
                        let input = cx.new(|cx| {
                            let mut input = InputState::new(window, cx);
                            input.set_value(number_text(&value), window, cx);
                            input
                        });
                        let key = key.clone();
                        subscriptions.push(cx.subscribe(
                            &input,
                            move |this, input, event: &InputEvent, cx| {
                                if let InputEvent::Change = event {
                                    let value = parse_number(&input.read(cx).value(), integer);
                                    this.edit_plugin_setting(key.clone(), value, cx);
                                }
                            },
                        ));
                        Control::Number(input)
                    }
                    SettingKind::Enum { options } => {
                        let labels: Vec<SharedString> = options
                            .iter()
                            .map(|option| SharedString::from(option.label().to_owned()))
                            .collect();
                        let selected = options
                            .iter()
                            .position(|option| Some(option.value()) == value.as_str())
                            .map(IndexPath::new);
                        let select = cx.new(|cx| SelectState::new(labels, selected, window, cx));
                        let key = key.clone();
                        let values: Vec<String> = options
                            .iter()
                            .map(|option| option.value().to_owned())
                            .collect();
                        let labels: Vec<String> = options
                            .iter()
                            .map(|option| option.label().to_owned())
                            .collect();
                        subscriptions.push(cx.subscribe(
                            &select,
                            move |this, _, event: &SelectEvent<Vec<SharedString>>, cx| {
                                let SelectEvent::Confirm(Some(label)) = event else {
                                    return;
                                };
                                if let Some(index) = labels.iter().position(|l| l == label.as_ref())
                                {
                                    let value = Value::String(values[index].clone());
                                    this.edit_plugin_setting(key.clone(), Some(value), cx);
                                }
                            },
                        ));
                        Control::Enum(select)
                    }
                };
                controls.push(FieldControl { field, control });
            }
            forms.push(PluginForm {
                page: SettingsPage::plugin(&plugin_id, &name),
                plugin_id,
                fields: controls,
            });
        }
        let known: HashSet<&SharedString> = forms.iter().map(|form| &form.plugin_id).collect();
        let pending = state
            .pending
            .into_iter()
            .filter(|((plugin, _), _)| known.contains(plugin))
            .collect();
        let invalid = state
            .invalid
            .into_iter()
            .filter(|(plugin, _)| known.contains(plugin))
            .collect();
        self.plugin_settings = PluginSettingsState {
            forms,
            pending,
            invalid,
            _subscriptions: subscriptions,
        };
        if let SettingsPage::PluginSettings(page) = self.page()
            && !self
                .plugin_settings
                .pages()
                .contains(&SettingsPage::PluginSettings(page))
        {
            self.select_page(SettingsPage::Tools, cx);
        }
        cx.notify();
    }

    /// Keeps the forms in step with the installed plugins.
    pub(crate) fn watch_plugin_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(manager) = manager(cx) else {
            return;
        };
        let subscription = cx.subscribe_in(
            &manager,
            window,
            |this, _, event: &PluginEvent, window, cx| {
                if matches!(event, PluginEvent::PluginsChanged) {
                    this.rebuild_plugin_forms(window, cx);
                }
            },
        );
        self.push_subscription(subscription);
        self.rebuild_plugin_forms(window, cx);
    }

    /// Records an edit: `None` is a number field that does not parse. An
    /// edit back to the value in effect is no edit.
    fn edit_plugin_setting(
        &mut self,
        key: SettingKey,
        value: Option<Value>,
        cx: &mut Context<Self>,
    ) {
        let field = self
            .plugin_settings
            .forms
            .iter()
            .find(|form| form.plugin_id == key.0)
            .and_then(|form| {
                form.fields
                    .iter()
                    .find(|control| control.field.key() == key.1)
            })
            .map(|control| control.field.clone());
        let Some(field) = field else { return };
        match value.filter(|value| field.check(value).is_ok()) {
            Some(value) => {
                self.plugin_settings.invalid.remove(&key);
                let current =
                    manager(cx).and_then(|manager| manager.read(cx).setting_value(&key.0, &key.1));
                if current.as_ref() == Some(&value) {
                    self.plugin_settings.pending.remove(&key);
                } else {
                    self.plugin_settings.pending.insert(key, value);
                }
            }
            None => {
                self.plugin_settings.pending.remove(&key);
                self.plugin_settings.invalid.insert(key);
            }
        }
        cx.notify();
    }

    /// The value a plugin setting would have after Apply, if the form
    /// knows the setting.
    pub fn plugin_setting_shown(&self, plugin_id: &str, key: &str, cx: &App) -> Option<Value> {
        let pending_key = (SharedString::from(plugin_id.to_owned()), key.to_owned());
        self.plugin_settings
            .pending
            .get(&pending_key)
            .cloned()
            .or_else(|| manager(cx)?.read(cx).setting_value(plugin_id, key))
    }

    /// Stores the pending plugin settings.
    pub(crate) fn apply_plugin_settings(&mut self, cx: &mut Context<Self>) {
        let Some(manager) = manager(cx) else {
            return;
        };
        let pending = std::mem::take(&mut self.plugin_settings.pending);
        manager.update(cx, |manager, cx| {
            for ((plugin_id, key), value) in pending {
                if let Err(error) = manager.set_setting(&plugin_id, &key, Some(value), cx) {
                    log::warn!("cannot store the setting {key} of {plugin_id}: {error}");
                }
            }
        });
    }

    pub(crate) fn render_plugin_settings(
        &self,
        page: SettingsPage,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tokens = *cx.ij_tokens().settings();
        let text = *cx.ij_tokens().text();
        let Some(form) = self
            .plugin_settings
            .forms
            .iter()
            .find(|form| form.page == page)
        else {
            return div().into_any_element();
        };
        let combo = tokens.combo_width();
        let mut rows = Vec::new();
        for FieldControl { field, control } in &form.fields {
            let key: SettingKey = (form.plugin_id.clone(), field.key().to_owned());
            let id =
                SharedString::from(format!("plugin-setting-{}-{}", form.plugin_id, field.key()));
            let label = SharedString::from(field.label().to_owned());
            let invalid = self.plugin_settings.invalid.contains(&key);
            let row = match control {
                Control::Bool => {
                    let checked = self
                        .plugin_setting_shown(&form.plugin_id, field.key(), cx)
                        .and_then(|value| value.as_bool())
                        .unwrap_or(false);
                    let key = key.clone();
                    CheckBox::new(id)
                        .label(label)
                        .checked(checked)
                        .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                            this.edit_plugin_setting(key.clone(), Some(Value::Bool(*checked)), cx);
                        }))
                        .into_any_element()
                }
                Control::Text(input) => labelled(
                    label,
                    div()
                        .w(ij_px(combo, cx))
                        .child(Input::new(input).id(id))
                        .into_any_element(),
                    cx,
                ),
                Control::Number(input) => labelled(
                    label,
                    div()
                        .w(ij_px(combo / 3, cx))
                        .child(Input::new(input).id(id))
                        .into_any_element(),
                    cx,
                ),
                Control::Enum(select) => {
                    let component = *cx.ij_tokens().component();
                    labelled(
                        label,
                        div()
                            .flex_none()
                            .w(ij_px(combo, cx))
                            .child(
                                Select::new(select)
                                    .id(id)
                                    .h(ij_px(tokens.combo_height(), cx))
                                    .text_size(ui_font(0, cx))
                                    .rounded(ij_radius(component.arc() * 2, cx))
                                    .bg(tokens.combo_background())
                                    .border_color(component.border_color()),
                            )
                            .into_any_element(),
                        cx,
                    )
                }
            };
            let indent = matches!(control, Control::Bool).then(|| tokens.check_box_indent());
            let note = if invalid {
                Some((range_hint(field), text.error_foreground()))
            } else {
                field
                    .description()
                    .map(|description| (description.to_owned(), text.info_foreground()))
            };
            rows.push(
                div()
                    .flex()
                    .flex_col()
                    .child(row)
                    .when_some(note, |this, (note, color)| {
                        this.child(
                            div()
                                .mt(ij_px(tokens.comment_top_gap(), cx))
                                .when_some(indent, |this, indent| this.pl(ij_px(indent, cx)))
                                .text_size(ui_font(tokens.comment_font_size_offset(), cx))
                                .line_height(ij_px(tokens.comment_line_height(), cx))
                                .text_color(color)
                                .child(note),
                        )
                    })
                    .into_any_element(),
            );
        }
        div()
            .id(SharedString::from(format!(
                "plugin-settings-{}",
                form.plugin_id
            )))
            .flex()
            .flex_col()
            .gap(ij_px(tokens.row_gap(), cx))
            .children(rows)
            .into_any_element()
    }
}

/// A label before its control on one row.
fn labelled(label: SharedString, control: AnyElement, cx: &App) -> AnyElement {
    let tokens = *cx.ij_tokens().settings();
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(ij_px(tokens.label_gap(), cx))
        .child(div().flex_none().child(label))
        .child(control)
        .into_any_element()
}

/// What a number field takes, shown while its text is not such a number.
fn range_hint(field: &SettingField) -> String {
    let SettingKind::Number { min, max, integer } = field.kind() else {
        return String::new();
    };
    let kind = if *integer {
        "a whole number"
    } else {
        "a number"
    };
    let shown = |n: f64| number_text(&serde_json::json!(n));
    match (min, max) {
        (Some(min), Some(max)) => format!("Enter {kind} from {} to {}", shown(*min), shown(*max)),
        (Some(min), None) => format!("Enter {kind} of at least {}", shown(*min)),
        (None, Some(max)) => format!("Enter {kind} of at most {}", shown(*max)),
        (None, None) => format!("Enter {kind}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn numbers_show_and_parse() {
        assert_eq!(number_text(&json!(3)), "3");
        assert_eq!(number_text(&json!(3.0)), "3");
        assert_eq!(number_text(&json!(0.5)), "0.5");
        assert_eq!(parse_number(" 4 ", true), Some(json!(4)));
        assert_eq!(parse_number("4.5", true), None);
        assert_eq!(parse_number("4.5", false), Some(json!(4.5)));
        assert_eq!(parse_number("x", false), None);
    }
}
