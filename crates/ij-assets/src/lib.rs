//! IntelliJ New UI icons and fonts for Intelicraft.
//!
//! - [`IjAssets`] is the application's asset source: the IntelliJ New UI
//!   (`expui`) icons under `ij/icons/`, the bundled fonts under `fonts/`, and
//!   gpui-kit's component icons for every other path.
//! - [`icons`] holds a compile-time checked [`IconKey`] for every icon,
//!   generated from the asset folder; [`IconKey::asset_path`] picks the light
//!   or dark file and the 16px or 20px version.
//! - [`IjIcon`] draws an icon in full color, sized relative to the window's
//!   rem size and recolored by the [`IconPalette`] set with
//!   [`set_icon_palette`].
//! - [`register_fonts`] adds Inter ([`UI_FONT_FAMILY`]) and JetBrains Mono
//!   ([`EDITOR_FONT_FAMILY`]); [`install_icon_resolver`] makes stock gpui-kit
//!   components draw IntelliJ glyphs instead of Lucide ones.
//!
//! ```no_run
//! use gpui_kit::*;
//! use ij_assets::IjAssets;
//!
//! gpui_kit::application().with_assets(IjAssets).run(|cx| {
//!     gpui_kit::init(cx);
//!     ij_assets::init(cx).expect("bundled fonts load");
//! });
//! ```
//!
//! # Licensing
//!
//! The icons are from IntelliJ Community
//! (<https://github.com/JetBrains/intellij-community>), Copyright 2000-2026
//! JetBrains s.r.o. and contributors, under the Apache License 2.0; see the
//! repository's `NOTICE` and `assets/ij/LICENSE.txt`. The Inter and JetBrains
//! Mono typefaces are under the SIL Open Font License 1.1
//! (`LICENSES/OFL-1.1.txt`). Both are embedded unmodified; recoloring happens
//! in memory when an icon is drawn. This crate's own code is MIT OR
//! Apache-2.0.

mod assets;
mod element;
mod fonts;
mod icon;
mod lucide;
mod palette;

pub use assets::{FONT_PREFIX, ICON_PREFIX, IjAssets};
pub use element::{IjIcon, ij_icon};
pub use fonts::{EDITOR_FONT_FAMILY, UI_FONT_FAMILY, register_fonts};
pub use icon::{BASE_FONT_SIZE, IconKey, IconSize, icons};
pub use lucide::{install_icon_resolver, lucide_replacement};
pub use palette::{IconPalette, icon_palette, set_icon_palette};

/// Registers the bundled fonts and installs the component icon resolver.
///
/// Call after `gpui_kit::init`, with [`IjAssets`] as the application's asset
/// source.
pub fn init(cx: &mut gpui_kit::App) -> anyhow::Result<()> {
    register_fonts(cx)?;
    install_icon_resolver(cx);
    Ok(())
}
