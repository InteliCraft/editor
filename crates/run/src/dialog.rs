//! The Run/Debug Configurations dialog (`RunConfigurable`): the
//! configurations by type on the left with Add, Remove and Copy, the
//! selected one's form on the right.

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogEntrance;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, ElementId, Entity, IntoElement, Render, SharedString, Subscription,
    Window, div,
};
use ij_assets::icons;
use ij_theme::{ActiveIjTheme as _, ij_px, ij_px_f};
use ij_ui::{ActionButton, LazyTree, TreeDelegate, TreeEvent, TreeNode, TreeState};

use crate::config::{
    BUN_TYPE, CONFIGURATION_TYPES, CargoCommand, CargoSettings, CargoTarget, ConfigurationKind,
    DENO_TYPE, JsSettings, NODE_JS_TYPE, NPM_TYPE, NpmSettings, RunConfiguration,
    SHELL_SCRIPT_TYPE, ShellSettings, env_display, parse_env,
};
use crate::controller::RunController;

/// A node of the configuration tree: a type group or a configuration.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ConfigNode {
    /// The configurations of a type.
    Type(&'static str),
    /// A configuration, by its dialog-local id.
    Config(u64),
}

impl From<ConfigNode> for ElementId {
    fn from(node: ConfigNode) -> Self {
        match node {
            ConfigNode::Type(name) => ElementId::from(SharedString::from(format!("type-{name}"))),
            ConfigNode::Config(uid) => ElementId::from(SharedString::from(format!("config-{uid}"))),
        }
    }
}

/// One configuration being edited.
#[derive(Clone, Debug)]
struct Entry {
    uid: u64,
    config: RunConfiguration,
}

/// The tree's view of the entries.
pub struct ConfigTree {
    entries: Vec<(u64, &'static str, String, ij_assets::IconKey)>,
}

impl TreeDelegate for ConfigTree {
    type NodeId = ConfigNode;

    fn roots(&self, _: &App) -> Vec<ConfigNode> {
        CONFIGURATION_TYPES
            .into_iter()
            .filter(|ty| self.entries.iter().any(|(_, t, _, _)| t == ty))
            .map(ConfigNode::Type)
            .collect()
    }

    fn children(&self, node: &ConfigNode, _: &App) -> Vec<ConfigNode> {
        match node {
            ConfigNode::Type(ty) => self
                .entries
                .iter()
                .filter(|(_, t, _, _)| t == ty)
                .map(|(uid, _, _, _)| ConfigNode::Config(*uid))
                .collect(),
            ConfigNode::Config(_) => Vec::new(),
        }
    }

    fn is_expandable(&self, node: &ConfigNode, _: &App) -> bool {
        matches!(node, ConfigNode::Type(_))
    }

    fn node(&self, node: &ConfigNode, _: &App) -> TreeNode {
        match node {
            ConfigNode::Type(ty) => TreeNode::new(*ty).icon(type_icon(ty)),
            ConfigNode::Config(uid) => self
                .entries
                .iter()
                .find(|(u, _, _, _)| u == uid)
                .map(|(_, _, name, icon)| TreeNode::new(name.clone()).icon(*icon))
                .unwrap_or_else(|| TreeNode::new("")),
        }
    }
}

pub(crate) fn type_icon(ty: &str) -> ij_assets::IconKey {
    match ty {
        SHELL_SCRIPT_TYPE => icons::file_types::SHELL,
        NODE_JS_TYPE | DENO_TYPE | BUN_TYPE | NPM_TYPE => icons::file_types::JAVA_SCRIPT,
        _ => icons::run_configurations::APPLICATION,
    }
}

fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_owned).collect()
}

fn optional_path(text: &str) -> Option<std::path::PathBuf> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.into())
}

/// The form's text fields.
struct Fields {
    name: Entity<InputState>,
    command: Entity<InputState>,
    package: Entity<InputState>,
    target: Entity<InputState>,
    args: Entity<InputState>,
    script: Entity<InputState>,
    interpreter: Entity<InputState>,
    runtime_args: Entity<InputState>,
    env: Entity<InputState>,
    working_dir: Entity<InputState>,
}

/// The dialog's content. Edits stay in the dialog until OK.
pub struct EditConfigurationsDialog {
    controller: Entity<RunController>,
    entries: Vec<Entry>,
    selected: Option<u64>,
    next_uid: u64,
    tree: Entity<TreeState<ConfigTree>>,
    fields: Fields,
    _subscriptions: Vec<Subscription>,
}

impl EditConfigurationsDialog {
    /// The dialog over `controller`'s permanent configurations, with
    /// `select` (or the selected configuration) selected.
    pub fn new(
        controller: Entity<RunController>,
        select: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let configurations = controller.read(cx).configurations().clone();
        let select = select.or_else(|| configurations.selected().map(|c| c.name.clone()));
        let entries: Vec<Entry> = configurations
            .all()
            .cloned()
            .enumerate()
            .map(|(ix, config)| Entry {
                uid: ix as u64 + 1,
                config,
            })
            .collect();
        let selected = entries
            .iter()
            .find(|entry| Some(&entry.config.name) == select.as_ref())
            .or(entries.first())
            .map(|entry| entry.uid);
        let input =
            |window: &mut Window, cx: &mut Context<Self>| cx.new(|cx| InputState::new(window, cx));
        let fields = Fields {
            name: input(window, cx),
            command: input(window, cx),
            package: input(window, cx),
            target: input(window, cx),
            args: input(window, cx),
            script: input(window, cx),
            interpreter: input(window, cx),
            runtime_args: input(window, cx),
            env: input(window, cx),
            working_dir: input(window, cx),
        };
        let tree = cx.new(|cx| {
            TreeState::new(
                ConfigTree {
                    entries: Vec::new(),
                },
                cx,
            )
        });
        let subscriptions = vec![cx.subscribe_in(&tree, window, Self::on_tree_event)];
        let mut this = Self {
            controller,
            next_uid: entries.len() as u64 + 1,
            entries,
            selected,
            tree,
            fields,
            _subscriptions: subscriptions,
        };
        this.sync_tree(cx);
        this.load_form(window, cx);
        this
    }

    /// The configurations as edited so far.
    pub fn configurations(&self) -> Vec<RunConfiguration> {
        self.entries
            .iter()
            .map(|entry| entry.config.clone())
            .collect()
    }

    fn sync_tree(&mut self, cx: &mut Context<Self>) {
        let entries = self
            .entries
            .iter()
            .map(|e| {
                (
                    e.uid,
                    e.config.kind.type_name(),
                    e.config.name.clone(),
                    e.config.icon(),
                )
            })
            .collect();
        let selected = self.selected;
        self.tree.update(cx, |tree, cx| {
            tree.delegate_mut().entries = entries;
            tree.refresh(cx);
            for ty in CONFIGURATION_TYPES {
                tree.expand(&ConfigNode::Type(ty), cx);
            }
            if let Some(uid) = selected
                && tree.selection() != [ConfigNode::Config(uid)]
            {
                tree.select(&ConfigNode::Config(uid), cx);
            }
        });
        cx.notify();
    }

    fn on_tree_event(
        &mut self,
        tree: &Entity<TreeState<ConfigTree>>,
        event: &TreeEvent<ConfigNode>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(event, TreeEvent::SelectionChanged) {
            return;
        }
        let Some(ConfigNode::Config(uid)) = tree.read(cx).selection().first().cloned() else {
            return;
        };
        if Some(uid) == self.selected {
            return;
        }
        self.store_form(cx);
        self.selected = Some(uid);
        self.load_form(window, cx);
        self.sync_tree(cx);
    }

    fn selected_entry(&self) -> Option<&Entry> {
        self.entries
            .iter()
            .find(|entry| Some(entry.uid) == self.selected)
    }

    /// Shows the selected configuration in the form.
    fn load_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(config) = self.selected_entry().map(|e| e.config.clone()) else {
            return;
        };
        let set = |field: &Entity<InputState>,
                   text: String,
                   window: &mut Window,
                   cx: &mut Context<Self>| {
            field.update(cx, |field, cx| field.set_value(text, window, cx));
        };
        set(&self.fields.name, config.name.clone(), window, cx);
        set(&self.fields.env, env_display(&config.env), window, cx);
        set(
            &self.fields.working_dir,
            config
                .working_dir
                .as_ref()
                .map(|dir| dir.display().to_string())
                .unwrap_or_default(),
            window,
            cx,
        );
        match &config.kind {
            ConfigurationKind::Cargo(settings) => {
                set(
                    &self.fields.command,
                    settings.command.as_str().into(),
                    window,
                    cx,
                );
                set(
                    &self.fields.package,
                    settings.package.clone().unwrap_or_default(),
                    window,
                    cx,
                );
                set(
                    &self.fields.target,
                    settings
                        .target
                        .as_ref()
                        .map(CargoTarget::display)
                        .unwrap_or_default(),
                    window,
                    cx,
                );
                let mut args = settings.args.join(" ");
                if let Some(filter) = &settings.test_filter {
                    if !args.is_empty() {
                        args.push(' ');
                    }
                    args.push_str("-- ");
                    args.push_str(filter);
                    if settings.exact {
                        args.push_str(" --exact");
                    }
                }
                set(&self.fields.args, args, window, cx);
            }
            ConfigurationKind::ShellScript(settings) => {
                set(&self.fields.script, settings.script.clone(), window, cx);
                set(
                    &self.fields.interpreter,
                    settings.interpreter.display().to_string(),
                    window,
                    cx,
                );
            }
            ConfigurationKind::NodeJs(settings)
            | ConfigurationKind::Deno(settings)
            | ConfigurationKind::Bun(settings) => {
                set(
                    &self.fields.command,
                    settings.command.clone().unwrap_or_default(),
                    window,
                    cx,
                );
                set(&self.fields.script, settings.script.clone(), window, cx);
                set(
                    &self.fields.runtime_args,
                    settings.runtime_args.join(" "),
                    window,
                    cx,
                );
                set(&self.fields.args, settings.args.join(" "), window, cx);
                set(
                    &self.fields.interpreter,
                    settings
                        .interpreter
                        .as_ref()
                        .map(|path| path.display().to_string())
                        .unwrap_or_default(),
                    window,
                    cx,
                );
            }
            ConfigurationKind::Npm(settings) => {
                set(&self.fields.script, settings.script.clone(), window, cx);
                set(&self.fields.args, settings.args.join(" "), window, cx);
                set(
                    &self.fields.interpreter,
                    settings
                        .package_manager
                        .as_ref()
                        .map(|path| path.display().to_string())
                        .unwrap_or_default(),
                    window,
                    cx,
                );
            }
        }
        cx.notify();
    }

    /// Writes the form back into the selected configuration.
    fn store_form(&mut self, cx: &mut Context<Self>) {
        let value = |field: &Entity<InputState>, cx: &App| field.read(cx).value().to_string();
        let name = value(&self.fields.name, cx).trim().to_owned();
        let env = parse_env(&value(&self.fields.env, cx));
        let working_dir = value(&self.fields.working_dir, cx);
        let command = value(&self.fields.command, cx);
        let package = value(&self.fields.package, cx);
        let target = value(&self.fields.target, cx);
        let args = value(&self.fields.args, cx);
        let script = value(&self.fields.script, cx);
        let interpreter = value(&self.fields.interpreter, cx);
        let runtime_args = value(&self.fields.runtime_args, cx);
        let Some(entry) = self
            .entries
            .iter_mut()
            .find(|e| Some(e.uid) == self.selected)
        else {
            return;
        };
        let config = &mut entry.config;
        if !name.is_empty() {
            config.name = name;
        }
        config.env = env;
        config.working_dir = (!working_dir.trim().is_empty()).then(|| working_dir.trim().into());
        match &mut config.kind {
            ConfigurationKind::Cargo(settings) => {
                settings.command = CargoCommand::parse(&command).unwrap_or(settings.command);
                settings.package = (!package.trim().is_empty()).then(|| package.trim().to_owned());
                settings.target = CargoTarget::parse(&target);
                let (cargo_args, filter) = match args.split_once("--") {
                    Some((before, after)) => (before, Some(after)),
                    None => (args.as_str(), None),
                };
                settings.args = cargo_args.split_whitespace().map(str::to_owned).collect();
                settings.exact =
                    filter.is_some_and(|f| f.split_whitespace().any(|w| w == "--exact"));
                settings.test_filter = filter.and_then(|f| {
                    f.split_whitespace()
                        .find(|w| !w.starts_with("--"))
                        .map(str::to_owned)
                });
            }
            ConfigurationKind::ShellScript(settings) => {
                settings.script = script;
                if !interpreter.trim().is_empty() {
                    settings.interpreter = interpreter.trim().into();
                }
            }
            ConfigurationKind::NodeJs(settings)
            | ConfigurationKind::Deno(settings)
            | ConfigurationKind::Bun(settings) => {
                let command = command.trim();
                if settings.command.is_some() || !command.is_empty() {
                    settings.command = (!command.is_empty()).then(|| command.to_owned());
                }
                settings.script = script.trim().to_owned();
                settings.runtime_args = words(&runtime_args);
                settings.args = words(&args);
                settings.interpreter = optional_path(&interpreter);
            }
            ConfigurationKind::Npm(settings) => {
                settings.script = script.trim().to_owned();
                settings.args = words(&args);
                settings.package_manager = optional_path(&interpreter);
            }
        }
    }

    fn unique_name(&self, base: &str) -> String {
        let taken = |name: &str| self.entries.iter().any(|e| e.config.name == name);
        if !taken(base) {
            return base.to_owned();
        }
        (2..)
            .map(|n| format!("{base} ({n})"))
            .find(|name| !taken(name))
            .expect("a free name")
    }

    fn push(&mut self, config: RunConfiguration, window: &mut Window, cx: &mut Context<Self>) {
        self.store_form(cx);
        let uid = self.next_uid;
        self.next_uid += 1;
        self.entries.push(Entry { uid, config });
        self.selected = Some(uid);
        self.load_form(window, cx);
        self.sync_tree(cx);
    }

    /// Adds a configuration of the type called `ty` ("Unnamed", as
    /// IntelliJ names new configurations).
    pub fn add(&mut self, ty: &str, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.unique_name("Unnamed");
        let config = match ty {
            SHELL_SCRIPT_TYPE => RunConfiguration::shell(name, ShellSettings::new("")),
            NODE_JS_TYPE => {
                RunConfiguration::new(name, ConfigurationKind::NodeJs(JsSettings::script("")))
            }
            DENO_TYPE => RunConfiguration::new(
                name,
                ConfigurationKind::Deno(JsSettings::command("run", "").runtime_args(["-A"])),
            ),
            BUN_TYPE => {
                RunConfiguration::new(name, ConfigurationKind::Bun(JsSettings::command("run", "")))
            }
            NPM_TYPE => RunConfiguration::new(name, ConfigurationKind::Npm(NpmSettings::new(""))),
            _ => RunConfiguration::cargo(name, CargoSettings::new(CargoCommand::Run)),
        };
        self.push(config, window, cx);
    }

    /// Copies the selected configuration.
    pub fn copy_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.store_form(cx);
        let Some(mut config) = self.selected_entry().map(|e| e.config.clone()) else {
            return;
        };
        config.name = self.unique_name(&config.name);
        self.push(config, window, cx);
    }

    /// Removes the selected configuration.
    pub fn remove_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self
            .entries
            .iter()
            .position(|e| Some(e.uid) == self.selected)
        else {
            return;
        };
        self.entries.remove(ix);
        self.selected = self
            .entries
            .get(ix.min(self.entries.len().saturating_sub(1)))
            .map(|e| e.uid);
        self.load_form(window, cx);
        self.sync_tree(cx);
    }

    /// Applies the edits to the project's configurations.
    pub fn apply(&mut self, cx: &mut Context<Self>) {
        self.store_form(cx);
        let configs = self.configurations();
        let selected = self.selected_entry().map(|e| e.config.name.clone());
        self.controller.update(cx, |controller, cx| {
            let mut list = controller.configurations().clone();
            // The dialog shows the temporary ones too; what is left of
            // them after editing is kept, as permanent.
            list.set_permanent(configs);
            if let Some(name) = selected {
                list.select(&name);
            }
            controller.set_configurations(list, cx);
        });
    }

    fn field_row(&self, label: &'static str, field: &Entity<InputState>, cx: &App) -> AnyElement {
        let tokens = *cx.ij_tokens().run();
        div()
            .flex()
            .flex_row()
            .items_center()
            .child(
                div()
                    .flex_none()
                    .w(ij_px(tokens.form_label_width(), cx))
                    .child(label),
            )
            .child(div().flex_1().min_w_0().child(Input::new(field)))
            .into_any_element()
    }

    fn render_form(&self, cx: &mut Context<Self>) -> AnyElement {
        let tokens = *cx.ij_tokens().run();
        let Some(entry) = self.selected_entry() else {
            return div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(cx.ij_tokens().text().info_foreground())
                .child("Add a configuration with +")
                .into_any_element();
        };
        let mut rows = vec![self.field_row("Name:", &self.fields.name, cx)];
        match entry.config.kind {
            ConfigurationKind::Cargo(_) => {
                rows.push(self.field_row("Command:", &self.fields.command, cx));
                rows.push(self.field_row("Package:", &self.fields.package, cx));
                rows.push(self.field_row("Target:", &self.fields.target, cx));
                rows.push(self.field_row("Arguments:", &self.fields.args, cx));
            }
            ConfigurationKind::ShellScript(_) => {
                rows.push(self.field_row("Script text:", &self.fields.script, cx));
                rows.push(self.field_row("Interpreter path:", &self.fields.interpreter, cx));
            }
            // IntelliJ's Node.js form labels.
            ConfigurationKind::NodeJs(_) => {
                rows.push(self.field_row("Node interpreter:", &self.fields.interpreter, cx));
                rows.push(self.field_row("Node parameters:", &self.fields.runtime_args, cx));
                rows.push(self.field_row("JavaScript file:", &self.fields.script, cx));
                rows.push(self.field_row("Application parameters:", &self.fields.args, cx));
            }
            ConfigurationKind::Deno(_) | ConfigurationKind::Bun(_) => {
                rows.push(self.field_row("Interpreter:", &self.fields.interpreter, cx));
                rows.push(self.field_row("Command:", &self.fields.command, cx));
                rows.push(self.field_row("Options:", &self.fields.runtime_args, cx));
                rows.push(self.field_row("File or task:", &self.fields.script, cx));
                rows.push(self.field_row("Arguments:", &self.fields.args, cx));
            }
            ConfigurationKind::Npm(_) => {
                rows.push(self.field_row("Package manager:", &self.fields.interpreter, cx));
                rows.push(self.field_row("Scripts:", &self.fields.script, cx));
                rows.push(self.field_row("Arguments:", &self.fields.args, cx));
            }
        }
        rows.push(self.field_row("Environment variables:", &self.fields.env, cx));
        rows.push(self.field_row("Working directory:", &self.fields.working_dir, cx));
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(ij_px(tokens.form_row_gap(), cx))
            .children(rows)
            .into_any_element()
    }
}

impl Render for EditConfigurationsDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = *cx.ij_tokens().run();
        let insets = tokens.dialog_insets();
        let line = cx.ij_tokens().separator().border_color();
        let toolbar = div()
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .child(
                ActionButton::new("run-config-add", icons::general::ADD)
                    .tooltip("Add New Configuration")
                    .popup_menu({
                        let dialog = cx.weak_entity();
                        move |menu, _, _| {
                            CONFIGURATION_TYPES.into_iter().fold(menu, |menu, ty| {
                                let dialog = dialog.clone();
                                menu.item(PopupMenuItem::new(ty).on_click(move |_, window, cx| {
                                    let _ =
                                        dialog.update(cx, |dialog, cx| dialog.add(ty, window, cx));
                                }))
                            })
                        }
                    }),
            )
            .child(
                ActionButton::new("run-config-remove", icons::general::REMOVE)
                    .tooltip("Remove Configuration")
                    .disabled(self.selected.is_none())
                    .on_click(cx.listener(|this, _, window, cx| this.remove_selected(window, cx))),
            )
            .child(
                ActionButton::new("run-config-copy", icons::general::COPY)
                    .tooltip("Copy Configuration")
                    .disabled(self.selected.is_none())
                    .on_click(cx.listener(|this, _, window, cx| this.copy_selected(window, cx))),
            );
        let size = tokens.dialog_size();
        div()
            .id("edit-run-configurations")
            .flex()
            .flex_col()
            .w_full()
            .h(ij_px(size.height, cx))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_stretch()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_none()
                            .w(ij_px(tokens.dialog_tree_width(), cx))
                            .border_r(ij_px_f(1., cx))
                            .border_color(line)
                            .child(toolbar)
                            .child(
                                div()
                                    .relative()
                                    .flex_1()
                                    .min_h_0()
                                    .child(LazyTree::new(&self.tree)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .pt(ij_px(insets.top, cx))
                            .pl(ij_px(insets.left, cx))
                            .pr(ij_px(insets.right, cx))
                            .child(self.render_form(cx)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .flex_none()
                    .gap(ij_px(tokens.form_row_gap(), cx))
                    .pt(ij_px(insets.top, cx))
                    .pb(ij_px(insets.bottom, cx))
                    .pr(ij_px(insets.right, cx))
                    .border_t(ij_px_f(1., cx))
                    .border_color(line)
                    .child(
                        Button::new("run-config-cancel")
                            .label("Cancel")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("run-config-apply")
                            .label("Apply")
                            .on_click(cx.listener(|this, _, _, cx| this.apply(cx))),
                    )
                    .child(Button::new("run-config-ok").label("OK").primary().on_click(
                        cx.listener(|this, _, window, cx| {
                            this.apply(cx);
                            window.close_dialog(cx);
                        }),
                    )),
            )
    }
}

/// Opens the Run/Debug Configurations dialog over `window`.
pub fn open_edit_configurations(
    controller: Entity<RunController>,
    select: Option<String>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<EditConfigurationsDialog> {
    let view = cx.new(|cx| EditConfigurationsDialog::new(controller, select, window, cx));
    let tokens = *cx.ij_tokens().run();
    let popup = *cx.ij_tokens().popup();
    let width = ij_px(tokens.dialog_size().width, cx);
    let content = view.clone();
    window.open_dialog(cx, move |dialog, _, cx| {
        // Enter is OK: apply, then close.
        let ok = content.downgrade();
        dialog
            .title("Run/Debug Configurations")
            .on_ok(move |_, _, cx| {
                ok.update(cx, |this, cx| this.apply(cx)).ok();
                true
            })
            .w(width)
            .centered()
            .entrance(DialogEntrance::None)
            .bg(cx.ij_tokens().component().panel_background())
            .border(ij_px_f(popup.border_width(), cx))
            .border_color(popup.border_color())
            .rounded(ij_px(popup.corner_radius(), cx))
            .child(content.clone())
    });
    view
}
