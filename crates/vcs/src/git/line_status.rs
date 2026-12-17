//! Line status: how the current text of a file differs from its `HEAD`
//! version, in whole lines, as IntelliJ's `LineStatusTracker` ranges.

use std::ops::Range;

use similar::{Algorithm, DiffOp};

/// How a [`LineRange`] differs (`Range.INSERTED`, `MODIFIED`, `DELETED`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LineChange {
    Added,
    Modified,
    Deleted,
}

/// One changed range: lines of the current text and the base lines they
/// replace. Line numbers are zero-based; a deletion has an empty `current`
/// range at the line after the removed ones, an addition an empty `base`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineRange {
    kind: LineChange,
    current: Range<usize>,
    base: Range<usize>,
}

impl LineRange {
    pub fn new(kind: LineChange, current: Range<usize>, base: Range<usize>) -> Self {
        Self {
            kind,
            current,
            base,
        }
    }

    pub fn kind(&self) -> LineChange {
        self.kind
    }

    /// The lines of the current text.
    pub fn current(&self) -> Range<usize> {
        self.current.clone()
    }

    /// The lines of the base text.
    pub fn base(&self) -> Range<usize> {
        self.base.clone()
    }
}

/// The changed ranges of `current` against `base`, in order.
pub fn line_ranges(base: &str, current: &str) -> Vec<LineRange> {
    line_ranges_with(base, current, false)
}

/// [`line_ranges`], optionally treating lines that differ only in
/// whitespace as equal (the diff viewer's "Ignore whitespaces").
pub fn line_ranges_with(base: &str, current: &str, ignore_whitespace: bool) -> Vec<LineRange> {
    let normalize = |text: &str| -> Vec<String> {
        text.split_inclusive('\n')
            .map(|line| {
                if ignore_whitespace {
                    line.split_whitespace().collect::<String>()
                } else {
                    line.trim_end_matches('\n').to_owned()
                }
            })
            .collect()
    };
    let old = normalize(base);
    let new = normalize(current);
    let ops = similar::capture_diff_slices(Algorithm::Patience, &old, &new);
    ranges_of(&ops)
}

fn ranges_of(ops: &[DiffOp]) -> Vec<LineRange> {
    let mut out: Vec<LineRange> = Vec::new();
    for op in ops {
        let range = match *op {
            DiffOp::Equal { .. } => continue,
            DiffOp::Delete {
                old_index,
                old_len,
                new_index,
            } => LineRange::new(
                LineChange::Deleted,
                new_index..new_index,
                old_index..old_index + old_len,
            ),
            DiffOp::Insert {
                old_index,
                new_index,
                new_len,
            } => LineRange::new(
                LineChange::Added,
                new_index..new_index + new_len,
                old_index..old_index,
            ),
            DiffOp::Replace {
                old_index,
                old_len,
                new_index,
                new_len,
            } => LineRange::new(
                LineChange::Modified,
                new_index..new_index + new_len,
                old_index..old_index + old_len,
            ),
        };
        // A deletion next to an insertion is one modification.
        if let Some(last) = out.last_mut()
            && last.current.end == range.current.start
            && last.base.end == range.base.start
        {
            last.current.end = range.current.end;
            last.base.end = range.base.end;
            last.kind = LineChange::Modified;
            continue;
        }
        out.push(range);
    }
    out
}

/// A unified patch of the whole file `path` from `base` to `current`, with
/// every unchanged line as context, so a diff viewer shows the full file
/// (IntelliJ's diff shows whole files), and the ranges it was built from.
pub fn whole_file_patch(
    path: &str,
    base: &str,
    current: &str,
    ignore_whitespace: bool,
) -> (String, Vec<LineRange>) {
    let ranges = line_ranges_with(base, current, ignore_whitespace);
    let old: Vec<&str> = base.lines().collect();
    let new: Vec<&str> = current.lines().collect();
    let mut patch = format!("diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n");
    if old.is_empty() && new.is_empty() {
        return (patch, ranges);
    }
    let start = |len: usize| usize::from(len > 0);
    patch.push_str(&format!(
        "@@ -{},{} +{},{} @@\n",
        start(old.len()),
        old.len(),
        start(new.len()),
        new.len()
    ));
    let mut n = 0;
    let emit_context = |patch: &mut String, n: &mut usize, until: usize| {
        while *n < until && *n < new.len() {
            patch.push(' ');
            patch.push_str(new[*n]);
            patch.push('\n');
            *n += 1;
        }
    };
    for range in &ranges {
        emit_context(&mut patch, &mut n, range.current.start);
        for line in &old[range.base.clone()] {
            patch.push('-');
            patch.push_str(line);
            patch.push('\n');
        }
        for line in &new[range.current.clone()] {
            patch.push('+');
            patch.push_str(line);
            patch.push('\n');
        }
        n = range.current.end;
    }
    let total = new.len();
    emit_context(&mut patch, &mut n, total);
    (patch, ranges)
}

/// The byte offset of each line start of `text`, plus `text.len()` at the
/// end, so line `n` spans `starts[n]..starts[n + 1]`.
pub fn line_starts(text: &str) -> Vec<usize> {
    let mut starts = vec![0];
    starts.extend(text.match_indices('\n').map(|(ix, _)| ix + 1));
    if *starts.last().unwrap_or(&0) != text.len() {
        starts.push(text.len());
    }
    starts
}

/// The byte range of `lines` in a text with `starts` (see
/// [`line_starts`]). An empty line range is an empty byte range at the
/// start of its line.
pub fn byte_range(starts: &[usize], lines: Range<usize>) -> Range<usize> {
    let end_of_text = *starts.last().unwrap_or(&0);
    let at = |line: usize| starts.get(line).copied().unwrap_or(end_of_text);
    at(lines.start)..at(lines.end)
}

/// The text of `lines` of `text`.
pub fn lines_text(text: &str, lines: Range<usize>) -> &str {
    let starts = line_starts(text);
    let range = byte_range(&starts, lines);
    &text[range]
}

/// `text` with `lines` replaced by `replacement`: the rollback of one
/// range puts the base lines back.
pub fn replace_lines(text: &str, lines: Range<usize>, replacement: &str) -> String {
    let starts = line_starts(text);
    let range = byte_range(&starts, lines);
    let mut out = String::with_capacity(text.len() + replacement.len());
    out.push_str(&text[..range.start]);
    // Text without a final newline: keep the lines apart.
    if range.start == text.len() && !text.is_empty() && !text.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(replacement);
    out.push_str(&text[range.end..]);
    out
}
