//! View › View as Table takes an immutable snapshot, including unsaved edits.
use std::rc::Rc;

use anyhow::{Context as _, Result, ensure};
use gpui_kit::component::WindowExt as _;
use gpui_kit::prelude::*;
use gpui_kit::{App, FontWeight, Window, div, rems, uniform_list};
use ij_theme::ActiveIjTheme as _;
use serde_json::Value;
use settings::{DataEditorSettings, SettingsStore};

use crate::{FileTab, Workspace};

const MAX_BYTES: usize = 1024 * 1024;
const MAX_COLUMNS: usize = 16;
const TOO_LARGE: &str = "Table previews support up to 1 MiB of JSON.";

struct Preview {
    header: Vec<String>,
    rows: Vec<Vec<String>>,
    summary: String,
}

fn cell(text: &str) -> String {
    let mut value = text
        .chars()
        .take(120)
        .collect::<String>()
        .replace(['\n', '\r', '\t'], " ");
    if value.chars().count() == 120 && text.chars().nth(120).is_some() {
        value.push('…');
    }
    value
}

fn preview(text: &str, options: DataEditorSettings) -> Result<Preview> {
    ensure!(text.len() <= MAX_BYTES, TOO_LARGE);
    let value: Value = serde_json::from_str(text)?;
    let records = value.as_array().context("Open a JSON array of objects.")?;
    ensure!(
        !records.is_empty() && records.iter().all(Value::is_object),
        "Expected a non-empty array of JSON objects."
    );
    let sample = &records[..records.len().min(options.row_limit.clamp(1, 250))];
    let mut keys = Vec::new();
    for key in sample
        .iter()
        .filter_map(Value::as_object)
        .flat_map(|row| row.keys())
    {
        if !keys.contains(&key) {
            keys.push(key);
        }
        if keys.len() > MAX_COLUMNS {
            break;
        }
    }
    ensure!(
        !keys.is_empty(),
        "No object fields were found in the preview rows."
    );
    let limited = keys.len() > MAX_COLUMNS;
    keys.truncate(MAX_COLUMNS);
    let mut header = keys.iter().map(|key| cell(key)).collect::<Vec<_>>();
    if options.row_numbers {
        header.insert(0, "#".into());
    }
    let rows = sample
        .iter()
        .enumerate()
        .map(|(ix, record)| {
            let mut row = Vec::new();
            if options.row_numbers {
                row.push((ix + 1).to_string());
            }
            for key in &keys {
                row.push(match record.get(key.as_str()) {
                    None => String::new(),
                    Some(Value::Null) if !options.show_nulls => String::new(),
                    Some(Value::String(value)) => cell(value),
                    Some(value) => cell(&value.to_string()),
                });
            }
            row
        })
        .collect();
    let row_label = if records.len() == 1 { "row" } else { "rows" };
    let column_label = if keys.len() == 1 { "column" } else { "columns" };
    let summary = format!(
        "Showing {} of {} {row_label} · {}{} {column_label} · Preview only",
        sample.len(),
        records.len(),
        if limited { "first " } else { "" },
        keys.len()
    );
    Ok(Preview {
        header,
        rows,
        summary,
    })
}

pub(crate) fn show(window: &mut Window, cx: &mut App) {
    let tab = Workspace::for_window(window, cx)
        .and_then(|workspace| workspace.read(cx).active_item(cx))
        .and_then(|item| FileTab::of(item.as_ref()));
    let Some(tab) = tab else {
        return error(
            "Open a JSON file to preview it as a table.".into(),
            window,
            cx,
        );
    };
    let tab = tab.read(cx);
    let text = tab.editor().read(cx).editor_state().read(cx).text();
    if text.len() > MAX_BYTES {
        return error(TOO_LARGE.into(), window, cx);
    }
    let title = format!(
        "View as Table — {}",
        tab.path().file_name().unwrap_or_default().to_string_lossy()
    );
    let text = text.to_string();
    let options = SettingsStore::global(cx).settings().data_editor;
    let task = cx
        .background_executor()
        .spawn(async move { preview(&text, options) });
    window
        .spawn(cx, async move |cx| {
            let result = task.await;
            let _ = cx.update(|window, cx| match result {
                Ok(data) => display(title, Rc::new(data), options.row_numbers, window, cx),
                Err(problem) => error(format!("Could not preview the JSON. {problem}"), window, cx),
            });
        })
        .detach();
}

fn error(message: String, window: &mut Window, cx: &mut App) {
    window.open_alert_dialog(cx, move |dialog, _, _| {
        dialog.title("View as Table").description(message.clone())
    });
}

fn display(title: String, data: Rc<Preview>, numbered: bool, window: &mut Window, cx: &mut App) {
    window.open_dialog(cx, move |dialog, window, cx| {
        let border = cx.ij_tokens().component().border_color();
        let width = move |ix| if numbered && ix == 0 { 4.0 } else { 14.0 };
        let row = move |values: &[String]| {
            div()
                .flex()
                .h_7()
                .items_center()
                .border_b_1()
                .border_color(border)
                .children(values.iter().enumerate().map(|(ix, value)| {
                    div()
                        .w(rems(width(ix)))
                        .flex_none()
                        .px_2()
                        .truncate()
                        .child(value.clone())
                }))
        };
        let table = data.clone();
        let total_width: f32 = (0..data.header.len()).map(width).sum();
        dialog
            .title(title.clone())
            .centered()
            .width(window.viewport_size().width * 0.9)
            .child(
                div()
                    .text_color(cx.ij_tokens().text().info_foreground())
                    .child(data.summary.clone()),
            )
            .child(
                div()
                    .id("table-preview")
                    .overflow_x_scroll()
                    .h(window.viewport_size().height * 0.6)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .h_full()
                            .flex_none()
                            .w(rems(total_width))
                            .child(
                                row(&data.header)
                                    .flex_none()
                                    .font_weight(FontWeight::SEMIBOLD),
                            )
                            .child(
                                uniform_list("table-rows", table.rows.len(), move |range, _, _| {
                                    range.map(|ix| row(&table.rows[ix])).collect()
                                })
                                .flex_1()
                                .min_h_0(),
                            ),
                    ),
            )
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_sparse_table_and_null_display() {
        let mut options = DataEditorSettings::default();
        options.row_limit = 2;
        let json = r#"[{"a":1},{"b":null},{"c":2}]"#;
        let table = preview(json, options).unwrap();
        assert_eq!(table.header, ["#", "a", "b"]);
        assert_eq!(table.rows[0], ["1", "1", ""]);
        assert_eq!(table.rows[1], ["2", "", "null"]);
        options.row_numbers = false;
        options.show_nulls = false;
        assert_eq!(preview(json, options).unwrap().rows[1], ["", ""]);
        let fields = (0..20)
            .map(|ix| format!(r#""col{ix}":{ix}"#))
            .collect::<Vec<_>>()
            .join(",");
        let wide = preview(&format!("[{{{fields}}}]"), options).unwrap();
        assert_eq!(wide.header.len(), MAX_COLUMNS);
        assert!(wide.summary.contains("first 16 columns"));
        assert!(preview("[]", options).is_err());
        assert!(preview("[1]", options).is_err());
        assert!(preview(&" ".repeat(MAX_BYTES + 1), options).is_err());
    }
}
