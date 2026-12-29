//! User-scoped external tools and named paths. Only the application's
//! Tools menu runs a command. Editing settings never evaluates a program.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, ensure};
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::dialog::DialogEntrance;
use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Context, Entity, IntoElement, Render, SharedString, WeakEntity, Window, div,
};
use ij_theme::ActiveIjTheme as _;
use serde::{Deserialize, Serialize};

use crate::widgets::{PushButton, group_title, text_field};
use crate::{SettingsDialog, SettingsPage};

/// A program and its arguments, stored separately so paths are always literal.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct ExternalTool {
    pub program: String,
    pub arguments: String,
    pub working_directory: String,
}

const BUILTINS: &[&str] = &[
    "ProjectFileDir",
    "PROJECT_DIR",
    "FilePath",
    "FileDir",
    "FileName",
    "USER_HOME",
];

impl ExternalTool {
    /// Build a safely quoted command for the Run window's POSIX shell.
    /// Split the arguments *before* inserting any project-controlled text.
    pub fn command(
        &self,
        root: &Path,
        file: Option<&Path>,
        variables: &BTreeMap<String, String>,
    ) -> Result<(String, PathBuf)> {
        let expand = |source: &str| -> Result<String> {
            let mut expanded = String::new();
            let mut rest = source;
            while let Some((before, token)) = rest.split_once('$') {
                expanded.push_str(before);
                let (name, tail) = token
                    .split_once('$')
                    .context("Use $$ for a literal dollar sign.")?;
                rest = tail;
                let active = || file.context("Open a file before running this tool.");
                let value = match name {
                    "" => "$".to_owned(),
                    "PROJECT_DIR" | "ProjectFileDir" => root.display().to_string(),
                    "FilePath" => active()?.display().to_string(),
                    "FileDir" => active()?
                        .parent()
                        .context("No parent directory.")?
                        .display()
                        .to_string(),
                    "FileName" => active()?
                        .file_name()
                        .context("No file name.")?
                        .to_string_lossy()
                        .into_owned(),
                    "USER_HOME" => dirs::home_dir()
                        .context("No home directory.")?
                        .display()
                        .to_string(),
                    key => variables
                        .get(key)
                        .with_context(|| format!("Define ${key}$ in Settings › Path Variables."))?
                        .clone(),
                };
                expanded.push_str(&value);
            }
            expanded.push_str(rest);
            ensure!(
                !expanded.contains('\0'),
                "Invalid character in tool command."
            );
            Ok(expanded)
        };
        let program = expand(self.program.trim())?;
        ensure!(
            !program.is_empty() && !program.starts_with('-'),
            "Enter an executable name or path."
        );
        let arguments =
            shell_words::split(&self.arguments).context("Check the quotes in Arguments.")?;
        let mut words = vec![program];
        for arg in arguments {
            words.push(expand(&arg)?);
        }
        let cwd = root.join(expand(self.working_directory.trim())?);
        Ok((format!("exec {}", shell_words::join(words)), cwd))
    }
}

impl SettingsDialog {
    pub(crate) fn render_external_tools(&self, cx: &mut Context<Self>) -> AnyElement {
        let variable = self.page() == SettingsPage::PathVariables;
        let text = *cx.ij_tokens().text();
        let (heading, hint, add) = if variable {
            (
                "Named paths",
                "Use $NAME$ in an external tool’s program, arguments or working directory.",
                "Add Path Variable…",
            )
        } else {
            (
                "Programs",
                "Apply your changes, then choose a tool from the Tools menu. Output appears in the Run window.",
                "Add Tool…",
            )
        };
        let rows: Vec<(&String, &String)> = if variable {
            self.pending.path_variables.iter().collect()
        } else {
            self.pending
                .external_tools
                .iter()
                .map(|(name, tool)| (name, &tool.program))
                .collect()
        };
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(group_title(heading, cx))
            .child(div().text_color(text.info_foreground()).child(hint))
            .children(rows.into_iter().map(|(name, value)| {
                let edit = name.clone();
                let remove = name.clone();
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .flex_1()
                            .child(div().truncate().child(name.clone()))
                            .child(
                                div()
                                    .truncate()
                                    .text_color(text.info_foreground())
                                    .child(value.clone()),
                            ),
                    )
                    .child(
                        PushButton::new(format!("tool-edit-{name}"), "Edit…").on_click(
                            cx.listener(move |this, _, window, cx| {
                                this.edit_tool(variable, Some(edit.clone()), window, cx);
                            }),
                        ),
                    )
                    .child(
                        PushButton::new(format!("tool-remove-{name}"), "Remove").on_click(
                            cx.listener(move |this, _, _, cx| {
                                if variable {
                                    this.pending.path_variables.remove(&remove);
                                } else {
                                    this.pending.external_tools.remove(&remove);
                                }
                                cx.notify();
                            }),
                        ),
                    )
            }))
            .child(
                div()
                    .flex()
                    .child(PushButton::new("tools-add", add).on_click(cx.listener(
                        move |this, _, window, cx| {
                            this.edit_tool(variable, None, window, cx);
                        },
                    ))),
            )
            .into_any_element()
    }

    fn edit_tool(
        &self,
        variable: bool,
        old: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = old.as_deref().unwrap_or_default();
        let tool = self
            .pending
            .external_tools
            .get(name)
            .cloned()
            .unwrap_or_default();
        let value = if variable {
            self.pending
                .path_variables
                .get(name)
                .cloned()
                .unwrap_or_default()
        } else {
            tool.program
        };
        let initial = [
            name.to_owned(),
            value,
            tool.arguments,
            tool.working_directory,
        ];
        let owner = cx.entity().downgrade();
        let form = cx.new(|cx| ToolForm {
            owner,
            variable,
            old,
            error: None,
            fields: initial.map(|value| {
                cx.new(|cx| {
                    let mut input = InputState::new(window, cx);
                    input.set_value(value, window, cx);
                    input
                })
            }),
        });
        let focus = std::cell::Cell::new(true);
        window.open_dialog(cx, move |dialog, window, cx| {
            if focus.replace(false) {
                let input = form.read(cx).fields[0].clone();
                input.update(cx, |input, cx| input.focus(window, cx));
            }
            let confirm = form.clone();
            dialog
                .title(if variable {
                    "Path Variable"
                } else {
                    "External Tool"
                })
                .centered()
                .entrance(DialogEntrance::None)
                .overlay_closable(false)
                .on_ok(move |_, _, cx| confirm.update(cx, |form, cx| form.save(cx)))
                .child(form.clone())
        });
    }
}

struct ToolForm {
    owner: WeakEntity<SettingsDialog>,
    variable: bool,
    old: Option<String>,
    fields: [Entity<InputState>; 4],
    error: Option<SharedString>,
}

impl ToolForm {
    fn save(&mut self, cx: &mut Context<Self>) -> bool {
        let [name, program, arguments, working_directory] = self
            .fields
            .each_ref()
            .map(|input| input.read(cx).value().trim().to_owned());
        let Some(owner) = self.owner.upgrade() else {
            return true;
        };
        let pending = owner.read(cx).pending();
        let duplicate = self.old.as_ref() != Some(&name)
            && if self.variable {
                pending.path_variables.contains_key(&name)
            } else {
                pending.external_tools.contains_key(&name)
            };
        let problem = if name.is_empty() || program.is_empty() {
            Some(if self.variable {
                "Enter a name and a path."
            } else {
                "Enter a name and a program."
            })
        } else if duplicate {
            Some("This name is already in use.")
        } else if self.variable
            && (BUILTINS.contains(&name.as_str())
                || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
        {
            Some("Choose a non-reserved name with letters, digits or underscores.")
        } else if !self.variable && shell_words::split(&arguments).is_err() {
            Some("Check the quotes in Arguments.")
        } else {
            None
        };
        if let Some(problem) = problem {
            self.error = Some(problem.into());
            cx.notify();
            return false;
        }
        owner.update(cx, |owner, cx| {
            if self.variable {
                if let Some(old) = &self.old {
                    owner.pending.path_variables.remove(old);
                }
                owner.pending.path_variables.insert(name, program);
            } else {
                if let Some(old) = &self.old {
                    owner.pending.external_tools.remove(old);
                }
                owner.pending.external_tools.insert(
                    name,
                    ExternalTool {
                        program,
                        arguments,
                        working_directory,
                    },
                );
            }
            cx.notify();
        });
        true
    }
}

impl Render for ToolForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let text = *cx.ij_tokens().text();
        let labels: &[&'static str] = if self.variable {
            &["Name", "Path"]
        } else {
            &["Name", "Program", "Arguments", "Working directory"]
        };
        div().flex().flex_col().gap_2()
            .children(labels.iter().enumerate().map(|(ix, label)| {
                div().flex().flex_col().gap_1().child(*label)
                    .child(text_field(&self.fields[ix], format!("tool-input-{ix}"), true, cx).aria_label(*label))
            }))
            .when(!self.variable, |el| el.child(div().text_color(text.info_foreground())
                .child("Use $ProjectFileDir$, $FilePath$, $FileDir$, $FileName$ or a path variable. Quote arguments containing spaces. Leave the working directory blank for the project root.")))
            .when_some(self.error.clone(), |el, error| el.child(div().text_color(text.error_foreground()).child(error)))
            .child(div().flex().gap_2().justify_end()
                .child(PushButton::new("tool-cancel", "Cancel").on_click(|_, window, cx| window.close_dialog(cx)))
                .child(PushButton::new("tool-save", "OK").default_button().on_click(cx.listener(|this, _, window, cx| {
                    if this.save(cx) { window.close_dialog(cx); }
                }))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholders_are_substituted_after_splitting_and_stay_literal() {
        let tool = ExternalTool {
            program: "$BIN$/tool".into(),
            arguments: r#"--project=$ProjectFileDir$ "$FileName$" $FilePath$ 'with spaces' $$"#
                .into(),
            working_directory: "$FileDir$".into(),
        };
        let vars = BTreeMap::from([("BIN".into(), "/opt/my tools".into())]);
        let root = Path::new("/a project");
        let file = root.join("src/a'$(ignored);$BIN$.rs");
        let (command, cwd) = tool.command(root, Some(&file), &vars).unwrap();
        assert_eq!(cwd, root.join("src"));
        assert_eq!(
            shell_words::split(&command).unwrap(),
            [
                "exec",
                "/opt/my tools/tool",
                "--project=/a project",
                "a'$(ignored);$BIN$.rs",
                "/a project/src/a'$(ignored);$BIN$.rs",
                "with spaces",
                "$",
            ]
        );
    }

    #[test]
    fn invalid_commands_are_not_run() {
        let root = Path::new("/project");
        for arguments in ["$FilePath$", "$MISSING$", "'unclosed", "trailing $"] {
            let tool = ExternalTool {
                program: "example".into(),
                arguments: arguments.into(),
                ..Default::default()
            };
            assert!(tool.command(root, None, &BTreeMap::new()).is_err());
        }
    }

    #[test]
    fn tool_and_path_variables_round_trip() {
        let mut settings = crate::UserSettings::default();
        settings
            .path_variables
            .insert("BIN".into(), "/opt/my tools".into());
        settings.external_tools.insert(
            "My Tool".into(),
            ExternalTool {
                program: "$BIN$/my-tool".into(),
                ..Default::default()
            },
        );
        let saved = toml::to_string(&settings).unwrap();
        let loaded: crate::UserSettings = toml::from_str(&saved).unwrap();
        assert_eq!(loaded.external_tools, settings.external_tools);
        assert_eq!(loaded.path_variables, settings.path_variables);
        assert!(
            toml::from_str::<crate::UserSettings>("")
                .unwrap()
                .external_tools
                .is_empty()
        );
    }
}
