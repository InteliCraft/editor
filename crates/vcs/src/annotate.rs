//! Annotate with Git Blame: the blame of an editor's file as IntelliJ's
//! annotation gutter shows it (`AnnotateToggleAction`,
//! `AspectAnnotationFieldGutter`): a date and an author column, the rows
//! of each commit filled with its age color (`ColorMode.ORDER`), the lines
//! of the newest commit in the last-commit color, and the commit's
//! message, hash and author in the tooltip. Lines not committed yet are
//! left blank.

use std::collections::HashMap;

use editor::{AnnotationLine, GutterAnnotations};
use gpui_kit::{Hsla, SharedString};
use ij_theme::IjColor;
use ij_theme::tokens::VcsTokens;

use crate::git::blame::{Blame, BlameCommit, short_author};
use crate::git::model::CommitId;

/// Which columns the annotations show (the "View" toggles,
/// `ShowHideAspectAction`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AnnotationColumns {
    pub date: bool,
    pub author: bool,
}

impl Default for AnnotationColumns {
    fn default() -> Self {
        Self {
            date: true,
            author: true,
        }
    }
}

/// `ColorGenerator.generateLinearColorSequence`: the anchors with
/// `between` colors blended in between each pair.
pub fn color_sequence(anchors: &[IjColor], between: usize) -> Vec<IjColor> {
    let mut colors = Vec::new();
    for pair in anchors.windows(2) {
        let (from, to) = (pair[0], pair[1]);
        colors.push(from);
        for step in 1..=between {
            let t = step as f32 / (between + 1) as f32;
            let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
            colors.push(IjColor::from_rgb(
                mix(from.red(), to.red()),
                mix(from.green(), to.green()),
                mix(from.blue(), to.blue()),
            ));
        }
    }
    colors.extend(anchors.last().copied());
    colors
}

/// Each committed revision's age color, newest brightest
/// (`AnnotateToggleAction.computeBgColors`, the order map): none when
/// there is only one revision.
pub fn order_colors(blame: &Blame, tokens: &VcsTokens) -> HashMap<CommitId, IjColor> {
    // `AnnotationsSettings`: 5 anchors, 4 colors between them.
    let palette = color_sequence(&tokens.annotation_anchors(), 4);
    let ordered: Vec<&BlameCommit> = blame
        .ordered_commits()
        .into_iter()
        .filter(|commit| !commit.is_uncommitted())
        .collect();
    if ordered.len() < 2 {
        return HashMap::new();
    }
    ordered
        .iter()
        .enumerate()
        .map(|(index, commit)| {
            let color = palette[palette.len() * index / ordered.len()];
            (commit.id().clone(), color)
        })
        .collect()
}

/// The date column: "Today", "Yesterday", else the system's short date
/// (`FileAnnotation.formatDate`, `DateFormatUtil.formatPrettyDate`).
pub fn format_annotation_date(time: i64, now: i64) -> String {
    let offset = crate::log_view::local_offset(time) as i64;
    let now_offset = crate::log_view::local_offset(now) as i64;
    let day = (time + offset).div_euclid(86_400);
    let today = (now + now_offset).div_euclid(86_400);
    if day == today {
        return "Today".to_owned();
    }
    if day + 1 == today {
        return "Yesterday".to_owned();
    }
    let full = crate::format_date(time, offset as i32);
    full.split(", ").next().unwrap_or(&full).to_owned()
}

/// The tooltip of a commit's rows (`AnnotationTooltipBuilder`):
/// `commit <hash>`, the author and date, then the message.
pub fn tooltip(commit: &BlameCommit) -> String {
    let offset = crate::log_view::local_offset(commit.time());
    format!(
        "commit {}\nAuthor: {} <{}>\nDate: {}\n\n{}",
        commit.id().short(),
        commit.author(),
        commit.author_email(),
        crate::format_date(commit.time(), offset),
        commit.summary()
    )
}

/// The gutter annotations of `blame` with `columns` shown.
pub fn gutter_annotations(
    blame: &Blame,
    columns: AnnotationColumns,
    tokens: &VcsTokens,
    now: i64,
) -> GutterAnnotations {
    let colors = order_colors(blame, tokens);
    let newest = blame
        .ordered_commits()
        .into_iter()
        .find(|commit| !commit.is_uncommitted())
        .map(|commit| commit.id().clone());
    let foreground: Hsla = tokens.annotation_foreground().into();
    let last_commit: Hsla = tokens.annotation_last_commit_foreground().into();
    let count = usize::from(columns.date) + usize::from(columns.author);
    let lines = (0..blame.line_count())
        .map(|row| {
            let commit = blame.commit_of(row)?;
            if commit.is_uncommitted() {
                return None;
            }
            let mut cells: Vec<SharedString> = Vec::with_capacity(count);
            if columns.date {
                cells.push(format_annotation_date(commit.time(), now).into());
            }
            if columns.author {
                cells.push(short_author(commit.author()).to_owned().into());
            }
            let color = if newest.as_ref() == Some(commit.id()) {
                last_commit
            } else {
                foreground
            };
            Some(
                AnnotationLine::new(cells, color)
                    .background(colors.get(commit.id()).map(|color| (*color).into()))
                    .tooltip(tooltip(commit)),
            )
        })
        .collect();
    GutterAnnotations::new(lines, count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_color_sequence_blends_between_anchors() {
        let anchors = [IjColor::from_rgb(0, 0, 0), IjColor::from_rgb(100, 100, 100)];
        let colors = color_sequence(&anchors, 4);
        assert_eq!(colors.len(), 6);
        assert_eq!(colors[0], anchors[0]);
        assert_eq!(colors[1], IjColor::from_rgb(20, 20, 20));
        assert_eq!(colors[5], anchors[1]);
        assert_eq!(color_sequence(&[anchors[0]; 5], 4).len(), 21);
    }

    #[test]
    fn dates_are_pretty_for_today_and_yesterday() {
        let now = 1_772_445_600;
        assert_eq!(format_annotation_date(now - 60, now), "Today");
        assert_eq!(format_annotation_date(now - 86_400, now), "Yesterday");
        let older = format_annotation_date(now - 10 * 86_400, now);
        assert!(older.contains("2026") || older.contains("/26"), "{older}");
    }
}
