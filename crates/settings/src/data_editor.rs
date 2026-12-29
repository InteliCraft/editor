//! Preferences for View › View as Table.
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Window, div};
use ij_theme::{ActiveIjTheme as _, ij_px};
use serde::{Deserialize, Serialize};

use crate::SettingsDialog;
use crate::widgets::{CheckBox, field_row, group_title};

const LIMIT: &str = "table-preview-limit";
const LIMITS: [usize; 3] = [25, 100, 250];

/// Display options for a snapshot of the active editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct DataEditorSettings {
    pub row_limit: usize,
    pub row_numbers: bool,
    pub show_nulls: bool,
}

impl Default for DataEditorSettings {
    fn default() -> Self {
        Self {
            row_limit: 100,
            row_numbers: true,
            show_nulls: true,
        }
    }
}

impl SettingsDialog {
    pub(crate) fn create_data_editor_controls(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.choice(
            LIMIT,
            LIMITS.map(|limit| limit.to_string().into()).to_vec(),
            LIMITS
                .iter()
                .position(|limit| *limit == self.pending.data_editor.row_limit),
            window,
            cx,
            |settings, ix| {
                if let Some(limit) = LIMITS.get(ix) {
                    settings.data_editor.row_limit = *limit;
                }
            },
        );
    }

    pub(crate) fn render_data_editor(&self, cx: &mut Context<Self>) -> AnyElement {
        let options = self.pending.data_editor;
        let width = ij_px(cx.ij_tokens().settings().combo_width(), cx);
        div().flex().flex_col().gap_3()
            .child(group_title("JSON table preview", cx))
            .child("Open a JSON array of objects and choose View › View as Table to preview up to 16 columns. Files up to 1 MiB are supported.")
            .child(field_row(cx).child("Maximum rows").child(self.combo_box(LIMIT, width, cx)))
            .child(CheckBox::new("table-row-numbers").label("Show row numbers").checked(options.row_numbers)
                .on_click(cx.listener(|this, checked: &bool, _, cx| {
                    this.pending.data_editor.row_numbers = *checked;
                    cx.notify();
                })))
            .child(CheckBox::new("table-show-nulls").label("Display null values as null").checked(options.show_nulls)
                .on_click(cx.listener(|this, checked: &bool, _, cx| {
                    this.pending.data_editor.show_nulls = *checked;
                    cx.notify();
                })))
            .into_any_element()
    }
}
