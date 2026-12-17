//! Redirects the Lucide icons gpui-kit components draw to IntelliJ glyphs.

use std::collections::HashMap;

use gpui_kit::component::{IconName, IconNamed, set_icon_resolver};
use gpui_kit::{App, SharedString};

use crate::icon::{IconKey, icons};

/// Lucide icons drawn inside gpui-kit components, and the IntelliJ icon that
/// replaces each.
///
/// Components draw icons as single-color masks tinted with the text color, so
/// only monochrome expui glyphs are listed; multi-color ones (filled status
/// discs, file and user icons with a light body) would draw as solid shapes.
/// Icons without a close IntelliJ counterpart (spinner, calendar, inbox,
/// panels, eye) keep their Lucide glyph.
const REPLACEMENTS: &[(IconName, IconKey)] = &[
    (IconName::Check, icons::actions::CHECKED),
    (IconName::CircleCheck, icons::actions::CHECKED),
    (IconName::Search, icons::general::SEARCH),
    (IconName::ChevronDown, icons::general::CHEVRON_DOWN),
    (IconName::ChevronUp, icons::general::CHEVRON_UP),
    (IconName::ChevronLeft, icons::general::CHEVRON_LEFT),
    (IconName::ChevronRight, icons::general::CHEVRON_RIGHT),
    (IconName::Close, icons::general::CLOSE),
    (IconName::Plus, icons::general::ADD),
    (IconName::Minus, icons::general::REMOVE),
    (IconName::Ellipsis, icons::general::MORE_HORIZONTAL),
    (IconName::EllipsisVertical, icons::general::MORE_VERTICAL),
    (IconName::Copy, icons::general::COPY),
    (IconName::Delete, icons::general::DELETE),
    (IconName::ArrowUp, icons::general::UP),
    (IconName::ArrowDown, icons::general::DOWN),
    (IconName::ArrowLeft, icons::general::LEFT),
    (IconName::ArrowRight, icons::general::RIGHT),
    (IconName::Info, icons::status::INFO_OUTLINE),
    (IconName::TriangleAlert, icons::status::WARNING_OUTLINE),
    (IconName::CircleX, icons::status::ERROR_OUTLINE),
    (IconName::ExternalLink, icons::ide::EXTERNAL_LINK),
    (IconName::Settings, icons::general::SETTINGS),
    (IconName::Menu, icons::general::MENU),
    (IconName::Undo, icons::general::UNDO),
    (IconName::Undo2, icons::general::UNDO),
    (IconName::Redo, icons::general::REDO),
    (IconName::Redo2, icons::general::REDO),
    (IconName::RefreshCw, icons::general::REFRESH),
    (IconName::Replace, icons::actions::REPLACE),
    (IconName::CaseSensitive, icons::inline::MATCH_CASE),
    (IconName::WholeWord, icons::inline::EXACT_WORDS),
    (IconName::Star, icons::nodes::STAR_EMPTY),
    (IconName::StarFill, icons::nodes::STAR),
    (IconName::Bell, icons::toolwindows::NOTIFICATIONS),
    (IconName::Pause, icons::run::PAUSE),
    (IconName::WindowClose, icons::windows::CLOSE),
    (IconName::WindowMaximize, icons::windows::MAXIMIZE),
    (IconName::WindowMinimize, icons::windows::MINIMIZE),
    (IconName::WindowRestore, icons::windows::RESTORE),
];

/// The IntelliJ icon drawn in place of a component's Lucide `icon`, if any.
pub fn lucide_replacement(icon: IconName) -> Option<IconKey> {
    let path = icon.path();
    REPLACEMENTS
        .iter()
        .find(|(name, _)| name.clone().path() == path)
        .map(|(_, key)| *key)
}

/// Makes gpui-kit components draw IntelliJ glyphs instead of their Lucide
/// icons (chevrons, close, check, search, plus/minus, ellipsis, arrows,
/// status, window controls and others; see [`lucide_replacement`]).
///
/// Replaces any icon resolver set before. The asset source must be
/// [`IjAssets`](crate::IjAssets) (or serve its `ij/icons/` paths).
pub fn install_icon_resolver(cx: &mut App) {
    let replacements: HashMap<SharedString, SharedString> = REPLACEMENTS
        .iter()
        .map(|(name, key)| (name.clone().path(), IconNamed::path(*key)))
        .collect();
    set_icon_resolver(cx, move |path, _| replacements.get(path).cloned());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_component_icons() {
        assert_eq!(
            lucide_replacement(IconName::ChevronDown),
            Some(icons::general::CHEVRON_DOWN)
        );
        assert_eq!(lucide_replacement(IconName::Loader), None);
    }

    #[test]
    fn replacement_names_are_unique() {
        let mut seen = std::collections::HashSet::new();
        for (name, _) in REPLACEMENTS {
            assert!(seen.insert(name.clone().path()), "{}", name.clone().path());
        }
    }
}
