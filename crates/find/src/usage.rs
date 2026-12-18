//! [`Usage`]: one place a symbol or a text occurs, as the usage views show
//! it: the file, the line, the line's code and the occurrence within it.

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};

use gpui_kit::{App, SharedString};
use lsp_types::{Location, Position};

/// One occurrence.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Usage {
    path: PathBuf,
    /// Where the occurrence starts and ends (LSP, UTF-16 columns).
    start: Position,
    end: Position,
    /// The code of the line, without its indent.
    code: SharedString,
    /// The occurrence's byte range in `code`.
    highlight: Range<usize>,
}

impl Usage {
    /// An occurrence in `path` from `start` to `end` on a line whose text
    /// is `line`.
    pub fn new(path: PathBuf, start: Position, end: Position, line: &str) -> Self {
        let line = line.trim_end_matches(['\n', '\r']);
        let indent = line.len() - line.trim_start().len();
        let byte = |character: u32| utf16_to_byte(line, character);
        let from = byte(start.character).max(indent) - indent;
        let to = if end.line == start.line {
            byte(end.character).max(indent) - indent
        } else {
            line.len() - indent
        };
        let code = &line[indent..];
        Self {
            path,
            start,
            end,
            code: code.to_owned().into(),
            highlight: from.min(code.len())..to.min(code.len()).max(from.min(code.len())),
        }
    }

    /// The file.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The file name.
    pub fn file_name(&self) -> String {
        self.path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    /// The zero-based line.
    pub fn line(&self) -> u32 {
        self.start.line
    }

    /// Where the occurrence starts.
    pub fn start(&self) -> Position {
        self.start
    }

    /// Where the occurrence ends.
    pub fn end(&self) -> Position {
        self.end
    }

    /// The line's code without its indent.
    pub fn code(&self) -> &SharedString {
        &self.code
    }

    /// The occurrence's byte range in [`Self::code`].
    pub fn highlight(&self) -> Range<usize> {
        self.highlight.clone()
    }

    /// `name.rs:12`, as the usage popups show a location.
    pub fn location(&self) -> SharedString {
        format!("{}:{}", self.file_name(), self.line() + 1).into()
    }

    /// The place to navigate to.
    pub fn place(&self) -> editor::Place {
        editor::Place {
            path: self.path.clone(),
            position: self.start,
        }
    }

    /// A stable key for element ids and tree nodes.
    pub fn key(&self) -> String {
        format!(
            "{}:{}:{}",
            self.path.display(),
            self.start.line,
            self.start.character
        )
    }
}

/// The byte offset of a UTF-16 column in `line`.
pub(crate) fn utf16_to_byte(line: &str, character: u32) -> usize {
    let mut units = 0u32;
    for (index, ch) in line.char_indices() {
        if units >= character {
            return index;
        }
        units += ch.len_utf16() as u32;
    }
    line.len()
}

/// The text of `path`: the open editor's buffer, else the file on disk.
pub(crate) fn file_text(path: &Path, cx: &App) -> Option<String> {
    match editor::open_editor(path, cx) {
        Some(editor) => Some(editor.read(cx).editor_state().read(cx).text().to_string()),
        None => std::fs::read_to_string(path).ok(),
    }
}

/// The usages at `locations`, sorted by file and position, with their
/// lines read from the open editors or the disk.
pub fn usages_from_locations(locations: Vec<Location>, cx: &App) -> Vec<Usage> {
    let mut texts: HashMap<PathBuf, Option<Vec<String>>> = HashMap::new();
    let mut usages: Vec<Usage> = locations
        .into_iter()
        .filter_map(|location| {
            let path = lang_api::uri_to_path(&location.uri)?;
            let lines = texts
                .entry(path.clone())
                .or_insert_with(|| {
                    file_text(&path, cx)
                        .map(|text| text.split('\n').map(str::to_owned).collect::<Vec<_>>())
                })
                .as_ref()?;
            let line = lines.get(location.range.start.line as usize)?;
            Some(Usage::new(
                path,
                location.range.start,
                location.range.end,
                line,
            ))
        })
        .collect();
    usages.sort_by(|a, b| {
        (a.path(), a.start.line, a.start.character).cmp(&(
            b.path(),
            b.start.line,
            b.start.character,
        ))
    });
    usages.dedup();
    usages
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_usage_drops_the_indent_and_keeps_the_occurrence() {
        let usage = Usage::new(
            "/p/src/main.rs".into(),
            Position::new(3, 12),
            Position::new(3, 18),
            "    let x = answer();\n",
        );
        assert_eq!(usage.code().as_ref(), "let x = answer();");
        assert_eq!(&usage.code()[usage.highlight()], "answer");
        assert_eq!(usage.location().as_ref(), "main.rs:4");
    }

    #[test]
    fn utf16_columns_map_to_bytes() {
        assert_eq!(utf16_to_byte("é = x", 4), 5);
        assert_eq!(utf16_to_byte("abc", 9), 3);
    }
}
