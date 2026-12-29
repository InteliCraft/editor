//! IntelliJ themes for Intelicraft.
//!
//! This crate loads the unmodified IntelliJ Platform theme files
//! (`assets/ij/themes/**/*.theme.json`) and editor color schemes
//! (`assets/ij/**/*.xml`) with the IDE's own semantics, resolves them into
//! typed design tokens, and projects them onto the GPUI Kit component theme.
//!
//! # The only place for IntelliJ pixel and color literals
//!
//! The coding guides forbid raw `px(...)` values and raw colors in
//! application UI; "the theme/token definition itself" is the exception, and
//! this crate is that definition. Every IntelliJ metric and color the
//! application draws must come from here:
//!
//! - a color or metric that a theme file defines is read from the file;
//! - a default that IntelliJ keeps in Java or Kotlin code is written once in
//!   [`tokens`], next to a comment citing the upstream source;
//! - pixels are produced only by [`ij_px`], [`ij_px_f`], and [`ij_radius`].
//!
//! Other crates read `cx.ij_tokens()` and never spell a hex color or a pixel
//! count of their own.
//!
//! # Modules
//!
//! | Module | What it owns |
//! | --- | --- |
//! | [`value`] | The value model: [`IjColor`], [`IjInsets`], [`IjSize`], [`IjValue`], [`IjDensity`], [`IjOs`]. No GPUI types. |
//! | [`loader`] | [`ThemeLoader`] and [`ResolvedTheme`]: JSONC parsing, `parentTheme` merging, named colors, `*` wildcards, `.compact` and `alt.` variants, `os.*` values. No GPUI types. |
//! | [`scheme`] | [`SchemeLoader`] and [`EditorColorScheme`]: `parent_scheme` inheritance and `baseAttributes` fallbacks. No GPUI types. |
//! | [`tokens`] | [`IjTokens`]: one typed group per shell area, unscaled JBUI integers and resolved colors. No GPUI types. |
//! | `active` (re-exported here) | [`IjTheme`], [`IjThemes`], the active-theme global, [`init`], [`set_active`], [`set_density`], [`scale`], [`ij_px`]. |
//! | `projection` (private) | The mapping onto the component theme and the editor highlight theme, and `From<IjColor>` for GPUI color types. |
//!
//! # Units
//!
//! Metrics are unscaled JBUI integers: one unit is one pixel when the UI font
//! is IntelliJ's 13px. The component theme's base font size is the
//! application zoom control, so [`scale`] is `font_size / 13` and [`ij_px`]
//! multiplies by it. Tokens named `*_arc` are Swing arc diameters; see
//! [`tokens`] and [`ij_radius`].
//!
//! # Use
//!
//! ```no_run
//! use gpui_kit::{App, IntoElement, ParentElement, Styled, div};
//! use ij_theme::{ActiveIjTheme, IjThemeKind, ij_px, ij_radius};
//!
//! fn setup(cx: &mut App) {
//!     gpui_kit::init(cx);
//!     ij_theme::init(cx); // Islands Dark, default density
//!     ij_theme::set_active(IjThemeKind::IslandsLight, cx);
//! }
//!
//! fn island(cx: &App) -> impl IntoElement {
//!     let tokens = cx.ij_tokens();
//!     div()
//!         .bg(tokens.tool_window().background())
//!         .rounded(ij_radius(tokens.island().arc(), cx))
//!         .child(
//!             div()
//!                 .h(ij_px(tokens.tool_window().header_height(), cx))
//!                 .text_color(tokens.text().foreground()),
//!         )
//! }
//! ```
//!
//! The fonts named by the projection, Inter and JetBrains Mono, must be
//! registered with GPUI by the application; this crate does not embed them.

mod active;
mod jsonc;
pub mod loader;
mod projection;
pub mod scheme;
pub mod tokens;
pub mod value;

pub use active::{
    ActiveIjTheme, IjTheme, IjThemeKind, IjThemes, editor_scheme_names, ij_px, ij_px_f, ij_radius,
    init, register_editor_schemes, register_theme, scale, set_active, set_active_theme,
    set_appearance_options, set_density, set_editor_scheme, themes, unregister_editor_schemes,
    unregister_theme,
};
pub use loader::{ResolvedTheme, ThemeLoader, UnresolvedColor, UnresolvedSite};
pub use scheme::{EditorColorScheme, EffectType, SchemeLoader, TextAttributes};
pub use tokens::IjTokens;
pub use value::{IjBorder, IjColor, IjDensity, IjInsets, IjOs, IjSize, IjValue};
