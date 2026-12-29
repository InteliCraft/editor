//! The persisted user settings and the [`EditorSettings`] global.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use gpui_kit::component::Theme;
use gpui_kit::{App, Global, SharedString, px};
use ij_theme::tokens::{EDITOR_FONT_FAMILY, EDITOR_FONT_SIZE, EDITOR_LINE_SPACING, UI_FONT_SIZE};
use ij_theme::{ActiveIjTheme as _, IjDensity, IjThemeKind};
use serde::{Deserialize, Serialize};

use crate::sections::{
    AdvancedSettings, ColorSchemeSettings, CommitSettings, DebuggerSettings, EditorGeneralSettings,
    FileColorSettings, LanguageServerSettings, NotificationSettings, ProxySettings,
};

/// Appearance & Behavior > Appearance.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct AppearanceSettings {
    /// The theme id: `"Islands Dark"`, `"Islands Light"` or the name of a
    /// plugin's theme.
    pub theme: String,
    /// "Use compact mode": the compact UI density.
    pub compact: bool,
    /// The IDE zoom as the UI font size; 13 is 100%.
    pub ui_font_size: f32,
    /// Workspace and component options applied to every window.
    #[serde(flatten)]
    pub options: ij_ui::AppearanceOptions,
}

impl Default for AppearanceSettings {
    fn default() -> Self {
        Self {
            theme: IjThemeKind::default().id().to_owned(),
            compact: false,
            ui_font_size: UI_FONT_SIZE as f32,
            options: Default::default(),
        }
    }
}

impl AppearanceSettings {
    /// The theme the id names, or the default theme.
    pub fn theme_kind(&self) -> IjThemeKind {
        IjThemeKind::ALL
            .into_iter()
            .find(|kind| kind.id() == self.theme)
            .unwrap_or_default()
    }
}

/// Editor > Font.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct EditorFontSettings {
    /// The font family.
    pub font_family: String,
    /// The font size in points.
    pub font_size: f32,
    /// The line height as a multiple of the font size.
    pub line_height: f32,
}

impl Default for EditorFontSettings {
    fn default() -> Self {
        Self {
            font_family: EDITOR_FONT_FAMILY.to_owned(),
            font_size: EDITOR_FONT_SIZE as f32,
            line_height: EDITOR_LINE_SPACING,
        }
    }
}

/// Tools > Actions on Save (`ActionsOnSaveConfigurable`): what a save
/// does to the file first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct ActionsOnSaveSettings {
    /// "Reformat code".
    pub reformat_code: bool,
    /// "Optimize imports".
    pub optimize_imports: bool,
}

impl Global for ActionsOnSaveSettings {}

impl ActionsOnSaveSettings {
    /// The settings in effect, the defaults before [`crate::init`].
    pub fn get(cx: &App) -> Self {
        cx.try_global::<Self>().copied().unwrap_or_default()
    }
}

/// Everything in `settings.toml`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct UserSettings {
    /// `[appearance]`.
    pub appearance: AppearanceSettings,
    /// `[editor]`.
    pub editor: EditorFontSettings,
    /// `[actions_on_save]`.
    pub actions_on_save: ActionsOnSaveSettings,
    /// `[editor_general]`.
    pub editor_general: EditorGeneralSettings,
    /// `[color_scheme]`.
    pub color_scheme: ColorSchemeSettings,
    /// `[commit]`.
    pub commit: CommitSettings,
    /// `[debugger]`.
    pub debugger: DebuggerSettings,
    /// `[notifications]`.
    pub notifications: NotificationSettings,
    /// `[file_colors]`.
    pub file_colors: FileColorSettings,
    /// `[language_servers]`.
    pub language_servers: LanguageServerSettings,
    /// `[proxy]`.
    pub proxy: ProxySettings,
    /// `[advanced]`.
    pub advanced: AdvancedSettings,
}

impl UserSettings {
    /// Parses `settings.toml` text. Unknown keys are ignored and missing
    /// ones take their defaults.
    pub fn parse(text: &str) -> Result<Self> {
        Ok(toml::from_str(text)?)
    }

    /// The settings the application runs with now.
    pub fn current(cx: &App) -> Self {
        Self {
            appearance: AppearanceSettings {
                theme: cx.ij_theme().kind().id().to_owned(),
                compact: cx.ij_density().is_compact(),
                ui_font_size: f32::from(Theme::global(cx).font_size),
                options: ij_ui::AppearanceOptions::get(cx),
            },
            editor: cx
                .try_global::<EditorSettings>()
                .map(|editor| EditorFontSettings {
                    font_family: editor.font_family.to_string(),
                    font_size: editor.font_size,
                    line_height: editor.line_height,
                })
                .unwrap_or_default(),
            actions_on_save: ActionsOnSaveSettings::get(cx),
            ..Self::default()
        }
    }

    /// The TOML text. The proxy password is left out unless "Remember"
    /// is on.
    pub fn to_toml(&self) -> String {
        if !self.proxy.remember_password && !self.proxy.password.is_empty() {
            let mut saved = self.clone();
            saved.proxy.password.clear();
            return toml::to_string_pretty(&saved).unwrap_or_default();
        }
        toml::to_string_pretty(self).unwrap_or_default()
    }
}

/// The editor font settings, a GPUI global the editor reads.
///
/// Observe changes with `cx.observe_global::<EditorSettings>(...)`: the
/// global is replaced whenever the user applies a change.
#[derive(Clone, Debug, PartialEq)]
pub struct EditorSettings {
    font_family: SharedString,
    font_size: f32,
    line_height: f32,
}

impl Global for EditorSettings {}

impl Default for EditorSettings {
    fn default() -> Self {
        Self::from(&EditorFontSettings::default())
    }
}

impl From<&EditorFontSettings> for EditorSettings {
    fn from(settings: &EditorFontSettings) -> Self {
        Self {
            font_family: settings.font_family.clone().into(),
            font_size: settings.font_size,
            line_height: settings.line_height,
        }
    }
}

impl EditorSettings {
    /// The global, or the defaults when [`crate::init`] did not run.
    pub fn get(cx: &App) -> Self {
        cx.try_global::<Self>().cloned().unwrap_or_default()
    }

    /// The editor font family, `"JetBrains Mono"` by default.
    pub fn font_family(&self) -> &SharedString {
        &self.font_family
    }

    /// The editor font size in points, 13 by default.
    pub fn font_size(&self) -> f32 {
        self.font_size
    }

    /// The line height as a multiple of the font size, 1.2 by default.
    pub fn line_height(&self) -> f32 {
        self.line_height
    }
}

/// The settings in effect and where they are saved, a GPUI global.
pub struct SettingsStore {
    path: Option<PathBuf>,
    settings: UserSettings,
}

impl Global for SettingsStore {}

impl SettingsStore {
    /// `<config dir>/intelicraft/settings.toml`.
    pub fn default_path() -> Option<PathBuf> {
        dirs::config_dir().map(|dir| dir.join("intelicraft").join("settings.toml"))
    }

    /// Reads `path`; a missing or unreadable file gives the defaults.
    pub fn load(path: Option<PathBuf>) -> Self {
        let settings = Self::read(path.as_deref()).unwrap_or_default();
        Self { path, settings }
    }

    /// Reads `path`, or adopts the application's current theme, density and
    /// zoom when there is no settings file yet.
    pub fn load_or_current(path: Option<PathBuf>, cx: &App) -> Self {
        let settings = Self::read(path.as_deref()).unwrap_or_else(|| UserSettings::current(cx));
        Self { path, settings }
    }

    fn read(path: Option<&Path>) -> Option<UserSettings> {
        path.and_then(|path| std::fs::read_to_string(path).ok())
            .and_then(|text| match UserSettings::parse(&text) {
                Ok(settings) => Some(settings),
                Err(error) => {
                    eprintln!("intelicraft: ignoring invalid settings: {error:#}");
                    None
                }
            })
    }

    /// The global. Panics if [`crate::init`] did not run.
    pub fn global(cx: &App) -> &Self {
        cx.global::<Self>()
    }

    /// The settings in effect.
    pub fn settings(&self) -> &UserSettings {
        &self.settings
    }

    /// Where the settings are saved, if anywhere.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Writes the settings to [`Self::path`].
    pub fn save(&self) -> Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        std::fs::write(path, self.settings.to_toml())
            .with_context(|| format!("writing {}", path.display()))
    }
}

/// Makes `settings` the settings in effect: applies the theme, density,
/// zoom and editor font, and saves them.
pub fn apply_settings(settings: UserSettings, cx: &mut App) -> Result<()> {
    apply_to_app(&settings, cx);
    if !cx.has_global::<SettingsStore>() {
        cx.set_global(SettingsStore::load(None));
    }
    cx.global_mut::<SettingsStore>().settings = settings;
    cx.global::<SettingsStore>().save()
}

/// Applies `settings` to the running application without saving.
pub(crate) fn apply_to_app(settings: &UserSettings, cx: &mut App) {
    let appearance = &settings.appearance;
    if cx.try_global::<ij_ui::AppearanceOptions>() != Some(&appearance.options) {
        cx.set_global(appearance.options);
    }
    ij_theme::set_appearance_options(
        appearance
            .options
            .enabled(ij_ui::AppearanceOption::ToolWindowBackground),
        appearance
            .options
            .enabled(ij_ui::AppearanceOption::SmallerIndents),
        cx,
    );
    // A plugin's theme applies once the plugin has added it; until then,
    // and after it is gone, the built-in theme the id names (the default).
    if cx.ij_theme().id() != appearance.theme && !ij_theme::set_active_theme(&appearance.theme, cx)
    {
        let kind = appearance.theme_kind();
        if cx.ij_theme().id() != kind.id() {
            ij_theme::set_active(kind, cx);
        }
    }
    let density = if appearance.compact {
        IjDensity::Compact
    } else {
        IjDensity::Default
    };
    if cx.ij_density() != density {
        ij_theme::set_density(density, cx);
    }
    let size = px(appearance
        .ui_font_size
        .clamp(MIN_UI_FONT_SIZE, MAX_UI_FONT_SIZE));
    if Theme::global(cx).font_size != size {
        // The base font size is the application zoom (`ij_theme::scale`).
        Theme::update(cx, |theme| theme.font_size = size);
    }
    let editor = EditorSettings::from(&settings.editor);
    if cx.try_global::<EditorSettings>() != Some(&editor) {
        cx.set_global(editor);
    }
    if cx.try_global::<ActionsOnSaveSettings>() != Some(&settings.actions_on_save) {
        cx.set_global(settings.actions_on_save);
    }
    let scheme = Some(settings.color_scheme.scheme.as_str()).filter(|name| !name.is_empty());
    ij_theme::set_editor_scheme(scheme, cx);
    crate::proxy::install(&settings.proxy);
    cx.refresh_windows();
}

/// The zoom range IntelliJ offers, 50% to 300% of 13.
const MIN_UI_FONT_SIZE: f32 = UI_FONT_SIZE as f32 * 0.5;
const MAX_UI_FONT_SIZE: f32 = UI_FONT_SIZE as f32 * 3.0;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_through_toml() {
        let mut settings = UserSettings::default();
        settings.appearance.theme = "Islands Light".into();
        settings.appearance.compact = true;
        settings.appearance.ui_font_size = 16.25;
        settings.actions_on_save.reformat_code = true;
        settings.editor.font_size = 15.0;
        settings.editor.line_height = 1.4;
        let text = settings.to_toml();
        assert!(text.contains("[appearance]"));
        assert_eq!(UserSettings::parse(&text).unwrap(), settings);
    }

    #[test]
    fn missing_keys_take_defaults() {
        let settings = UserSettings::parse("[appearance]\ncompact = true\n").unwrap();
        assert!(settings.appearance.compact);
        assert_eq!(settings.appearance.theme, "Islands Dark");
        assert_eq!(settings.editor, EditorFontSettings::default());
        assert_eq!(
            AppearanceSettings {
                theme: "nope".into(),
                ..Default::default()
            }
            .theme_kind(),
            IjThemeKind::IslandsDark
        );
    }

    #[test]
    fn store_saves_and_loads() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join("settings.toml");
        let mut store = SettingsStore::load(Some(path.clone()));
        assert_eq!(store.settings(), &UserSettings::default());
        store.settings.editor.font_family = "Fira Code".into();
        store.save().unwrap();
        let loaded = SettingsStore::load(Some(path));
        assert_eq!(loaded.settings().editor.font_family, "Fira Code");
    }
}
