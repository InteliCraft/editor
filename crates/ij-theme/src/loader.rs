//! Loads IntelliJ `*.theme.json` files the way the IDE does.
//!
//! The semantics mirror the pinned upstream sources (paths relative to the
//! `intellij-community` repository):
//!
//! - `platform/platform-impl/src/com/intellij/ide/ui/UIThemeBean.kt`:
//!   `readTheme` (top-level fields), `readFlatMapFromJson` (nested `ui`
//!   objects flatten to dotted keys, `os.*` keys select per-OS values, a `UI`
//!   segment joins without a dot), `importFromParentTheme` (parent entries the
//!   child does not define come first, then the child's entries).
//! - `.../ide/ui/ColorMap.kt`: `initializeNamedColors` (named colors may refer
//!   to other named colors through chains of any length).
//! - `.../ide/ui/uiThemeParser.kt`: `parseStringValue` / `parseUiThemeValue`
//!   (value typing is driven by the key suffix).
//! - `.../ide/ui/UITheme.kt`: `applyTheme` (entries are applied in map order;
//!   a `*.tail` key overwrites every key already present that ends with
//!   `.tail` and is remembered as a pattern).
//! - `platform/util/ui/src/com/intellij/ui/JBColor.java`: `findPatternMatch`
//!   (a color key that is not defined falls back to a `*` pattern).
//! - `.../ide/ui/laf/LafManagerImpl.kt`: `applyDensityOnUpdateUi` (compact
//!   density copies every `X.compact` over `X`) and `applyAltColors` (the
//!   "different tool window background" setting copies every `alt.X` over
//!   `X`).
//!
//! What is deliberately not modeled: Swing look-and-feel defaults that come
//! from Java code rather than JSON. A key that no theme file defines is simply
//! absent here; [`crate::tokens`] supplies the upstream Java default for the
//! keys the shell needs and cites where each one comes from.

use std::collections::HashMap;

use anyhow::{Context as _, Result, anyhow, bail};
use serde_json::Value;

use crate::jsonc::strip_comments;
use crate::value::{IjBorder, IjColor, IjDensity, IjInsets, IjOs, IjSize, IjValue};

/// Theme id of the dark theme every dark theme without `parentTheme` inherits
/// from (`UiThemeProviderListManager.DEFAULT_DARK_PARENT_THEME`).
const DEFAULT_DARK_PARENT: &str = "Darcula";
/// `UiThemeProviderListManager.DEFAULT_LIGHT_PARENT_THEME`.
const DEFAULT_LIGHT_PARENT: &str = "IntelliJ";

/// Built-in theme sources: `(id, json)`.
///
/// The ids are the `<themeProvider id=…>` values in upstream
/// `platform/platform-impl/resources/intellij.platform.ide.impl.xml`; theme
/// files never carry their own id.
const BUILTIN_SOURCES: &[(&str, &str)] = &[
    (
        "Darcula",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/ij/themes/darcula.theme.json"
        )),
    ),
    (
        "IntelliJ",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/ij/themes/intellijlaf.theme.json"
        )),
    ),
    (
        "ExperimentalLight",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/ij/themes/expUI/expUI_light.theme.json"
        )),
    ),
    (
        "ExperimentalLightWithLightHeader",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/ij/themes/expUI/expUI_light_with_light_header.theme.json"
        )),
    ),
    (
        "ExperimentalDark",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/ij/themes/expUI/expUI_dark.theme.json"
        )),
    ),
    (
        "Islands Dark",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/ij/themes/islands/ManyIslandsDark.theme.json"
        )),
    ),
    (
        "Islands Light",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/ij/themes/islands/ManyIslandsLight.theme.json"
        )),
    ),
];

/// An insertion-ordered string map. Replacing a key keeps its position, as
/// `java.util.LinkedHashMap` does.
#[derive(Clone, Debug)]
struct OrderedMap<V> {
    entries: Vec<(String, V)>,
    ix_by_key: HashMap<String, usize>,
}

impl<V> Default for OrderedMap<V> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            ix_by_key: HashMap::new(),
        }
    }
}

impl<V> OrderedMap<V> {
    fn get(&self, key: &str) -> Option<&V> {
        self.ix_by_key.get(key).map(|ix| &self.entries[*ix].1)
    }

    fn contains_key(&self, key: &str) -> bool {
        self.ix_by_key.contains_key(key)
    }

    fn insert(&mut self, key: String, value: V) {
        match self.ix_by_key.get(&key) {
            Some(ix) => self.entries[*ix].1 = value,
            None => {
                self.ix_by_key.insert(key.clone(), self.entries.len());
                self.entries.push((key, value));
            }
        }
    }

    fn iter(&self) -> impl Iterator<Item = (&str, &V)> {
        self.entries
            .iter()
            .map(|(key, value)| (key.as_str(), value))
    }

    fn len(&self) -> usize {
        self.entries.len()
    }
}

impl<V: Clone> OrderedMap<V> {
    /// `importMapFromParentTheme`: parent entries the child does not define,
    /// in parent order, followed by every child entry in child order.
    fn import_from_parent(&mut self, parent: &Self) {
        let mut merged = Self::default();
        for (key, value) in parent.iter() {
            if !self.contains_key(key) {
                merged.insert(key.to_owned(), value.clone());
            }
        }
        for (key, value) in std::mem::take(&mut self.entries) {
            merged.insert(key, value);
        }
        *self = merged;
    }
}

/// A named color before resolution (`ColorValue` upstream).
#[derive(Clone, Debug)]
enum RawColor {
    Literal(IjColor),
    Named(String),
}

/// One theme file after reading and, once [`RawTheme::import_from_parent`]
/// ran, after merging with its ancestors (`UIThemeBean` upstream).
#[derive(Clone, Debug, Default)]
struct RawTheme {
    name: Option<String>,
    parent: Option<String>,
    editor_scheme: Option<String>,
    dark: bool,
    ui: OrderedMap<IjValue>,
    colors: OrderedMap<RawColor>,
    icon_palette: OrderedMap<RawColor>,
    icons: OrderedMap<String>,
    icon_colors_on_selection: OrderedMap<RawColor>,
    has_icon_palette: bool,
}

impl RawTheme {
    fn read(source: &str, os: IjOs) -> Result<Self> {
        let root: Value =
            serde_json::from_str(&strip_comments(source)).context("theme is not valid JSON")?;
        let Value::Object(root) = root else {
            bail!("theme root is not a JSON object");
        };

        let mut theme = Self::default();
        for (key, value) in &root {
            match (key.as_str(), value) {
                ("name", Value::String(text)) => theme.name = Some(text.clone()),
                ("parentTheme", Value::String(text)) => theme.parent = Some(text.clone()),
                ("editorScheme", Value::String(text)) => theme.editor_scheme = Some(text.clone()),
                ("dark", Value::Bool(dark)) => theme.dark = *dark,
                ("colors", Value::Object(colors)) => theme.colors = read_color_map(colors),
                ("iconColorsOnSelection", Value::Object(colors)) => {
                    theme.icon_colors_on_selection = read_color_map(colors);
                }
                ("ui", Value::Object(ui)) => {
                    let mut flat = FlatUi::new(os);
                    flat.read_object(ui, &mut Vec::new());
                    theme.ui = flat.finish();
                }
                ("icons", Value::Object(icons)) => {
                    for (icon_key, icon_value) in icons {
                        match (icon_key.as_str(), icon_value) {
                            ("ColorPalette", Value::Object(palette)) => {
                                theme.has_icon_palette = true;
                                theme.icon_palette = read_color_map(palette);
                            }
                            (_, Value::String(path)) => {
                                theme.icons.insert(icon_key.clone(), path.clone());
                            }
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }

        // `putDefaultsIfAbsent` in UIThemeBean.kt, applied to every theme file
        // when the New UI is on (it always is here).
        if !theme.ui.contains_key("EditorTabs.underlineArc") {
            theme
                .ui
                .insert("EditorTabs.underlineArc".into(), IjValue::Int(4));
        }
        for (key, hex) in [
            ("ToolWindow.Button.selectedBackground", 0x3573F0),
            ("ToolWindow.Button.selectedForeground", 0xFFFFFF),
        ] {
            if !theme.ui.contains_key(key) {
                theme
                    .ui
                    .insert(key.into(), IjValue::Color(IjColor::from_rgb_u32(hex)));
            }
        }
        Ok(theme)
    }

    /// `importFromParentTheme` in UIThemeBean.kt.
    fn import_from_parent(&mut self, parent: &Self) {
        self.ui.import_from_parent(&parent.ui);
        self.colors.import_from_parent(&parent.colors);
        self.icon_colors_on_selection
            .import_from_parent(&parent.icon_colors_on_selection);
        self.icons.import_from_parent(&parent.icons);
        // `importIconsFromParentTheme`: the whole `icons` map merges by key,
        // so a child `ColorPalette` replaces the parent's, and then the two
        // palettes are united when both exist.
        if self.has_icon_palette {
            if parent.has_icon_palette {
                let mut united = parent.icon_palette.clone();
                for (key, value) in self.icon_palette.iter() {
                    united.insert(key.to_owned(), value.clone());
                }
                self.icon_palette = united;
            }
        } else if parent.has_icon_palette {
            self.icon_palette = parent.icon_palette.clone();
            self.has_icon_palette = true;
        }
    }
}

/// `readColorMapFromJson` in ColorMap.kt.
fn read_color_map(object: &serde_json::Map<String, Value>) -> OrderedMap<RawColor> {
    let mut map = OrderedMap::default();
    for (key, value) in object {
        let Value::String(text) = value else {
            continue;
        };
        let literal = if is_color_like(text) {
            IjColor::parse_hex(text)
        } else {
            None
        };
        map.insert(
            key.clone(),
            match literal {
                Some(color) => RawColor::Literal(color),
                None => RawColor::Named(text.clone()),
            },
        );
    }
    map
}

/// `isColorLike` in uiThemeParser.kt.
fn is_color_like(text: &str) -> bool {
    text.len() <= 9 && text.starts_with('#')
}

/// `readFlatMapFromJson` in UIThemeBean.kt.
struct FlatUi {
    os: IjOs,
    map: OrderedMap<IjValue>,
}

impl FlatUi {
    fn new(os: IjOs) -> Self {
        Self {
            os,
            map: OrderedMap::default(),
        }
    }

    fn finish(self) -> OrderedMap<IjValue> {
        self.map
    }

    fn read_object<'a>(
        &mut self,
        object: &'a serde_json::Map<String, Value>,
        prefix: &mut Vec<&'a str>,
    ) {
        for (key, value) in object {
            match value {
                Value::Object(child) => {
                    prefix.push(key);
                    self.read_object(child, prefix);
                    prefix.pop();
                }
                Value::Array(items) => {
                    // Upstream stores each string item under the same key, so
                    // the last one wins.
                    let composite = join_path(prefix, Some(key));
                    for item in items {
                        if let Value::String(text) = item {
                            self.map
                                .insert(composite.clone(), IjValue::Text(text.clone()));
                        }
                    }
                }
                Value::Null => {}
                scalar => self.put_entry(prefix, key, scalar),
            }
        }
    }

    /// `putEntry` in UIThemeBean.kt.
    fn put_entry(&mut self, prefix: &[&str], key: &str, scalar: &Value) {
        let is_os_key = matches!(key, "os.linux" | "os.mac" | "os.windows");
        if key == "os.default" {
            let composite = join_path(prefix, None);
            // `putIfAbsent`: a value for the current OS read earlier wins.
            if !self.map.contains_key(&composite)
                && let Some(value) = read_scalar(&composite, scalar)
            {
                self.map.insert(composite, value);
            }
            return;
        }
        let composite = if is_os_key {
            if key != self.os.theme_key() {
                return;
            }
            join_path(prefix, None)
        } else {
            join_path(prefix, Some(key))
        };
        if let Some(value) = read_scalar(&composite, scalar) {
            self.map.insert(composite, value);
        }
    }
}

/// Joins path segments with dots, except that a `UI` segment after the first
/// attaches without one (`Button` + `UI` is `ButtonUI`).
fn join_path(prefix: &[&str], key: Option<&str>) -> String {
    let mut path = String::new();
    for (ix, segment) in prefix.iter().copied().chain(key).enumerate() {
        if ix > 0 && segment != "UI" {
            path.push('.');
        }
        path.push_str(segment);
    }
    path
}

fn read_scalar(key: &str, scalar: &Value) -> Option<IjValue> {
    match scalar {
        Value::String(text) => parse_string_value(key, text),
        Value::Bool(value) => Some(IjValue::Bool(*value)),
        Value::Number(number) => match number.as_i64() {
            Some(int) => i32::try_from(int).ok().map(IjValue::Int),
            None => number.as_f64().map(|float| IjValue::Float(float as f32)),
        },
        _ => None,
    }
}

fn base_key(key: &str) -> &str {
    key.strip_suffix(".compact").unwrap_or(key)
}

fn is_border_key(base_key: &str) -> bool {
    base_key.ends_with("Border") || base_key.ends_with("border")
}

/// `parseStringValue` in uiThemeParser.kt. Returns `None` where upstream
/// logs a warning and stores `null`.
fn parse_string_value(key: &str, text: &str) -> Option<IjValue> {
    let base_key = base_key(key);
    if base_key.ends_with("Insets")
        || base_key.ends_with(".insets")
        || base_key.ends_with("padding")
    {
        IjInsets::parse(text).map(IjValue::Insets)
    } else if base_key.ends_with("Size") || base_key.ends_with(".size") {
        IjSize::parse(text).map(IjValue::Size)
    } else if is_border_key(base_key) {
        // A single value is a border class name or a color; it is decided
        // when the theme is applied.
        if text.contains(',') {
            IjBorder::parse(text).map(IjValue::Border)
        } else {
            Some(IjValue::Text(text.to_owned()))
        }
    } else if is_color_like(text) {
        Some(match IjColor::parse_hex(text) {
            Some(color) => IjValue::Color(color),
            None => IjValue::Text(text.to_owned()),
        })
    } else {
        Some(IjValue::Text(text.to_owned()))
    }
}

/// The part of `parseUiThemeValue` in uiThemeParser.kt that runs when the
/// theme is applied, after the named color lookup failed.
fn parse_applied_text(key: &str, text: &str) -> IjValue {
    let base_key = base_key(key);
    let keep = || IjValue::Text(text.to_owned());
    let number = || {
        if text.contains('.') {
            text.parse::<f32>().ok().map(IjValue::Float)
        } else {
            text.parse::<i32>().ok().map(IjValue::Int)
        }
    };
    if text.ends_with(".png") || text.ends_with(".svg") {
        keep()
    } else if is_border_key(base_key) {
        // `parseBorderColorOrBorderClass`: a color becomes a 1px line border.
        match IjColor::parse_hex(text) {
            Some(color) => IjValue::Border(IjBorder::new(IjInsets::uniform(1), Some(color))),
            None => keep(),
        }
    } else if base_key.ends_with("Width") || base_key.ends_with("Height") {
        number().unwrap_or_else(keep)
    } else if text.starts_with("AllIcons.") || base_key.ends_with("UI") {
        keep()
    } else if let Some(number) = number() {
        number
    } else if text.len() <= 8
        && let Some(color) = IjColor::parse_hex(text)
    {
        IjValue::Color(color)
    } else {
        keep()
    }
}

/// Where a named color reference failed to resolve.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum UnresolvedSite {
    /// An entry of the theme's `colors` object.
    NamedColor,
    /// An entry of `icons.ColorPalette`.
    IconPalette,
    /// An entry of `iconColorsOnSelection`.
    IconColorOnSelection,
    /// A `ui` key that expects a color.
    Ui,
}

/// A color reference that names no color of the theme.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnresolvedColor {
    site: UnresolvedSite,
    key: String,
    reference: String,
}

impl UnresolvedColor {
    /// Where the reference was found.
    pub fn site(&self) -> &UnresolvedSite {
        &self.site
    }

    /// The key whose value did not resolve.
    pub fn key(&self) -> &str {
        &self.key
    }

    /// The name that was looked up.
    pub fn reference(&self) -> &str {
        &self.reference
    }
}

/// `initializeNamedColors` in ColorMap.kt. An unresolvable name maps to
/// transparent, as upstream, and is reported.
fn resolve_named_colors(
    raw: &OrderedMap<RawColor>,
    unresolved: &mut Vec<UnresolvedColor>,
) -> HashMap<String, IjColor> {
    let mut resolved = HashMap::with_capacity(raw.len());
    for (key, value) in raw.iter() {
        let color = match value {
            RawColor::Literal(color) => *color,
            RawColor::Named(name) => resolve_chain(name, raw).unwrap_or_else(|| {
                unresolved.push(UnresolvedColor {
                    site: UnresolvedSite::NamedColor,
                    key: key.to_owned(),
                    reference: name.clone(),
                });
                IjColor::TRANSPARENT
            }),
        };
        resolved.insert(key.to_owned(), color);
    }
    resolved
}

/// Follows a chain of named references. `None` when the chain is broken or
/// cyclic (`resolveColorByChain` upstream).
fn resolve_chain(name: &str, raw: &OrderedMap<RawColor>) -> Option<IjColor> {
    let mut current = name;
    for _ in 0..=raw.len() {
        match raw.get(current)? {
            RawColor::Literal(color) => return Some(*color),
            RawColor::Named(next) => current = next,
        }
    }
    None
}

/// Resolves a palette whose values are literals or names of the theme's
/// named colors (`icons.ColorPalette`, `iconColorsOnSelection`).
fn resolve_palette(
    raw: &OrderedMap<RawColor>,
    named_colors: &HashMap<String, IjColor>,
    site: UnresolvedSite,
    unresolved: &mut Vec<UnresolvedColor>,
) -> Vec<(String, IjColor)> {
    let mut palette = Vec::with_capacity(raw.len());
    for (key, value) in raw.iter() {
        let color = match value {
            RawColor::Literal(color) => Some(*color),
            // Upstream also accepts a hex literal without `#` here
            // (`parseColorOrNull` on the raw value is the fallback).
            RawColor::Named(name) => named_colors
                .get(name)
                .copied()
                .or_else(|| IjColor::parse_hex(name)),
        };
        match color {
            Some(color) => palette.push((key.to_owned(), color)),
            None => {
                if let RawColor::Named(name) = value {
                    unresolved.push(UnresolvedColor {
                        site: site.clone(),
                        key: key.to_owned(),
                        reference: name.clone(),
                    });
                }
            }
        }
    }
    palette
}

/// Whether a `ui` key that still holds text after the theme was applied was
/// meant to be a color. Upstream has no such notion (the text simply stays in
/// `UIDefaults` and `UIManager.getColor` returns null), so this is a
/// conservative check used only for diagnostics: the last key segment must
/// read as a color name and the text must look like a named color rather than
/// a class name or a path.
fn expects_color(key: &str, text: &str) -> bool {
    let segment = base_key(key).rsplit('.').next().unwrap_or(key);
    let lower = segment.to_ascii_lowercase();
    let color_key = ["color", "background", "foreground"]
        .iter()
        .any(|suffix| lower.ends_with(suffix));
    color_key && !text.contains(['.', '/', ',', ' '])
}

/// Loads themes by id, resolving `parentTheme` chains across its sources.
///
/// Sources are kept as text and parsed on [`ThemeLoader::load`], because
/// `os.*` values are selected while reading.
#[derive(Clone, Debug)]
pub struct ThemeLoader {
    os: IjOs,
    sources: Vec<(String, String)>,
}

impl ThemeLoader {
    /// A loader holding the themes embedded in this crate, reading the values
    /// of the current operating system.
    pub fn builtin() -> Self {
        Self::builtin_for(IjOs::current())
    }

    /// A loader holding the embedded themes, reading the `os.*` values of
    /// `os`.
    pub fn builtin_for(os: IjOs) -> Self {
        Self {
            os,
            sources: BUILTIN_SOURCES
                .iter()
                .map(|(id, json)| ((*id).to_owned(), (*json).to_owned()))
                .collect(),
        }
    }

    /// An empty loader for `os`.
    pub fn new(os: IjOs) -> Self {
        Self {
            os,
            sources: Vec::new(),
        }
    }

    /// Adds a theme file under `id`, replacing a source with the same id.
    pub fn with_source(mut self, id: impl Into<String>, json: impl Into<String>) -> Self {
        let id = id.into();
        self.sources.retain(|(existing, _)| *existing != id);
        self.sources.push((id, json.into()));
        self
    }

    /// The ids this loader can load, in registration order.
    pub fn ids(&self) -> impl Iterator<Item = &str> {
        self.sources.iter().map(|(id, _)| id.as_str())
    }

    /// Loads the theme `id` merged over its whole parent chain.
    pub fn load(&self, id: &str) -> Result<ResolvedTheme> {
        let mut ancestry = Vec::new();
        let raw = self.load_raw(id, &mut ancestry)?;
        Ok(ResolvedTheme::apply(id, raw, ancestry))
    }

    fn load_raw(&self, id: &str, ancestry: &mut Vec<String>) -> Result<RawTheme> {
        if ancestry.iter().any(|seen| seen == id) {
            bail!("theme `{id}` is its own ancestor");
        }
        ancestry.push(id.to_owned());
        let source = self
            .sources
            .iter()
            .find(|(source_id, _)| source_id == id)
            .map(|(_, json)| json.as_str())
            .ok_or_else(|| anyhow!("no theme with id `{id}`"))?;
        let mut theme =
            RawTheme::read(source, self.os).with_context(|| format!("reading theme `{id}`"))?;

        // `UiThemeProviderListManager`: Darcula has no parent, IntelliJ always
        // sits on Darcula, and a theme without `parentTheme` gets the default
        // parent for its brightness.
        let parent_id = match id {
            DEFAULT_DARK_PARENT => None,
            DEFAULT_LIGHT_PARENT => Some(DEFAULT_DARK_PARENT.to_owned()),
            _ => Some(theme.parent.clone().unwrap_or_else(|| {
                if theme.dark {
                    DEFAULT_DARK_PARENT.to_owned()
                } else {
                    DEFAULT_LIGHT_PARENT.to_owned()
                }
            })),
        };
        if let Some(parent_id) = parent_id {
            let parent = self
                .load_raw(&parent_id, ancestry)
                .with_context(|| format!("loading the parent of theme `{id}`"))?;
            theme.import_from_parent(&parent);
        }
        Ok(theme)
    }
}

/// A theme merged over its parents with every value typed and every named
/// color resolved: the equivalent of Swing's `UIDefaults` after
/// `UITheme.applyTheme`, restricted to what the theme files define.
#[derive(Clone, Debug)]
pub struct ResolvedTheme {
    id: String,
    name: String,
    dark: bool,
    editor_scheme: Option<String>,
    ancestry: Vec<String>,
    alt_colors: bool,
    named_colors: HashMap<String, IjColor>,
    icon_palette: Vec<(String, IjColor)>,
    icon_colors_on_selection: Vec<(String, IjColor)>,
    icons: Vec<(String, String)>,
    values: HashMap<String, IjValue>,
    /// `*` patterns: key tail without the leading `*.`, and its color.
    patterns: Vec<(String, IjColor)>,
    unresolved: Vec<UnresolvedColor>,
}

impl ResolvedTheme {
    fn apply(id: &str, raw: RawTheme, ancestry: Vec<String>) -> Self {
        let mut unresolved = Vec::new();
        let named_colors = resolve_named_colors(&raw.colors, &mut unresolved);
        let icon_palette = resolve_palette(
            &raw.icon_palette,
            &named_colors,
            UnresolvedSite::IconPalette,
            &mut unresolved,
        );
        let icon_colors_on_selection = resolve_palette(
            &raw.icon_colors_on_selection,
            &named_colors,
            UnresolvedSite::IconColorOnSelection,
            &mut unresolved,
        );

        // `UITheme.applyTheme`, in map order.
        let mut values: HashMap<String, IjValue> = HashMap::with_capacity(raw.ui.len());
        let mut patterns: Vec<(String, IjColor)> = Vec::new();
        for (key, value) in raw.ui.iter() {
            let value = match value {
                IjValue::Text(text) => match named_colors.get(text) {
                    Some(color) => IjValue::Color(*color),
                    None => parse_applied_text(key, text),
                },
                other => other.clone(),
            };
            match key.strip_prefix("*.") {
                Some(tail) => {
                    if let IjValue::Color(color) = value {
                        patterns.retain(|(existing, _)| existing != tail);
                        patterns.push((tail.to_owned(), color));
                    }
                    let dotted_tail = &key[1..];
                    for (existing_key, existing_value) in values.iter_mut() {
                        if existing_key.ends_with(dotted_tail) {
                            *existing_value = value.clone();
                        }
                    }
                }
                None => {
                    values.insert(key.to_owned(), value);
                }
            }
        }
        // Reported only now: a dangling reference that a later wildcard
        // overwrote is no longer in effect. (Darcula has a few such keys,
        // naming colors that only the light IntelliJ theme defines.)
        let mut dangling: Vec<UnresolvedColor> = values
            .iter()
            .filter_map(|(key, value)| match value {
                IjValue::Text(text) if expects_color(key, text) => Some(UnresolvedColor {
                    site: UnresolvedSite::Ui,
                    key: key.clone(),
                    reference: text.clone(),
                }),
                _ => None,
            })
            .collect();
        dangling.sort_by(|a, b| a.key.cmp(&b.key));
        unresolved.extend(dangling);

        // Longest tail first, so pattern matching is deterministic where the
        // upstream `HashMap` iteration order is not.
        patterns.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(&b.0)));

        Self {
            id: id.to_owned(),
            name: raw.name.unwrap_or_else(|| id.to_owned()),
            dark: raw.dark,
            editor_scheme: raw.editor_scheme,
            ancestry,
            alt_colors: false,
            named_colors,
            icon_palette,
            icon_colors_on_selection,
            icons: raw
                .icons
                .iter()
                .map(|(key, path)| (key.to_owned(), path.to_owned()))
                .collect(),
            values,
            patterns,
            unresolved,
        }
    }

    /// The theme id, as registered upstream in `<themeProvider id=…>`.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The display name from the theme file.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Whether the theme is dark.
    pub fn is_dark(&self) -> bool {
        self.dark
    }

    /// The name of the editor color scheme the theme asks for.
    pub fn editor_scheme(&self) -> Option<&str> {
        self.editor_scheme.as_deref()
    }

    /// The theme id followed by its parents, nearest first.
    pub fn ancestry(&self) -> &[String] {
        &self.ancestry
    }

    /// Whether `alt.<key>` values replace `<key>` values, IntelliJ's
    /// "different tool window background" appearance setting. Off by default,
    /// as upstream (`UISettingsState.differentToolwindowBackground`).
    pub fn has_alt_colors(&self) -> bool {
        self.alt_colors
    }

    /// Turns the `alt.<key>` overrides on or off.
    pub fn with_alt_colors(mut self, alt_colors: bool) -> Self {
        self.alt_colors = alt_colors;
        self
    }

    /// A named color of the theme's `colors` object, resolved.
    pub fn named_color(&self, name: &str) -> Option<IjColor> {
        self.named_colors.get(name).copied()
    }

    /// Every named color of the theme, in no particular order.
    pub fn named_colors(&self) -> impl Iterator<Item = (&str, IjColor)> {
        self.named_colors
            .iter()
            .map(|(name, color)| (name.as_str(), *color))
    }

    /// `icons.ColorPalette`: icon color key (`Actions.Red`, `#6c707e`,
    /// `Checkbox.Background.Default`, …) and its replacement, in file order
    /// with parent entries first.
    pub fn icon_palette(&self) -> impl Iterator<Item = (&str, IjColor)> {
        self.icon_palette
            .iter()
            .map(|(key, color)| (key.as_str(), *color))
    }

    /// `iconColorsOnSelection`: icon color and its replacement on a selected
    /// row.
    pub fn icon_colors_on_selection(&self) -> impl Iterator<Item = (&str, IjColor)> {
        self.icon_colors_on_selection
            .iter()
            .map(|(key, color)| (key.as_str(), *color))
    }

    /// `icons` entries other than `ColorPalette`: icon path and the path that
    /// replaces it.
    pub fn icon_replacements(&self) -> impl Iterator<Item = (&str, &str)> {
        self.icons
            .iter()
            .map(|(key, path)| (key.as_str(), path.as_str()))
    }

    /// Color references that name no color of the theme. Empty for a
    /// well-formed theme.
    pub fn unresolved(&self) -> &[UnresolvedColor] {
        &self.unresolved
    }

    /// Every defined `ui` key, including `.compact` and `alt.` variants, in
    /// no particular order. Wildcard keys are not listed.
    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.values.keys().map(String::as_str)
    }

    /// The value of a `ui` key.
    ///
    /// Looks at `alt.<key>` first when alt colors are on, then at
    /// `<key>.compact` in compact density, then at `<key>`. A key that only a
    /// `*` wildcard would cover is not found here; [`Self::color`] applies
    /// wildcards.
    pub fn value(&self, key: &str, density: IjDensity) -> Option<&IjValue> {
        if self.alt_colors
            && let Some(value) = self.values.get(&format!("alt.{key}"))
        {
            return Some(value);
        }
        if density.is_compact()
            && let Some(value) = self.values.get(&format!("{key}.compact"))
        {
            return Some(value);
        }
        self.values.get(key)
    }

    /// The color of a `ui` key. A key that is missing, or whose value is not
    /// a color, falls back to the `*` wildcard whose tail the key ends with,
    /// as `JBColor.namedColor` does.
    ///
    /// `ColorPalette.<name>` reads a named color, as in upstream `UIDefaults`.
    pub fn color(&self, key: &str, density: IjDensity) -> Option<IjColor> {
        // `JBColor.calculateColorOrNull`: `UIManager.getColor` is null both
        // for a missing key and for a value that is not a color, and either
        // way the `*` patterns are tried next.
        self.value(key, density)
            .and_then(IjValue::as_color)
            .or_else(|| {
                key.strip_prefix("ColorPalette.")
                    .and_then(|name| self.named_color(name))
            })
            .or_else(|| self.wildcard_color(key))
    }

    /// The color a `*` wildcard gives `key`, ignoring any explicit value.
    ///
    /// Upstream matches with a plain `endsWith` over a hash map; where
    /// several tails match, the longest one wins here.
    pub fn wildcard_color(&self, key: &str) -> Option<IjColor> {
        self.patterns
            .iter()
            .find(|(tail, _)| key.ends_with(tail.as_str()))
            .map(|(_, color)| *color)
    }

    /// The integer of a `ui` key. Like `JBUI.getInt`, a float is not an
    /// integer.
    pub fn int(&self, key: &str, density: IjDensity) -> Option<i32> {
        self.value(key, density)?.as_int()
    }

    /// The number of a `ui` key as a float.
    pub fn float(&self, key: &str, density: IjDensity) -> Option<f32> {
        self.value(key, density)?.as_float()
    }

    /// The boolean of a `ui` key.
    pub fn bool(&self, key: &str, density: IjDensity) -> Option<bool> {
        self.value(key, density)?.as_bool()
    }

    /// The insets of a `ui` key.
    pub fn insets(&self, key: &str, density: IjDensity) -> Option<IjInsets> {
        self.value(key, density)?.as_insets()
    }

    /// The size of a `ui` key.
    pub fn size(&self, key: &str, density: IjDensity) -> Option<IjSize> {
        self.value(key, density)?.as_size()
    }

    /// The text of a `ui` key that holds a class name or a path.
    pub fn text(&self, key: &str, density: IjDensity) -> Option<&str> {
        self.value(key, density)?.as_text()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const D: IjDensity = IjDensity::Default;
    const C: IjDensity = IjDensity::Compact;

    fn hex(text: &str) -> IjColor {
        IjColor::parse_hex(text).unwrap()
    }

    fn islands_dark() -> ResolvedTheme {
        ThemeLoader::builtin_for(IjOs::Linux)
            .load("Islands Dark")
            .unwrap()
    }

    fn islands_light() -> ResolvedTheme {
        ThemeLoader::builtin_for(IjOs::Linux)
            .load("Islands Light")
            .unwrap()
    }

    #[test]
    fn builtin_ids_match_upstream_theme_providers() {
        let loader = ThemeLoader::builtin();
        let ids: Vec<&str> = loader.ids().collect();
        assert_eq!(
            ids,
            [
                "Darcula",
                "IntelliJ",
                "ExperimentalLight",
                "ExperimentalLightWithLightHeader",
                "ExperimentalDark",
                "Islands Dark",
                "Islands Light",
            ]
        );
    }

    #[test]
    fn islands_themes_load_without_unresolved_colors() {
        for os in [IjOs::Linux, IjOs::Mac, IjOs::Windows] {
            let loader = ThemeLoader::builtin_for(os);
            for id in ["Islands Dark", "Islands Light"] {
                for alt_colors in [false, true] {
                    let theme = loader.load(id).unwrap().with_alt_colors(alt_colors);
                    assert_eq!(
                        theme.unresolved(),
                        &[],
                        "unresolved colors in `{id}` for {os:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn every_builtin_theme_loads() {
        let loader = ThemeLoader::builtin_for(IjOs::Linux);
        for id in loader.ids() {
            let theme = loader.load(id).unwrap();
            assert!(theme.keys().count() > 100, "`{id}` is suspiciously small");
            assert!(
                theme
                    .unresolved()
                    .iter()
                    .all(|unresolved| *unresolved.site() == UnresolvedSite::Ui),
                "`{id}` has a broken palette"
            );
        }
    }

    #[test]
    fn a_dangling_parent_reference_overwritten_by_a_wildcard_is_not_reported() {
        // Darcula says `"TitlePane.background": "panel"`, but only the light
        // IntelliJ theme defines `panel`. Upstream leaves the text in place
        // and the color lookup falls through to the `*` pattern.
        let darcula = ThemeLoader::builtin_for(IjOs::Linux)
            .load("Darcula")
            .unwrap();
        assert!(
            darcula
                .unresolved()
                .iter()
                .any(|unresolved| unresolved.key() == "TitlePane.background")
        );
        assert_eq!(
            darcula.color("TitlePane.background", D),
            darcula.wildcard_color("TitlePane.background")
        );
        // Islands Dark's own `*.background` follows the inherited key in map
        // order and replaces it.
        assert_eq!(
            islands_dark().color("TitlePane.background", D),
            Some(hex("#191A1C"))
        );
    }

    #[test]
    fn islands_dark_resolves_its_parent_chain() {
        let theme = islands_dark();
        assert_eq!(theme.id(), "Islands Dark");
        assert_eq!(theme.name(), "Islands Dark");
        assert!(theme.is_dark());
        assert_eq!(theme.editor_scheme(), Some("Islands Dark"));
        assert_eq!(
            theme.ancestry(),
            ["Islands Dark", "ExperimentalDark", "Darcula"]
        );
    }

    #[test]
    fn islands_light_resolves_its_parent_chain() {
        let theme = islands_light();
        assert_eq!(theme.name(), "Islands Light");
        assert!(!theme.is_dark());
        assert_eq!(theme.editor_scheme(), Some("Light"));
        assert_eq!(
            theme.ancestry(),
            [
                "Islands Light",
                "ExperimentalLightWithLightHeader",
                "ExperimentalLight",
                "IntelliJ",
                "Darcula",
            ]
        );
    }

    #[test]
    fn named_colors_resolve_through_chains() {
        let theme = islands_dark();
        // "main-window-bg": "layer-1-bg" -> "gray-30" -> "#26282C".
        assert_eq!(theme.named_color("gray-30"), Some(hex("#26282C")));
        assert_eq!(theme.named_color("main-window-bg"), Some(hex("#26282C")));
        // "tool-window-bg": "layer-0-bg" -> "gray-10" -> "#191A1C".
        assert_eq!(theme.named_color("tool-window-bg"), Some(hex("#191A1C")));
        assert_eq!(theme.named_color("transparent"), Some(hex("#191A1C00")));
        assert_eq!(theme.color("ColorPalette.gray-10", D), Some(hex("#191A1C")));
    }

    #[test]
    fn explicit_keys_resolve_to_the_exact_color() {
        let theme = islands_dark();
        assert_eq!(
            theme.color("MainWindow.background", D),
            Some(hex("#26282C"))
        );
        // "Island.borderColor": "tool-window-bg".
        assert_eq!(theme.color("Island.borderColor", D), Some(hex("#191A1C")));
        // "Button.default.startBackground": "control-brand-bg" -> "blue-80".
        assert_eq!(
            theme.color("Button.default.startBackground", D),
            Some(hex("#3871E1"))
        );
    }

    #[test]
    fn island_metrics_and_compact_variants() {
        let theme = islands_dark();
        assert_eq!(theme.int("Island.arc", D), Some(20));
        assert_eq!(theme.int("Island.arc", C), Some(16));
        assert_eq!(theme.int("Island.borderWidth", D), Some(6));
        assert_eq!(theme.int("Island.borderWidth", C), Some(4));
        assert_eq!(theme.float("Island.inactiveAlpha", D), Some(0.56));
        assert_eq!(theme.int("Islands", D), Some(1));
        assert_eq!(
            theme.size("Button.minimumSize", D),
            Some(IjSize::new(72, 28))
        );
        assert_eq!(
            theme.size("Button.minimumSize", C),
            Some(IjSize::new(72, 24))
        );
        assert_eq!(
            theme.insets("ComboBox.padding", D),
            Some(IjInsets::new(1, 9, 1, 6))
        );
        assert_eq!(
            theme.insets("ComboBox.padding", C),
            Some(IjInsets::new(1, 6, 1, 6))
        );
    }

    #[test]
    fn wildcard_only_keys_resolve_through_the_pattern() {
        let theme = islands_dark();
        // No theme file defines `Panel.background`; `*.background` is
        // "tool-window-bg".
        assert_eq!(theme.value("Panel.background", D), None);
        assert_eq!(theme.color("Panel.background", D), Some(hex("#191A1C")));
        // `*.selectionBackground` is "selection-bg-active" -> "blue-50".
        assert_eq!(
            theme.color("Whatever.selectionBackground", D),
            Some(hex("#2A4371"))
        );
        // The pattern is case-sensitive: `selectionBackground` does not end
        // with `background`.
        assert_eq!(
            theme.wildcard_color("Whatever.selectionBackground"),
            Some(hex("#2A4371"))
        );
        assert_eq!(theme.color("Whatever.unknownThing", D), None);
    }

    #[test]
    fn alt_colors_replace_base_values_only_when_enabled() {
        let theme = islands_dark();
        assert_eq!(
            theme.color("MainWindow.background", D),
            Some(hex("#26282C"))
        );
        let alt = theme.with_alt_colors(true);
        assert!(alt.has_alt_colors());
        // "alt.MainWindow.background": "main-window-bg-alt" -> "gray-40".
        assert_eq!(alt.color("MainWindow.background", D), Some(hex("#33353B")));
    }

    #[test]
    fn a_later_wildcard_overwrites_earlier_explicit_keys() {
        let parent = r##"{
            "name": "Parent", "dark": true,
            "ui": {
                "*": { "background": "#111111" },
                "Tree.background": "#222222",
                "List": { "background": "#333333" }
            }
        }"##;
        let child = r##"{
            "name": "Child", "dark": true, "parentTheme": "Parent",
            "colors": { "base": "#444444", "link": "base" },
            "ui": {
                "*": { "background": "link" },
                "List.background": "#555555"
            }
        }"##;
        let loader = ThemeLoader::new(IjOs::Linux)
            .with_source("Darcula", r#"{"name": "Darcula", "dark": true}"#)
            .with_source("Parent", parent)
            .with_source("Child", child);

        let parent_theme = loader.load("Parent").unwrap();
        // In the parent, the explicit key follows the wildcard and wins.
        assert_eq!(
            parent_theme.color("Tree.background", D),
            Some(hex("#222222"))
        );

        let child_theme = loader.load("Child").unwrap();
        // Merged order: Tree.background (parent only), then the child's `*`,
        // then the child's List.background. The wildcard therefore overwrites
        // the parent's Tree.background but not the child's own List key.
        assert_eq!(
            child_theme.color("Tree.background", D),
            Some(hex("#444444"))
        );
        assert_eq!(
            child_theme.color("List.background", D),
            Some(hex("#555555"))
        );
        assert_eq!(
            child_theme.color("Other.background", D),
            Some(hex("#444444"))
        );
    }

    #[test]
    fn os_keys_select_the_value_for_the_loader_os() {
        let source = r##"{
            "name": "Os", "dark": true,
            "ui": {
                "Menu.borderColor": { "os.default": "#010101", "os.windows": "#020202" },
                "Menu.other": { "os.mac": 3, "os.default": 4 },
                "Button": { "UI": "com.example.ButtonUI" }
            }
        }"##;
        let load = |os| {
            ThemeLoader::new(os)
                .with_source("Darcula", source)
                .load("Darcula")
                .unwrap()
        };
        assert_eq!(
            load(IjOs::Linux).color("Menu.borderColor", D),
            Some(hex("#010101"))
        );
        assert_eq!(
            load(IjOs::Windows).color("Menu.borderColor", D),
            Some(hex("#020202"))
        );
        assert_eq!(load(IjOs::Mac).int("Menu.other", D), Some(3));
        assert_eq!(load(IjOs::Linux).int("Menu.other", D), Some(4));
        assert_eq!(
            load(IjOs::Linux).text("ButtonUI", D),
            Some("com.example.ButtonUI")
        );
    }

    #[test]
    fn unresolved_references_are_reported() {
        let source = r##"{
            "name": "Broken", "dark": true,
            "colors": { "a": "missing", "loop1": "loop2", "loop2": "loop1" },
            "ui": {
                "Panel.background": "nope",
                "Button.border": "com.example.Border"
            },
            "icons": { "ColorPalette": { "Actions.Red": "gone" } }
        }"##;
        let theme = ThemeLoader::new(IjOs::Linux)
            .with_source("Darcula", source)
            .load("Darcula")
            .unwrap();
        let keys: Vec<&str> = theme
            .unresolved()
            .iter()
            .map(UnresolvedColor::key)
            .collect();
        assert_eq!(
            keys,
            ["a", "loop1", "loop2", "Actions.Red", "Panel.background"]
        );
        // Upstream maps an unresolvable named color to transparent.
        assert_eq!(theme.named_color("a"), Some(IjColor::TRANSPARENT));
        assert_eq!(theme.color("Panel.background", D), None);
    }

    #[test]
    fn missing_and_cyclic_parents_are_errors() {
        let loader = ThemeLoader::new(IjOs::Linux)
            .with_source("Darcula", r#"{"name": "Darcula", "dark": true}"#)
            .with_source("A", r#"{"name": "A", "parentTheme": "B"}"#)
            .with_source("B", r#"{"name": "B", "parentTheme": "A"}"#)
            .with_source("C", r#"{"name": "C", "parentTheme": "Nowhere"}"#);
        assert!(loader.load("A").is_err());
        assert!(loader.load("C").is_err());
        assert!(loader.load("Unknown").is_err());
    }

    #[test]
    fn icon_palette_resolves_named_colors() {
        let theme = islands_dark();
        let palette: HashMap<&str, IjColor> = theme.icon_palette().collect();
        // "#CED0D6": "icon-default-stroke" -> "gray-120" -> "#C3C5CB".
        assert_eq!(palette.get("#CED0D6"), Some(&hex("#C3C5CB")));
    }
}
