//! Typed keys for the IntelliJ New UI icon set and their variant resolution.

use gpui_kit::component::{IconNamed, ThemeMode};
use gpui_kit::{Pixels, SharedString, px};

include!(concat!(env!("OUT_DIR"), "/icons.rs"));

/// Font size, in logical pixels, that IntelliJ's icon sizes are relative to.
///
/// IntelliJ draws 16px icons next to 13px UI text. Icons scale with the
/// window's rem size by the same ratio, so a UI zoom keeps them in proportion.
pub const BASE_FONT_SIZE: f32 = 13.;

/// The size tier an icon is drawn at.
///
/// When an icon has no file for the requested tier, the 16px file is drawn
/// scaled to the tier, as IntelliJ does (`loadIconCustomVersionOrScale`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum IconSize {
    /// 14px: diff gutter markers (`@14x14` files).
    XSmall,
    /// 16px: the default size of menus, trees, tabs and tool window toolbars.
    #[default]
    Small,
    /// 20px: the main toolbar and tool window stripe buttons (`@20x20` files).
    Toolbar,
}

impl IconSize {
    /// The nominal size in logical pixels at the 13px base font size.
    pub const fn base_size(self) -> f32 {
        match self {
            Self::XSmall => 14.,
            Self::Small => 16.,
            Self::Toolbar => 20.,
        }
    }

    /// The drawn size for a window whose rem size is `rem_size`.
    pub fn pixels(self, rem_size: Pixels) -> Pixels {
        px(self.base_size() * rem_size.as_f32() / BASE_FONT_SIZE)
    }

    const fn ix(self) -> usize {
        match self {
            Self::XSmall => 0,
            Self::Small => 1,
            Self::Toolbar => 2,
        }
    }
}

/// The generated data behind an [`IconKey`]. Paths are resolved at build time.
#[doc(hidden)]
#[derive(Debug, PartialEq, Eq, Hash)]
pub struct IconEntry {
    pub(crate) name: &'static str,
    /// `[size][mode]`: sizes as [`IconSize::ix`], modes light then dark.
    pub(crate) paths: [[&'static str; 2]; 3],
    /// Bit `IconSize::ix` is set when a file of that size exists.
    pub(crate) sizes: u8,
}

/// A compile-time checked reference to one icon of the IntelliJ New UI set.
///
/// Every icon is a constant in [`icons`], named after its file:
/// `general/chevronDown.svg` is [`icons::general::CHEVRON_DOWN`]. Resolve a key
/// to an asset path with [`IconKey::asset_path`], or draw it with
/// [`IjIcon`](crate::IjIcon).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct IconKey(&'static IconEntry);

impl IconKey {
    #[doc(hidden)]
    pub const fn from_entry(entry: &'static IconEntry) -> Self {
        Self(entry)
    }

    /// Looks up an icon by its path below the icon root without the size,
    /// theme suffix or extension, such as `"general/add"`.
    pub fn from_name(name: &str) -> Option<Self> {
        ALL_ICONS
            .binary_search_by(|key| key.name().cmp(name))
            .ok()
            .map(|ix| ALL_ICONS[ix])
    }

    /// Every icon in the set, sorted by name.
    pub fn all() -> &'static [IconKey] {
        &ALL_ICONS
    }

    /// The icon's name, such as `"general/add"`.
    pub fn name(self) -> &'static str {
        self.0.name
    }

    /// Whether the set has a file drawn for `size` without scaling.
    pub fn has_size(self, size: IconSize) -> bool {
        self.0.sizes & (1 << size.ix()) != 0
    }

    /// The asset path drawn for `size` in `mode`, such as
    /// `"ij/icons/general/add@20x20_dark.svg"`.
    ///
    /// Falls back to the 16px file when `size` has none, and to the light file
    /// when the icon has no dark variant.
    pub fn asset_path(self, size: IconSize, mode: ThemeMode) -> &'static str {
        self.0.paths[size.ix()][usize::from(mode.is_dark())]
    }
}

/// Lets an expui icon be drawn by gpui-kit's single-color `Icon`, which masks
/// the 16px light file and tints it with the text color.
impl IconNamed for IconKey {
    fn path(self) -> SharedString {
        self.asset_path(IconSize::Small, ThemeMode::Light).into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_dark_and_toolbar_variants() {
        let add = icons::general::ADD;
        assert_eq!(add.name(), "general/add");
        assert_eq!(
            add.asset_path(IconSize::Small, ThemeMode::Light),
            "ij/icons/general/add.svg"
        );
        assert_eq!(
            add.asset_path(IconSize::Small, ThemeMode::Dark),
            "ij/icons/general/add_dark.svg"
        );
        assert_eq!(
            add.asset_path(IconSize::Toolbar, ThemeMode::Light),
            "ij/icons/general/add@20x20.svg"
        );
        assert_eq!(
            add.asset_path(IconSize::Toolbar, ThemeMode::Dark),
            "ij/icons/general/add@20x20_dark.svg"
        );
        assert!(add.has_size(IconSize::Toolbar));
    }

    #[test]
    fn falls_back_to_the_base_size() {
        let close = icons::general::CLOSE;
        assert!(!close.has_size(IconSize::Toolbar));
        assert_eq!(
            close.asset_path(IconSize::Toolbar, ThemeMode::Dark),
            "ij/icons/general/close_dark.svg"
        );
        assert_eq!(
            close.asset_path(IconSize::XSmall, ThemeMode::Light),
            "ij/icons/general/close.svg"
        );
    }

    #[test]
    fn falls_back_to_the_only_size() {
        // Diff markers exist only as 14px files.
        let arrow = icons::diff::ARROW;
        assert!(arrow.has_size(IconSize::XSmall));
        assert!(!arrow.has_size(IconSize::Small));
        assert_eq!(
            arrow.asset_path(IconSize::Small, ThemeMode::Dark),
            "ij/icons/diff/arrow@14x14_dark.svg"
        );
    }

    #[test]
    fn falls_back_to_light_without_a_dark_file() {
        let white = icons::general::CHEVRON_DOWN_LARGE_WHITE;
        assert_eq!(
            white.asset_path(IconSize::Small, ThemeMode::Dark),
            "ij/icons/general/chevronDownLargeWhite.svg"
        );
    }

    #[test]
    fn looks_up_keys_by_name() {
        assert_eq!(IconKey::from_name("general/add"), Some(icons::general::ADD));
        assert_eq!(
            IconKey::from_name("general/inspections/inspectionsOKEmpty"),
            Some(icons::general::inspections::INSPECTIONS_OK_EMPTY)
        );
        assert_eq!(IconKey::from_name("stub"), Some(icons::STUB));
        assert_eq!(IconKey::from_name("general/missing"), None);
        assert_eq!(IconKey::from_name("general/add_dark"), None);
        assert!(IconKey::all().len() > 800);
    }

    #[test]
    fn scales_with_the_rem_size() {
        assert_eq!(IconSize::Small.pixels(px(13.)), px(16.));
        assert_eq!(IconSize::Toolbar.pixels(px(13.)), px(20.));
        assert_eq!(IconSize::Small.pixels(px(26.)), px(32.));
    }
}
