//! Hyperlinks in a terminal grid: OSC 8 links the application printed, and
//! the http(s) URLs and file paths the terminal finds in plain text, as
//! IntelliJ's terminal does with its `UrlFilter` and file hyperlink filters.
//!
//! A link is followed with Ctrl+click and underlined while Ctrl is held
//! over it (`TerminalHyperlinkHighlighter`).

use std::ops::Range;
use std::path::{Path, PathBuf};

use crate::core::{Cell, CellText, Snapshot, flags};

/// Where a link goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LinkTarget {
    /// A URL, opened in the browser.
    Url(String),
    /// A file, opened in the editor, at a 1-based line and column when the
    /// text gave them.
    File {
        path: PathBuf,
        line: Option<u32>,
        column: Option<u32>,
    },
}

/// A link on the screen: a run of columns of one viewport row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Link {
    pub(crate) row: u16,
    pub(crate) columns: Range<u16>,
    pub(crate) target: LinkTarget,
}

/// What [`detect`] finds in a line of text, before paths are checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Found {
    Url(String),
    Path {
        path: String,
        line: Option<u32>,
        column: Option<u32>,
    },
}

/// The URL schemes found in plain text.
const SCHEMES: &[&str] = &["https://", "http://"];

/// Characters that end a URL or a path: blanks, quotes and brackets that
/// usually surround one.
fn is_delimiter(c: char) -> bool {
    c.is_whitespace() || matches!(c, '"' | '\'' | '`' | '<' | '>' | '|' | '\u{0}')
}

/// Trailing punctuation that belongs to the sentence, not the link. A
/// closing bracket stays when the link opened it.
fn trim_trailing(text: &str) -> &str {
    let mut end = text.len();
    loop {
        let Some(last) = text[..end].chars().next_back() else {
            return &text[..end];
        };
        let unbalanced = |open: char, close: char| {
            last == close && text[..end].matches(open).count() < text[..end].matches(close).count()
        };
        if matches!(last, '.' | ',' | ';' | ':' | '!' | '?')
            || unbalanced('(', ')')
            || unbalanced('[', ']')
            || unbalanced('{', '}')
        {
            end -= last.len_utf8();
        } else {
            return &text[..end];
        }
    }
}

/// Splits a `:line` or `:line:column` suffix off a path, as compilers and
/// test runners print them (`src/main.rs:12:5`).
fn split_position(token: &str) -> (&str, Option<u32>, Option<u32>) {
    let mut parts = token.rsplitn(3, ':');
    let last = parts.next().unwrap_or_default();
    let middle = parts.next();
    let first = parts.next();
    match (first, middle, last.parse::<u32>()) {
        (Some(path), Some(line), Ok(column)) if line.parse::<u32>().is_ok() => {
            (path, line.parse().ok(), Some(column))
        }
        (_, Some(_), Ok(line)) => {
            let path = &token[..token.len() - last.len() - 1];
            (path, Some(line), None)
        }
        _ => (token, None, None),
    }
}

/// Whether `text` looks like a file path: it has a folder separator, or a
/// name with an extension (`Cargo.toml`, `README.md`).
fn looks_like_path(text: &str) -> bool {
    if text.is_empty() || text.chars().all(|c| matches!(c, '.' | '/' | '~')) {
        return false;
    }
    let name = text.rsplit('/').next().unwrap_or(text);
    let has_extension = name
        .rfind('.')
        .is_some_and(|dot| dot > 0 && dot + 1 < name.len());
    text.contains('/') || has_extension
}

/// The URLs and path-like words of `line`, with their byte ranges. Paths
/// are only candidates: the caller checks that they exist.
pub(crate) fn detect(line: &str) -> Vec<(Range<usize>, Found)> {
    let mut found = Vec::new();
    let mut start = 0;
    while start < line.len() {
        let rest = &line[start..];
        let Some(offset) = rest.find(|c: char| !is_delimiter(c)) else {
            break;
        };
        let word_start = start + offset;
        let word_len = line[word_start..]
            .find(is_delimiter)
            .unwrap_or(line.len() - word_start);
        let word = &line[word_start..word_start + word_len];
        start = word_start + word_len;

        // A URL may follow other text in the word (`url=https://…`).
        if let Some((at, _)) = SCHEMES
            .iter()
            .filter_map(|scheme| word.find(scheme).map(|at| (at, scheme)))
            .min_by_key(|(at, _)| *at)
        {
            let url = trim_trailing(&word[at..]);
            if SCHEMES
                .iter()
                .any(|scheme| url.len() > scheme.len() && url.starts_with(scheme))
            {
                let begin = word_start + at;
                found.push((begin..begin + url.len(), Found::Url(url.to_string())));
            }
            continue;
        }

        // Another scheme's URL is neither a link nor a path.
        if word.contains("://") {
            continue;
        }
        // Leading brackets and quotes are not part of a path.
        let lead = word.len() - word.trim_start_matches(['(', '[', '{']).len();
        let token = trim_trailing(&word[lead..]);
        let (path, line_number, column) = split_position(token);
        if looks_like_path(path) {
            let begin = word_start + lead;
            found.push((
                begin..begin + token.len(),
                Found::Path {
                    path: path.to_string(),
                    line: line_number,
                    column,
                },
            ));
        }
    }
    found
}

/// A detected path resolved against `base`, if it names an existing file
/// or folder. `~/` is the home folder.
pub(crate) fn resolve_path(path: &str, base: Option<&Path>) -> Option<PathBuf> {
    let candidate = if let Some(rest) = path.strip_prefix("~/") {
        std::env::var_os("HOME").map(|home| PathBuf::from(home).join(rest))?
    } else {
        let path = Path::new(path);
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            base?.join(path)
        }
    };
    candidate.exists().then_some(candidate)
}

/// The target of an OSC 8 URI: a `file://` URI opens the file, anything
/// else the browser.
pub(crate) fn uri_target(uri: &str) -> LinkTarget {
    match uri.strip_prefix("file://") {
        Some(rest) => {
            // `file://host/path`: the path starts at the first slash.
            let path = rest.find('/').map_or(rest, |slash| &rest[slash..]);
            LinkTarget::File {
                path: PathBuf::from(crate::core::percent_decode(path)),
                line: None,
                column: None,
            }
        }
        None => LinkTarget::Url(uri.to_string()),
    }
}

/// A row's text and, for each byte of it, the column it is drawn in.
fn row_text(cells: &[Cell]) -> (String, Vec<u16>) {
    let mut text = String::new();
    let mut columns = Vec::new();
    for (x, cell) in cells.iter().enumerate() {
        if cell.has(flags::SPACER) {
            continue;
        }
        let before = text.len();
        match &cell.text {
            CellText::Empty => text.push(' '),
            CellText::Char(c) => text.push(*c),
            CellText::Cluster(cluster) => text.push_str(cluster),
        }
        columns.extend(std::iter::repeat_n(x as u16, text.len() - before));
    }
    (text, columns)
}

/// The columns `bytes` of a row's text cover.
fn column_span(columns: &[u16], cells: &[Cell], bytes: Range<usize>) -> Range<u16> {
    let start = columns.get(bytes.start).copied().unwrap_or(0);
    let last = columns
        .get(bytes.end.saturating_sub(1))
        .copied()
        .unwrap_or(start);
    let wide = cells
        .get(usize::from(last))
        .is_some_and(|cell| cell.has(flags::WIDE));
    start..last + if wide { 2 } else { 1 }
}

/// The link at column `x` of row `y`: an OSC 8 link, else a URL or an
/// existing path in the row's text, paths resolved against `base`.
pub(crate) fn link_at(snapshot: &Snapshot, x: u16, y: u16, base: Option<&Path>) -> Option<Link> {
    if let Some(link) = snapshot
        .hyperlinks
        .iter()
        .find(|link| link.row == y && link.columns.contains(&x))
    {
        return Some(Link {
            row: y,
            columns: link.columns.clone(),
            target: uri_target(&link.uri),
        });
    }
    let cells = snapshot.lines.get(usize::from(y))?;
    let (text, columns) = row_text(cells);
    detect(&text).into_iter().find_map(|(bytes, found)| {
        let span = column_span(&columns, cells, bytes);
        if !span.contains(&x) {
            return None;
        }
        let target = match found {
            Found::Url(url) => LinkTarget::Url(url),
            Found::Path { path, line, column } => LinkTarget::File {
                path: resolve_path(&path, base)?,
                line,
                column,
            },
        };
        Some(Link {
            row: y,
            columns: span,
            target,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(line: &str) -> Vec<(&str, Found)> {
        detect(line)
            .into_iter()
            .map(|(range, found)| (&line[range], found))
            .collect()
    }

    fn url(text: &str) -> Found {
        Found::Url(text.to_string())
    }

    fn path(text: &str, line: Option<u32>, column: Option<u32>) -> Found {
        Found::Path {
            path: text.to_string(),
            line,
            column,
        }
    }

    #[test]
    fn urls_end_at_blanks_and_trailing_punctuation() {
        assert_eq!(
            texts("see https://example.com/a?b=c#d, then"),
            vec![(
                "https://example.com/a?b=c#d",
                url("https://example.com/a?b=c#d")
            )]
        );
        assert_eq!(
            texts("(http://example.com/x)."),
            vec![("http://example.com/x", url("http://example.com/x"))]
        );
        // A bracket the URL opened is part of it.
        assert_eq!(
            texts("https://en.wikipedia.org/wiki/Rust_(language)"),
            vec![(
                "https://en.wikipedia.org/wiki/Rust_(language)",
                url("https://en.wikipedia.org/wiki/Rust_(language)")
            )]
        );
        assert_eq!(
            texts("<https://example.com>"),
            vec![("https://example.com", url("https://example.com"))]
        );
        assert_eq!(
            texts("url=https://example.com"),
            vec![("https://example.com", url("https://example.com"))]
        );
        // A scheme alone, or another scheme, is not a link.
        assert!(texts("https:// ftp://example.com").is_empty());
    }

    #[test]
    fn paths_with_positions() {
        assert_eq!(
            texts("  --> src/main.rs:12:5"),
            vec![("src/main.rs:12:5", path("src/main.rs", Some(12), Some(5)))]
        );
        assert_eq!(
            texts("at /tmp/build.log:7."),
            vec![("/tmp/build.log:7", path("/tmp/build.log", Some(7), None))]
        );
        assert_eq!(
            texts("Cargo.lock  README.md  src"),
            vec![
                ("Cargo.lock", path("Cargo.lock", None, None)),
                ("README.md", path("README.md", None, None)),
            ]
        );
        assert_eq!(
            texts("(./tests/store.rs)"),
            vec![("./tests/store.rs", path("./tests/store.rs", None, None))]
        );
        assert_eq!(
            texts("~/notes.txt"),
            vec![("~/notes.txt", path("~/notes.txt", None, None))]
        );
    }

    #[test]
    fn words_that_are_not_paths() {
        assert!(texts("hello world 1.2 ... / ~ .hidden").len() == 1);
        assert_eq!(texts("v1.2"), vec![("v1.2", path("v1.2", None, None))]);
        assert!(texts("inventory $").is_empty());
        assert!(texts("").is_empty());
    }

    #[test]
    fn paths_resolve_against_the_working_directory() {
        let dir = std::env::temp_dir().join(format!("terminal-links-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/main.rs"), "fn main() {}\n").unwrap();
        assert_eq!(
            resolve_path("src/main.rs", Some(&dir)),
            Some(dir.join("src/main.rs"))
        );
        assert_eq!(resolve_path("src/missing.rs", Some(&dir)), None);
        assert_eq!(resolve_path("src/main.rs", None), None);
        let absolute = dir.join("src/main.rs");
        assert_eq!(
            resolve_path(absolute.to_str().unwrap(), None),
            Some(absolute.clone())
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn osc8_file_uris_open_files() {
        assert_eq!(
            uri_target("file://host/tmp/a%20b.txt"),
            LinkTarget::File {
                path: PathBuf::from("/tmp/a b.txt"),
                line: None,
                column: None
            }
        );
        assert_eq!(
            uri_target("https://example.com"),
            LinkTarget::Url("https://example.com".into())
        );
    }
}
