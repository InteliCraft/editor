//! [`EditorOptions`]: the Settings › Editor options the editor follows
//! (`EditorSettingsExternalizable`): the font, caret blinking, soft wraps,
//! the smart Home key and what a save does to the text.
//!
//! The options are a GPUI global; every [`crate::FileEditor`] observes it.
//! Without one the editor uses IntelliJ's defaults.

use std::collections::HashSet;
use std::ops::Range;
use std::path::Path;
use std::sync::{LazyLock, Mutex};

use gpui_kit::{App, Global};
use ij_theme::ActiveIjTheme as _;
use ij_theme::tokens::{EDITOR_FONT_FAMILY, EDITOR_FONT_SIZE, EDITOR_LINE_SPACING};

/// "Remove trailing spaces on:" (`EditorSettingsExternalizable`
/// `STRIP_TRAILING_SPACES_*`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum StripTrailingSpaces {
    /// The check box is off.
    None,
    /// "Modified lines": the lines changed since the file was opened or
    /// last saved.
    #[default]
    Modified,
    /// "All lines".
    All,
}

/// The Soft Wraps patterns IntelliJ ships (`SOFT_WRAP_FILE_MASKS`).
pub const DEFAULT_SOFT_WRAP_FILES: &str = "*.md; *.txt; *.rst; *.adoc";

/// The editor options from Settings. A GPUI global; see [`set_editor_options`].
#[derive(Clone, Debug, PartialEq)]
pub struct EditorOptions {
    /// Editor › Font: the family.
    pub font_family: String,
    /// The size in points.
    pub font_size: f32,
    /// The line height as a multiple of the font height.
    pub line_spacing: f32,
    /// "Caret blinking (ms)": on or off.
    pub caret_blinking: bool,
    /// The blink period in milliseconds.
    pub caret_blink_period_ms: u32,
    /// "Soft-wrap these files:".
    pub soft_wraps: bool,
    /// The file patterns, `;`-separated, with `*` and `?`.
    pub soft_wrap_files: String,
    /// "Home moves caret to first non-whitespace character".
    pub smart_home: bool,
    /// Keep a private local copy of previous saved versions.
    pub local_history: bool,
    /// "Remove trailing spaces on:".
    pub strip_trailing_spaces: StripTrailingSpaces,
    /// "Keep trailing spaces on caret line".
    pub keep_trailing_spaces_on_caret_line: bool,
    /// "Remove trailing blank lines at the end of saved files".
    pub remove_trailing_blank_lines: bool,
    /// "Ensure every saved file ends with a line break".
    pub ensure_line_feed: bool,
}

impl Default for EditorOptions {
    fn default() -> Self {
        Self {
            font_family: EDITOR_FONT_FAMILY.to_owned(),
            font_size: EDITOR_FONT_SIZE as f32,
            line_spacing: EDITOR_LINE_SPACING,
            caret_blinking: true,
            caret_blink_period_ms: DEFAULT_BLINK_PERIOD_MS,
            soft_wraps: true,
            soft_wrap_files: DEFAULT_SOFT_WRAP_FILES.to_owned(),
            smart_home: true,
            local_history: true,
            strip_trailing_spaces: StripTrailingSpaces::Modified,
            keep_trailing_spaces_on_caret_line: true,
            remove_trailing_blank_lines: false,
            ensure_line_feed: false,
        }
    }
}

/// `EditorSettingsExternalizable.BLINKING_RANGE` default.
pub const DEFAULT_BLINK_PERIOD_MS: u32 = 500;

impl Global for EditorOptions {}

impl EditorOptions {
    /// The options in effect: the global, else the defaults with the
    /// theme's caret period.
    pub fn get(cx: &App) -> Self {
        cx.try_global::<Self>().cloned().unwrap_or_else(|| Self {
            caret_blink_period_ms: cx.ij_tokens().code_editor().caret_blink_period_ms().max(0)
                as u32,
            ..Self::default()
        })
    }

    /// The caret blink period; zero keeps the caret shown.
    pub fn blink_period(&self) -> std::time::Duration {
        if self.caret_blinking {
            std::time::Duration::from_millis(u64::from(self.caret_blink_period_ms))
        } else {
            std::time::Duration::ZERO
        }
    }

    /// Whether the file at `path` is soft-wrapped.
    pub fn soft_wraps(&self, path: Option<&Path>) -> bool {
        if !self.soft_wraps {
            return false;
        }
        let Some(name) = path
            .and_then(Path::file_name)
            .and_then(|name| name.to_str())
        else {
            return false;
        };
        self.soft_wrap_files
            .split([';', ','])
            .map(str::trim)
            .filter(|pattern| !pattern.is_empty())
            .any(|pattern| wildcard_match(pattern, name))
    }

    /// The font family, interned so editor metrics stay `Copy`.
    pub(crate) fn family(&self) -> &'static str {
        intern(&self.font_family)
    }
}

/// Makes `options` the editor options; open editors follow.
pub fn set_editor_options(options: EditorOptions, cx: &mut App) {
    if cx.try_global::<EditorOptions>() != Some(&options) {
        cx.set_global(options);
    }
}

fn intern(text: &str) -> &'static str {
    static INTERNED: LazyLock<Mutex<HashSet<&'static str>>> = LazyLock::new(Default::default);
    let mut interned = INTERNED.lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(found) = interned.get(text) {
        return found;
    }
    let leaked: &'static str = Box::leak(text.to_owned().into_boxed_str());
    interned.insert(leaked);
    leaked
}

/// `*` and `?` matching of a whole file name, case-insensitively as
/// IntelliJ's file masks.
pub(crate) fn wildcard_match(pattern: &str, name: &str) -> bool {
    fn matches(pattern: &[char], name: &[char]) -> bool {
        match pattern.split_first() {
            None => name.is_empty(),
            Some(('*', rest)) => (0..=name.len()).any(|skip| matches(rest, &name[skip..])),
            Some(('?', rest)) => !name.is_empty() && matches(rest, &name[1..]),
            Some((c, rest)) => name
                .split_first()
                .is_some_and(|(n, tail)| n.eq_ignore_ascii_case(c) && matches(rest, tail)),
        }
    }
    let pattern: Vec<char> = pattern.chars().collect();
    let name: Vec<char> = name.chars().collect();
    matches(&pattern, &name)
}

/// The first non-whitespace column of the line around `offset`, for the
/// smart Home key: from anywhere else on the line the caret goes there;
/// from there (or on a blank line) it goes to the line start.
pub fn smart_home_target(text: &str, offset: usize) -> usize {
    let offset = offset.min(text.len());
    let start = text[..offset].rfind('\n').map_or(0, |ix| ix + 1);
    let end = text[start..].find('\n').map_or(text.len(), |ix| start + ix);
    let indent = text[start..end]
        .find(|c: char| c != ' ' && c != '\t')
        .map(|ix| start + ix);
    match indent {
        Some(first) if first != offset => first,
        _ => start,
    }
}

/// What a save does to `text` (`TrailingSpacesStripper`): the replacement
/// for the whole text, or `None` when nothing changes. `modified` holds the
/// byte ranges of the current text changed since the last save; `caret` is
/// the caret offset.
pub fn clean_up_on_save(
    text: &str,
    options: &EditorOptions,
    modified: &[Range<usize>],
    caret: Option<usize>,
) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut line_start = 0;
    let caret_line_start = caret.map(|caret| {
        let caret = caret.min(text.len());
        text[..caret].rfind('\n').map_or(0, |ix| ix + 1)
    });
    for line in text.split_inclusive('\n') {
        let (body, newline) = match line.strip_suffix('\n') {
            Some(body) => match body.strip_suffix('\r') {
                Some(body) => (body, "\r\n"),
                None => (body, "\n"),
            },
            None => (line, ""),
        };
        let range = line_start..line_start + body.len();
        let strip = match options.strip_trailing_spaces {
            StripTrailingSpaces::None => false,
            StripTrailingSpaces::All => true,
            StripTrailingSpaces::Modified => modified
                .iter()
                .any(|changed| changed.start <= range.end && range.start <= changed.end),
        } && !(options.keep_trailing_spaces_on_caret_line
            && caret_line_start == Some(line_start));
        if strip {
            out.push_str(body.trim_end_matches([' ', '\t']));
        } else {
            out.push_str(body);
        }
        out.push_str(newline);
        line_start += line.len();
    }
    if options.remove_trailing_blank_lines {
        let trimmed = out.trim_end_matches(['\n', '\r', ' ', '\t']).len();
        // Keep the line break that ends the last line with text.
        let keep = out[trimmed..]
            .find('\n')
            .map_or(trimmed, |ix| trimmed + ix + 1);
        let protected = caret.is_some_and(|caret| caret > keep);
        if !protected {
            out.truncate(keep);
        }
    }
    if options.ensure_line_feed && !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    (out != text).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options(strip: StripTrailingSpaces) -> EditorOptions {
        EditorOptions {
            strip_trailing_spaces: strip,
            keep_trailing_spaces_on_caret_line: false,
            ..EditorOptions::default()
        }
    }

    #[test]
    #[allow(clippy::single_range_in_vec_init)]
    fn strips_all_or_modified_lines() {
        let text = "a  \nb \nc\t\n";
        assert_eq!(
            clean_up_on_save(text, &options(StripTrailingSpaces::All), &[], None).as_deref(),
            Some("a\nb\nc\n")
        );
        // Only the second line changed.
        assert_eq!(
            clean_up_on_save(text, &options(StripTrailingSpaces::Modified), &[4..6], None)
                .as_deref(),
            Some("a  \nb\nc\t\n")
        );
        assert_eq!(
            clean_up_on_save(text, &options(StripTrailingSpaces::None), &[0..10], None),
            None
        );
    }

    #[test]
    fn keeps_the_caret_line_and_ensures_a_line_feed() {
        let mut opts = options(StripTrailingSpaces::All);
        opts.keep_trailing_spaces_on_caret_line = true;
        opts.ensure_line_feed = true;
        assert_eq!(
            clean_up_on_save("a  \nb  ", &opts, &[], Some(6)).as_deref(),
            Some("a\nb  \n")
        );
        opts.remove_trailing_blank_lines = true;
        assert_eq!(
            clean_up_on_save("a\n\n\n", &opts, &[], None).as_deref(),
            Some("a\n")
        );
    }

    #[test]
    fn smart_home_toggles_between_indent_and_line_start() {
        let text = "x\n    let a;\n";
        assert_eq!(smart_home_target(text, 10), 6);
        assert_eq!(smart_home_target(text, 6), 2);
        assert_eq!(smart_home_target(text, 4), 6);
        assert_eq!(smart_home_target(text, 0), 0);
    }

    #[test]
    fn soft_wraps_follow_the_file_patterns() {
        let options = EditorOptions::default();
        assert!(options.soft_wraps(Some(Path::new("/p/README.md"))));
        assert!(!options.soft_wraps(Some(Path::new("/p/main.rs"))));
        let off = EditorOptions {
            soft_wraps: false,
            ..EditorOptions::default()
        };
        assert!(!off.soft_wraps(Some(Path::new("/p/README.md"))));
        assert!(wildcard_match("a?c.*", "abc.txt"));
    }
}
