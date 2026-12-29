//! The active IntelliJ theme: built-in themes, the GPUI global, and the one
//! sanctioned conversion from JBUI units to pixels.

use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use anyhow::{Context as _, Result, anyhow, bail};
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
    /// Whether a plugin added the theme rather than the IDE bundling it.
    from_plugin: bool,
    /// The editor scheme the theme uses when its `editorScheme` is a file
    /// path rather than a scheme name.
    scheme_name: Option<String>,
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

    /// Loads an IntelliJ `.theme.json` that is not bundled, such as a
    /// plugin's, over its `parentTheme` (a bundled theme). Its editor
    /// scheme is the one `editorScheme` names in `schemes`, else the scheme
    /// the theme's base of the same brightness uses.
    pub fn load_json(json: &str, schemes: &SchemeLoader) -> Result<Self> {
        // The id is the theme's name, so read the name first.
        let name = ThemeLoader::builtin()
            .with_source(PROVISIONAL_ID, json)
            .load(PROVISIONAL_ID)?
            .name()
            .to_owned();
        if name.is_empty() || name == PROVISIONAL_ID {
            bail!("the theme has no name");
        }
        if IjThemeKind::ALL.iter().any(|kind| kind.id() == name)
            || ThemeLoader::builtin().ids().any(|id| id == name)
        {
            bail!("the theme name `{name}` is taken by a bundled theme");
        }
        let resolved = ThemeLoader::builtin()
            .with_source(name.clone(), json)
            .load(&name)
            .with_context(|| format!("loading theme `{name}`"))?;
        let kind = if resolved.is_dark() {
            IjThemeKind::IslandsDark
        } else {
            IjThemeKind::IslandsLight
        };
        let scheme = resolved
            .editor_scheme()
            .and_then(|scheme| schemes.load(scheme).ok());
        let (scheme, scheme_name) = match scheme {
            Some(scheme) => (scheme, None),
            None => {
                let base = IjTheme::load(kind)?;
                let name = base.default_scheme_name().map(str::to_owned);
                (base.scheme, name)
            }
        };
        let mut theme = Self::from_parts(kind, resolved, scheme);
        theme.from_plugin = true;
        theme.scheme_name = scheme_name;
        Ok(theme)
    }

    /// This theme with the editor color scheme `name` instead of its own
    /// (Settings › Editor › Color Scheme).
    pub fn with_scheme(&self, name: &str) -> Result<Self> {
        self.with_scheme_from(&SchemeLoader::builtin(), name)
    }

    /// [`with_scheme`](Self::with_scheme) with the scheme from `schemes`.
    pub fn with_scheme_from(&self, schemes: &SchemeLoader, name: &str) -> Result<Self> {
        let scheme = schemes
            .load(name)
            .with_context(|| format!("loading the editor scheme `{name}`"))?;
        let mut theme = Self::from_parts(self.kind, self.resolved.clone(), scheme);
        theme.from_plugin = self.from_plugin;
        theme.scheme_name = self.scheme_name.clone();
        Ok(theme)
    }

    /// The name of the editor color scheme the theme uses by default.
    pub fn default_scheme_name(&self) -> Option<&str> {
        self.scheme_name
            .as_deref()
            .or_else(|| self.resolved.editor_scheme())
    }

    /// Whether a plugin added the theme.
    pub fn is_from_plugin(&self) -> bool {
        self.from_plugin
    }

    fn from_parts(kind: IjThemeKind, resolved: ResolvedTheme, scheme: EditorColorScheme) -> Self {
        Self {
            kind,
            from_plugin: false,
            scheme_name: None,
            tokens: IjTokens::resolve(&resolved, Some(&scheme), IjDensity::Default),
            compact_tokens: IjTokens::resolve(&resolved, Some(&scheme), IjDensity::Compact),
            resolved,
            scheme,
        }
    }

    /// Which built-in theme this is; for a plugin's theme, the built-in
    /// theme of the same brightness.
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

    /// The built-in theme of `kind`.
    pub fn get(&self, kind: IjThemeKind) -> &Arc<IjTheme> {
        self.themes
            .iter()
            .find(|theme| theme.kind() == kind && !theme.is_from_plugin())
            .expect("every IjThemeKind is loaded by IjThemes::builtin")
    }

    /// The theme with the id `id`, built-in or a plugin's.
    pub fn by_id(&self, id: &str) -> Option<&Arc<IjTheme>> {
        self.themes.iter().find(|theme| theme.id() == id)
    }

    /// Every theme: the built-in ones in [`IjThemeKind::ALL`] order, then
    /// the plugins' in the order they were added.
    pub fn iter(&self) -> impl Iterator<Item = &Arc<IjTheme>> {
        self.themes.iter()
    }
}

/// The id a theme file is first read under, to learn its name.
const PROVISIONAL_ID: &str = "intelicraft: theme being read";

/// The app-wide active theme and density.
struct ActiveState {
    themes: IjThemes,
    theme: Arc<IjTheme>,
    density: IjDensity,
    alt_colors: bool,
    smaller_indents: bool,
    /// The editor color scheme chosen in Settings, over the theme's own.
    scheme: Option<String>,
    /// The bundled schemes and the ones plugins added.
    schemes: SchemeLoader,
    /// The scheme documents plugins added, by owner, in order.
    scheme_sources: Vec<(String, String)>,
}

impl ActiveState {
    /// The theme of `kind` with the chosen scheme.
    fn compose(&self, kind: IjThemeKind) -> Arc<IjTheme> {
        self.compose_theme(self.themes.get(kind))
    }

    /// The id of the active theme's base (without the chosen scheme).
    fn base_id(&self) -> String {
        self.theme.id().to_owned()
    }

    /// `base` with the chosen scheme.
    fn compose_theme(&self, base: &Arc<IjTheme>) -> Arc<IjTheme> {
        let mut theme = match self.scheme.as_deref() {
            Some(name) if base.default_scheme_name() != Some(name) => {
                match base.with_scheme_from(&self.schemes, name) {
                    Ok(theme) => Arc::new(theme),
                    Err(error) => {
                        eprintln!("intelicraft: {error:#}");
                        base.clone()
                    }
                }
            }
            _ => base.clone(),
        };
        // Apply preferences to the active copy only, so changing themes,
        // schemes or density preserves them without altering the catalog.
        if self.alt_colors {
            let active = Arc::make_mut(&mut theme);
            active.resolved = active.resolved.clone().with_alt_colors(true);
            active.tokens =
                IjTokens::resolve(&active.resolved, Some(&active.scheme), IjDensity::Default);
            active.compact_tokens =
                IjTokens::resolve(&active.resolved, Some(&active.scheme), IjDensity::Compact);
        }
        if self.smaller_indents {
            let active = Arc::make_mut(&mut theme);
            active.tokens.shrink_tree_indents();
            active.compact_tokens.shrink_tree_indents();
        }
        theme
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
        alt_colors: false,
        smaller_indents: false,
        scheme: None,
        schemes: SchemeLoader::builtin(),
        scheme_sources: Vec::new(),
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

/// Activates the theme `id`, built-in or a plugin's. Returns `false`, and
/// changes nothing, when no theme has that id.
pub fn set_active_theme(id: &str, cx: &mut App) -> bool {
    let state = cx.global_mut::<ActiveState>();
    let Some(base) = state.themes.by_id(id).cloned() else {
        return false;
    };
    state.theme = state.compose_theme(&base);
    project(cx, Zoom::Keep);
    true
}

/// Adds an IntelliJ `.theme.json`, such as a plugin's, to the themes that
/// can be chosen, and returns its id (its name). A theme of that name added
/// before is replaced. `editorScheme` may name a scheme or, as plugin
/// themes do, a scheme file path, read relative to `dir`.
pub fn register_theme(json: &str, dir: Option<&Path>, cx: &mut App) -> Result<String> {
    let probe = ThemeLoader::builtin()
        .with_source(PROVISIONAL_ID, json)
        .load(PROVISIONAL_ID)?;
    let owner = format!("theme:{}", probe.name());
    // A scheme the theme names by file path comes with it.
    let mut scheme_from_file = None;
    if let (Some(path), Some(dir)) = (probe.editor_scheme(), dir)
        && cx.global::<ActiveState>().schemes.load(path).is_err()
    {
        let file = dir.join(path.trim_start_matches('/'));
        // Links included, the file must stay inside `dir`.
        let inside = match (file.canonicalize(), dir.canonicalize()) {
            (Ok(file), Ok(dir)) => file.starts_with(dir),
            _ => false,
        };
        if inside && let Ok(xml) = std::fs::read_to_string(&file) {
            let _ = unregister_editor_schemes(&owner, cx);
            let names = register_editor_schemes(&owner, &xml, cx)
                .with_context(|| format!("reading {}", file.display()))?;
            scheme_from_file = names.into_iter().next();
        }
    }
    let schemes = cx.global::<ActiveState>().schemes.clone();
    let loaded = IjTheme::load_json(json, &schemes).and_then(|theme| match &scheme_from_file {
        Some(name) => theme.with_scheme_from(&schemes, name).map(|mut theme| {
            theme.scheme_name = Some(name.clone());
            theme
        }),
        None => Ok(theme),
    });
    match loaded {
        Ok(theme) => Ok(insert_theme(theme, cx)),
        Err(error) => {
            let _ = unregister_editor_schemes(&owner, cx);
            Err(error)
        }
    }
}

fn insert_theme(theme: IjTheme, cx: &mut App) -> String {
    let id = theme.id().to_owned();
    let theme = Arc::new(theme);
    let state = cx.global_mut::<ActiveState>();
    state
        .themes
        .themes
        .retain(|existing| !(existing.is_from_plugin() && existing.id() == id));
    state.themes.themes.push(theme.clone());
    // Replacing the active theme shows the new version.
    if state.base_id() == id {
        state.theme = state.compose_theme(&theme);
        project(cx, Zoom::Keep);
    }
    id
}

/// Removes a theme [`register_theme`] added. When it is active, the
/// default theme takes over. Returns whether it was registered.
pub fn unregister_theme(id: &str, cx: &mut App) -> bool {
    let state = cx.global_mut::<ActiveState>();
    let before = state.themes.themes.len();
    state
        .themes
        .themes
        .retain(|theme| !(theme.is_from_plugin() && theme.id() == id));
    if state.themes.themes.len() == before {
        return false;
    }
    let active = state.base_id() == id;
    let _ = unregister_editor_schemes(&format!("theme:{id}"), cx);
    if active {
        set_active(IjThemeKind::default(), cx);
    }
    true
}

/// Adds the `<scheme>`s of an IntelliJ color scheme document (an `.icls`
/// or scheme `.xml`) to the schemes that can be chosen, under `owner` (a
/// plugin id), and returns their names.
pub fn register_editor_schemes(owner: &str, xml: &str, cx: &mut App) -> Result<Vec<String>> {
    let os = crate::value::IjOs::current();
    let names: Vec<String> = SchemeLoader::new(os)
        .with_source(xml)?
        .names()
        .map(str::to_owned)
        .collect();
    let state = cx.global_mut::<ActiveState>();
    // Check the whole chain resolves before taking the document.
    let loader = state.schemes.clone().with_source(xml)?;
    for name in &names {
        loader.load(name)?;
    }
    state
        .scheme_sources
        .push((owner.to_owned(), xml.to_owned()));
    state.schemes = loader;
    // The chosen scheme may just have arrived.
    if state
        .scheme
        .as_deref()
        .is_some_and(|chosen| names.iter().any(|name| name == chosen))
    {
        recompose(cx);
    }
    Ok(names)
}

/// Removes the schemes [`register_editor_schemes`] added for `owner`. A
/// chosen scheme among them gives way to the theme's own. Returns the
/// removed names.
pub fn unregister_editor_schemes(owner: &str, cx: &mut App) -> Vec<String> {
    let os = crate::value::IjOs::current();
    let state = cx.global_mut::<ActiveState>();
    let mut removed = Vec::new();
    state.scheme_sources.retain(|(source_owner, xml)| {
        if source_owner != owner {
            return true;
        }
        if let Ok(loader) = SchemeLoader::new(os).with_source(xml) {
            removed.extend(loader.names().map(str::to_owned));
        }
        false
    });
    if removed.is_empty() {
        return removed;
    }
    let mut loader = SchemeLoader::builtin();
    for (_, xml) in &state.scheme_sources {
        if let Ok(next) = loader.clone().with_source(xml) {
            loader = next;
        }
    }
    state.schemes = loader;
    if state
        .scheme
        .as_deref()
        .is_some_and(|chosen| removed.iter().any(|name| name == chosen))
    {
        state.scheme = None;
        recompose(cx);
    }
    removed
}

/// Composes the active theme again with the chosen scheme.
fn recompose(cx: &mut App) {
    let state = cx.global_mut::<ActiveState>();
    let id = state.base_id();
    let base = state
        .themes
        .by_id(&id)
        .cloned()
        .unwrap_or_else(|| state.themes.get(IjThemeKind::default()).clone());
    state.theme = state.compose_theme(&base);
    project(cx, Zoom::Keep);
}

/// Uses the editor color scheme `name` (bundled or a plugin's) instead of
/// the theme's own, or with `None` the theme's own again. Every window is
/// refreshed.
pub fn set_editor_scheme(name: Option<&str>, cx: &mut App) {
    let state = cx.global_mut::<ActiveState>();
    if state.scheme.as_deref() == name {
        return;
    }
    state.scheme = name.map(str::to_owned);
    recompose(cx);
}

/// The editor color schemes that can be chosen, by name: the bundled ones,
/// then the plugins'.
pub fn editor_scheme_names(cx: &App) -> Vec<String> {
    cx.global::<ActiveState>()
        .schemes
        .names()
        .map(str::to_owned)
        .collect()
}

/// Uses the theme's alternate tool window palette and smaller tree indents
/// according to the user's Appearance settings.
pub fn set_appearance_options(alt_colors: bool, smaller_indents: bool, cx: &mut App) {
    let state = cx.global_mut::<ActiveState>();
    if state.alt_colors != alt_colors || state.smaller_indents != smaller_indents {
        state.alt_colors = alt_colors;
        state.smaller_indents = smaller_indents;
        recompose(cx);
    }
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
            let names = editor_scheme_names(cx);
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

    /// The sample `theme-dusk` plugin's files.
    fn dusk(name: &str) -> String {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../plugins/theme-dusk/themes");
        std::fs::read_to_string(dir.join(name)).unwrap()
    }

    #[gpui_kit::test]
    fn plugin_themes_and_schemes_come_and_go(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            init(cx);
            let names = register_editor_schemes("theme-dusk", &dusk("Dusk.icls"), cx).unwrap();
            assert_eq!(names, ["Dusk"]);
            assert!(editor_scheme_names(cx).iter().any(|name| name == "Dusk"));

            let id = register_theme(&dusk("dusk.theme.json"), None, cx).unwrap();
            assert_eq!(id, "Dusk");
            let ids: Vec<&str> = themes(cx).iter().map(|theme| theme.id()).collect();
            assert_eq!(ids, ["Islands Dark", "Islands Light", "Dusk"]);
            let dark_background = cx.ij_theme().scheme().default_background();

            // Choosing it switches the UI and the editor to it.
            assert!(set_active_theme("Dusk", cx));
            let theme = cx.ij_theme().clone();
            assert_eq!(theme.id(), "Dusk");
            assert!(theme.is_from_plugin() && theme.is_dark());
            assert_eq!(theme.default_scheme_name(), Some("Dusk"));
            assert_eq!(theme.resolved().ancestry()[..2], ["Dusk", "Islands Dark"]);
            assert_eq!(
                theme.resolved().named_color("layer-0-bg"),
                theme.resolved().named_color("dusk-10")
            );
            let background = theme.scheme().default_background();
            assert_ne!(background, dark_background);
            assert_eq!(background, Some(crate::IjColor::from_rgb_u32(0x16131F)));
            assert_eq!(
                cx.ij_tokens().tool_window().background(),
                crate::IjColor::from_rgb_u32(0x16131F),
                "the UI tokens come from the Dusk palette"
            );

            // Its scheme can be chosen over another theme too.
            set_active(IjThemeKind::IslandsLight, cx);
            set_editor_scheme(Some("Dusk"), cx);
            assert_eq!(cx.ij_theme().scheme().default_background(), background);

            // The plugin goes: the scheme gives way to the theme's own, and
            // the default theme takes over from Dusk.
            assert!(set_active_theme("Dusk", cx));
            assert!(unregister_theme("Dusk", cx));
            assert_eq!(cx.ij_theme().id(), IjThemeKind::default().id());
            assert_eq!(unregister_editor_schemes("theme-dusk", cx), ["Dusk"]);
            assert!(!editor_scheme_names(cx).iter().any(|name| name == "Dusk"));
            assert_eq!(cx.ij_theme().scheme().default_background(), dark_background);
            assert!(!set_active_theme("Dusk", cx));
            assert!(!unregister_theme("Dusk", cx));
        });
    }

    #[gpui_kit::test]
    fn a_plugin_theme_cannot_take_a_bundled_name(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            init(cx);
            let error = register_theme(r#"{"name": "Islands Light", "dark": false}"#, None, cx)
                .unwrap_err();
            assert!(error.to_string().contains("taken"), "{error:#}");
            assert!(register_editor_schemes("bad", "<notascheme/>", cx).is_err());
        });
    }

    #[gpui_kit::test]
    fn a_theme_may_name_its_scheme_by_file(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            init(cx);
            let dir =
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/theme-dusk");
            let json = dusk("dusk.theme.json").replace(
                r#""editorScheme": "Dusk""#,
                r#""editorScheme": "/themes/Dusk.icls""#,
            );
            let id = register_theme(&json, Some(&dir), cx).unwrap();
            assert!(set_active_theme(&id, cx));
            assert_eq!(cx.ij_theme().default_scheme_name(), Some("Dusk"));
            assert_eq!(
                cx.ij_theme().scheme().default_background(),
                Some(crate::IjColor::from_rgb_u32(0x16131F))
            );
            assert!(unregister_theme(&id, cx));
            assert!(!editor_scheme_names(cx).iter().any(|name| name == "Dusk"));
        });
    }
}
