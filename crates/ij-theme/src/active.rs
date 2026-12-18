//! The active IntelliJ theme: built-in themes, the GPUI global, and the one
//! sanctioned conversion from JBUI units to pixels.

use std::rc::Rc;
use std::sync::Arc;

use anyhow::{Context as _, Result, anyhow};
use gpui_kit::component::Theme;
use gpui_kit::{App, Global, Pixels, px};

use crate::loader::{ResolvedTheme, ThemeLoader};
use crate::projection;
use crate::scheme::{EditorColorScheme, SchemeLoader};
use crate::tokens::{IjTokens, UI_FONT_SIZE};
use crate::value::IjDensity;

/// A built-in theme.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum IjThemeKind {
    /// "Islands Dark", the default dark theme of the IntelliJ New UI.
    #[default]
    IslandsDark,
    /// "Islands Light".
    IslandsLight,
}

impl IjThemeKind {
    /// Every built-in theme.
    pub const ALL: [Self; 2] = [Self::IslandsDark, Self::IslandsLight];

    /// The upstream theme id (`<themeProvider id=…>`).
    pub const fn id(self) -> &'static str {
        match self {
            Self::IslandsDark => "Islands Dark",
            Self::IslandsLight => "Islands Light",
        }
    }

    /// Whether the theme is dark.
    pub const fn is_dark(self) -> bool {
        matches!(self, Self::IslandsDark)
    }
}

/// A fully resolved theme: the merged theme file, its editor color scheme,
/// and the shell tokens for both densities.
#[derive(Clone, Debug)]
pub struct IjTheme {
    kind: IjThemeKind,
    resolved: ResolvedTheme,
    scheme: EditorColorScheme,
    tokens: IjTokens,
    compact_tokens: IjTokens,
}

impl IjTheme {
    /// Loads a built-in theme and the editor color scheme it names.
    pub fn load(kind: IjThemeKind) -> Result<Self> {
        let resolved = ThemeLoader::builtin()
            .load(kind.id())
            .with_context(|| format!("loading theme `{}`", kind.id()))?;
        let scheme_name = resolved
            .editor_scheme()
            .ok_or_else(|| anyhow!("theme `{}` names no editor scheme", kind.id()))?;
        let scheme = SchemeLoader::builtin()
            .load(scheme_name)
            .with_context(|| format!("loading the editor scheme of theme `{}`", kind.id()))?;
        Ok(Self::from_parts(kind, resolved, scheme))
    }

    /// This theme with the editor color scheme `name` instead of its own
    /// (Settings › Editor › Color Scheme).
    pub fn with_scheme(&self, name: &str) -> Result<Self> {
        let scheme = SchemeLoader::builtin()
            .load(name)
            .with_context(|| format!("loading the editor scheme `{name}`"))?;
        Ok(Self::from_parts(self.kind, self.resolved.clone(), scheme))
    }

    /// The name of the editor color scheme the theme names.
    pub fn default_scheme_name(&self) -> Option<&str> {
        self.resolved.editor_scheme()
    }

    fn from_parts(kind: IjThemeKind, resolved: ResolvedTheme, scheme: EditorColorScheme) -> Self {
        Self {
            kind,
            tokens: IjTokens::resolve(&resolved, Some(&scheme), IjDensity::Default),
            compact_tokens: IjTokens::resolve(&resolved, Some(&scheme), IjDensity::Compact),
            resolved,
            scheme,
        }
    }

    /// Which built-in theme this is.
    pub fn kind(&self) -> IjThemeKind {
        self.kind
    }

    /// The upstream theme id.
    pub fn id(&self) -> &str {
        self.resolved.id()
    }

    /// The display name.
    pub fn name(&self) -> &str {
        self.resolved.name()
    }

    /// Whether the theme is dark.
    pub fn is_dark(&self) -> bool {
        self.resolved.is_dark()
    }

    /// The merged theme file, for keys the tokens do not cover.
    pub fn resolved(&self) -> &ResolvedTheme {
        &self.resolved
    }

    /// The editor color scheme.
    pub fn scheme(&self) -> &EditorColorScheme {
        &self.scheme
    }

    /// The shell tokens at `density`.
    pub fn tokens(&self, density: IjDensity) -> &IjTokens {
        match density {
            IjDensity::Default => &self.tokens,
            IjDensity::Compact => &self.compact_tokens,
        }
    }
}

/// The built-in themes, loaded once.
#[derive(Clone, Debug)]
pub struct IjThemes {
    themes: Vec<Arc<IjTheme>>,
}

impl IjThemes {
    /// Loads every built-in theme.
    pub fn builtin() -> Result<Self> {
        let themes = IjThemeKind::ALL
            .into_iter()
            .map(|kind| IjTheme::load(kind).map(Arc::new))
            .collect::<Result<_>>()?;
        Ok(Self { themes })
    }

    /// The theme of `kind`.
    pub fn get(&self, kind: IjThemeKind) -> &Arc<IjTheme> {
        self.themes
            .iter()
            .find(|theme| theme.kind() == kind)
            .expect("every IjThemeKind is loaded by IjThemes::builtin")
    }

    /// Every theme, in [`IjThemeKind::ALL`] order.
    pub fn iter(&self) -> impl Iterator<Item = &Arc<IjTheme>> {
        self.themes.iter()
    }
}

/// The app-wide active theme and density.
struct ActiveState {
    themes: IjThemes,
    theme: Arc<IjTheme>,
    density: IjDensity,
    /// The editor color scheme chosen in Settings, over the theme's own.
    scheme: Option<String>,
}

impl ActiveState {
    /// The theme of `kind` with the chosen scheme.
    fn compose(&self, kind: IjThemeKind) -> Arc<IjTheme> {
        let base = self.themes.get(kind);
        match self.scheme.as_deref() {
            Some(name) if base.default_scheme_name() != Some(name) => {
                match base.with_scheme(name) {
                    Ok(theme) => Arc::new(theme),
                    Err(error) => {
                        eprintln!("intelicraft: {error:#}");
                        base.clone()
                    }
                }
            }
            _ => base.clone(),
        }
    }
}

impl Global for ActiveState {}

/// Reads the active IntelliJ theme from an [`App`], as
/// `gpui_kit::component::ActiveTheme` does for the component theme.
///
/// Requires [`init`] to have run.
pub trait ActiveIjTheme {
    /// The active theme.
    fn ij_theme(&self) -> &Arc<IjTheme>;

    /// The active density.
    fn ij_density(&self) -> IjDensity;

    /// The active theme's shell tokens at the active density.
    fn ij_tokens(&self) -> &IjTokens;
}

impl ActiveIjTheme for App {
    fn ij_theme(&self) -> &Arc<IjTheme> {
        &self.global::<ActiveState>().theme
    }

    fn ij_density(&self) -> IjDensity {
        self.global::<ActiveState>().density
    }

    fn ij_tokens(&self) -> &IjTokens {
        let state = self.global::<ActiveState>();
        state.theme.tokens(state.density)
    }
}

/// Loads the built-in themes and activates Islands Dark at the default
/// density.
///
/// Call it once, after `gpui_kit::init`: it replaces the component theme's
/// colors, fonts, and radii with the IntelliJ ones. Calling it again resets
/// the active theme and density.
///
/// # Panics
///
/// Panics if an embedded theme or scheme fails to load, which the crate's
/// tests rule out.
pub fn init(cx: &mut App) {
    let themes = IjThemes::builtin().expect("embedded IntelliJ themes are well-formed");
    let theme = themes.get(IjThemeKind::default()).clone();
    cx.set_global(ActiveState {
        themes,
        theme,
        density: IjDensity::Default,
        scheme: None,
    });
    project(cx, Zoom::Reset);
}

/// Activates a built-in theme and projects it onto the component theme.
/// Every window is refreshed.
pub fn set_active(kind: IjThemeKind, cx: &mut App) {
    let state = cx.global_mut::<ActiveState>();
    state.theme = state.compose(kind);
    project(cx, Zoom::Keep);
}

/// Uses the built-in editor color scheme `name` instead of the theme's own,
/// or with `None` the theme's own again. Every window is refreshed.
pub fn set_editor_scheme(name: Option<&str>, cx: &mut App) {
    let state = cx.global_mut::<ActiveState>();
    if state.scheme.as_deref() == name {
        return;
    }
    state.scheme = name.map(str::to_owned);
    let kind = state.theme.kind();
    state.theme = state.compose(kind);
    project(cx, Zoom::Keep);
}

/// The editor color schemes that can be chosen, by name.
pub fn editor_scheme_names() -> Vec<String> {
    SchemeLoader::builtin().names().map(str::to_owned).collect()
}

/// Switches the density and projects the theme again. Every window is
/// refreshed.
pub fn set_density(density: IjDensity, cx: &mut App) {
    cx.global_mut::<ActiveState>().density = density;
    project(cx, Zoom::Keep);
}

/// The built-in themes.
pub fn themes(cx: &App) -> &IjThemes {
    &cx.global::<ActiveState>().themes
}

/// What a projection does with the component theme's font sizes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Zoom {
    /// Set the IntelliJ sizes: 13 for the UI and the editor.
    Reset,
    /// Keep the current sizes. The base font is the application zoom
    /// control, so switching theme or density must not undo a zoom.
    Keep,
}

/// Writes the active theme onto the component theme through `Theme::update`,
/// which keeps colors, tokens, and the Base projection in step.
fn project(cx: &mut App, zoom: Zoom) {
    let state = cx.global::<ActiveState>();
    let theme = state.theme.clone();
    let density = state.density;
    let config = Rc::new(projection::theme_config(&theme, density));
    let overrides = projection::ColorOverrides::new(&theme, density);
    Theme::update(cx, |component_theme| {
        let font_sizes = (component_theme.font_size, component_theme.mono_font_size);
        component_theme.apply_config(&config);
        overrides.apply(component_theme);
        // IntelliJ's scroll bars are always shown except on macOS, where
        // they follow the system setting (`MacScrollBarUI`).
        if !cfg!(target_os = "macos") {
            component_theme.scrollbar_mode = gpui_kit::component::scroll::ScrollbarMode::Always;
        }
        if zoom == Zoom::Keep {
            (component_theme.font_size, component_theme.mono_font_size) = font_sizes;
        }
    });
}

/// The UI scale: the component theme's base font size over IntelliJ's 13.
///
/// The base font is the application zoom control, so 1.0 means one JBUI unit
/// is one pixel, exactly as in an unscaled IDE.
pub fn scale(cx: &App) -> f32 {
    f32::from(Theme::global(cx).font_size) / UI_FONT_SIZE as f32
}

/// Converts an unscaled JBUI integer to pixels at the current [`scale`].
///
/// This, [`ij_px_f`], and [`ij_radius`] are the only sanctioned ways to turn
/// an IntelliJ metric into pixels.
pub fn ij_px(value: i32, cx: &App) -> Pixels {
    px(value as f32 * scale(cx))
}

/// [`ij_px`] for fractional metrics such as a border width.
pub fn ij_px_f(value: f32, cx: &App) -> Pixels {
    px(value * scale(cx))
}

/// The corner radius of an `*_arc` token: half the arc, at the current
/// [`scale`]. Swing arcs are diameters.
pub fn ij_radius(arc: i32, cx: &App) -> Pixels {
    px(arc as f32 / 2. * scale(cx))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::TestAppContext;

    #[gpui_kit::test]
    fn the_chosen_scheme_replaces_the_themes_own(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            init(cx);
            let names = editor_scheme_names();
            assert!(names.iter().any(|name| name == "Darcula"), "{names:?}");
            let own = cx.ij_theme().scheme().default_background();
            set_editor_scheme(Some("Default"), cx);
            let chosen = cx.ij_theme().scheme().default_background();
            assert_ne!(own, chosen, "the light Default scheme over Islands Dark");
            // Switching the theme keeps the chosen scheme.
            set_active(IjThemeKind::IslandsLight, cx);
            assert_eq!(cx.ij_theme().scheme().default_background(), chosen);
            set_active(IjThemeKind::IslandsDark, cx);
            set_editor_scheme(None, cx);
            assert_eq!(cx.ij_theme().scheme().default_background(), own);
        });
    }
}
