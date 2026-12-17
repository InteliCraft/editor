//! IntelliJ editor color schemes (`*.icls` / bundled scheme XML).
//!
//! The semantics mirror the pinned upstream sources under
//! `platform/editor-ui-ex/src/com/intellij/openapi/editor/colors/impl/`:
//!
//! - `ColorsSchemeSerDe.readScheme`: a `<scheme>` has `<colors>` and
//!   `<attributes>` children made of `<option name=…>` elements. A scheme with
//!   `default_scheme="true"` has no parent even when it names one, so the
//!   bundled `Darcula` scheme does not inherit from `Default`.
//! - `ValueElementReader`: an option's value comes from the attribute of the
//!   current OS (`linux`, `mac`, `windows`) and then from `value`. Colors are
//!   `RRGGBB` or `RRGGBBAA`; shorter values are a hex integer (`0` is black).
//!   An empty color value means "explicitly no color".
//! - `TextAttributesReader`: `FOREGROUND`, `BACKGROUND`, `EFFECT_COLOR`,
//!   `ERROR_STRIPE_COLOR`, `EFFECT_TYPE` (0 boxed, 1 line, 2 wave, 3
//!   strikeout, 4 bold line, 5 bold dotted line, 6 faded) and `FONT_TYPE`
//!   (1 bold, 2 italic, 3 both).
//! - `EditorColorsSchemeImpl.getAttributes` / `getColor` and
//!   `AbstractColorsScheme.getFallbackAttributes` / `getFallbackColor`: a
//!   key is looked up in the scheme and its parents; attributes are replaced
//!   wholesale, never merged field by field. A key that is absent, or present
//!   only as an "inherited" marker, takes the attributes of its fallback key,
//!   recursively.
//!
//! One deliberate difference: upstream takes a key's fallback key from Java
//! code (`TextAttributesKey.createTextAttributesKey(name, fallback)`), which
//! does not exist here. The bundled schemes spell the same relation as
//! `<option name="X" baseAttributes="Y"/>`, so the fallback table is built
//! from every `baseAttributes` attribute of every loaded scheme. Keys whose
//! fallback only exists in Java code (mostly language plugin keys) have no
//! fallback here; the editor maps its own token kinds to `DEFAULT_*` keys.

use std::collections::HashMap;

use anyhow::{Context as _, Result, anyhow, bail};
use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion};

use crate::value::{IjColor, IjOs};

const BUILTIN_SOURCES: &[&str] = &[
    // Holds the two base schemes, `Default` and `Darcula`.
    include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../assets/ij/schemes/DefaultColorSchemesManager.xml"
    )),
    include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../assets/ij/themes/expUI/expUI_lightScheme.xml"
    )),
    include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../assets/ij/themes/expUI/expUI_darkScheme.xml"
    )),
    include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../assets/ij/themes/islands/IslandSchemeDark.xml"
    )),
];

/// The decoration drawn with [`TextAttributes::effect_color`], IntelliJ's
/// `EffectType`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum EffectType {
    /// A box around the text. The upstream default when no type is given.
    #[default]
    Boxed,
    LineUnderscore,
    WaveUnderscore,
    Strikeout,
    BoldLineUnderscore,
    BoldDottedLine,
    /// The text is drawn faded, as for unused code.
    Faded,
}

impl EffectType {
    /// `TextAttributesReader.Effect`: matched by ordinal or by name, ignoring
    /// case.
    fn parse(text: &str) -> Option<Self> {
        const NAMES: [(&str, EffectType); 7] = [
            ("BORDER", EffectType::Boxed),
            ("LINE", EffectType::LineUnderscore),
            ("WAVE", EffectType::WaveUnderscore),
            ("STRIKEOUT", EffectType::Strikeout),
            ("BOLD_LINE", EffectType::BoldLineUnderscore),
            ("BOLD_DOTTED_LINE", EffectType::BoldDottedLine),
            ("FADED", EffectType::Faded),
        ];
        NAMES
            .iter()
            .enumerate()
            .find(|(ordinal, (name, _))| {
                text.eq_ignore_ascii_case(name) || text == ordinal.to_string()
            })
            .map(|(_, (_, effect))| *effect)
    }
}

/// Fully resolved text attributes of one highlighting key.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct TextAttributes {
    foreground: Option<IjColor>,
    background: Option<IjColor>,
    effect_color: Option<IjColor>,
    error_stripe_color: Option<IjColor>,
    effect_type: EffectType,
    bold: bool,
    italic: bool,
}

impl TextAttributes {
    /// The text color; `None` keeps the color of the text underneath.
    pub fn foreground(&self) -> Option<IjColor> {
        self.foreground
    }

    /// The background color; `None` keeps the editor background.
    pub fn background(&self) -> Option<IjColor> {
        self.background
    }

    /// The color of the effect; `None` draws no effect.
    pub fn effect_color(&self) -> Option<IjColor> {
        self.effect_color
    }

    /// The kind of effect drawn with [`Self::effect_color`].
    pub fn effect_type(&self) -> EffectType {
        self.effect_type
    }

    /// The color of the mark on the error stripe next to the scrollbar.
    pub fn error_stripe_color(&self) -> Option<IjColor> {
        self.error_stripe_color
    }

    /// Whether the text is bold.
    pub fn is_bold(&self) -> bool {
        self.bold
    }

    /// Whether the text is italic.
    pub fn is_italic(&self) -> bool {
        self.italic
    }

    /// Whether the attributes change nothing about the text.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// A `<colors>` entry as written.
#[derive(Clone, Copy, Debug)]
enum RawColor {
    Color(IjColor),
    /// An empty value: the key explicitly has no color.
    Null,
    /// `baseAttributes` without a value: take the fallback key's color.
    Inherited,
}

/// An `<attributes>` entry as written.
#[derive(Clone, Copy, Debug)]
enum RawAttributes {
    Defined(TextAttributes),
    /// `baseAttributes` without a `<value>`: take the fallback key's
    /// attributes.
    Inherited,
}

#[derive(Clone, Debug, Default)]
struct RawScheme {
    name: String,
    parent: Option<String>,
    colors: HashMap<String, RawColor>,
    attributes: HashMap<String, RawAttributes>,
    /// Key and the key named by its `baseAttributes`.
    fallbacks: HashMap<String, String>,
}

/// `ValueElementReader.read`: the OS attribute, then `value`. Empty and
/// missing values read as `None`.
fn read_value(element: &BytesStart<'_>, os: IjOs) -> Result<Option<String>> {
    for name in [os.scheme_attribute(), "value"] {
        if let Some(value) = attribute(element, name)? {
            let value = value.trim();
            if !value.is_empty() {
                return Ok(Some(value.to_owned()));
            }
        }
    }
    Ok(None)
}

fn attribute(element: &BytesStart<'_>, name: &str) -> Result<Option<String>> {
    match element.try_get_attribute(name)? {
        Some(attribute) => Ok(Some(
            attribute
                .normalized_value(XmlVersion::Implicit1_0)?
                .into_owned(),
        )),
        None => Ok(None),
    }
}

/// `ValueElementReader.toColor`.
fn parse_color(value: &str) -> Option<IjColor> {
    if value.len() >= 6
        && let Some(color) = IjColor::parse_hex(value)
    {
        return Some(color);
    }
    if !value.as_bytes().first()?.is_ascii_hexdigit() {
        return None;
    }
    let rgb = u32::from_str_radix(value, 16)
        .ok()
        .or_else(|| value.parse::<u32>().ok())?;
    Some(IjColor::from_rgb_u32(rgb & 0x00FF_FFFF))
}

/// Parses every `<scheme>` element of one XML document.
fn parse_schemes(xml: &str, os: IjOs) -> Result<Vec<RawScheme>> {
    #[derive(Clone, Copy, PartialEq)]
    enum Section {
        None,
        Colors,
        Attributes,
    }

    let mut reader = Reader::from_str(xml);
    let mut schemes = Vec::new();
    let mut scheme: Option<RawScheme> = None;
    let mut section = Section::None;
    // The `<attributes>` option being read, once its `<value>` was seen.
    let mut option_key: Option<String> = None;
    let mut option_value: Option<TextAttributes> = None;
    let mut depth_in_section = 0usize;

    loop {
        let event = reader.read_event()?;
        let (element, is_empty) = match &event {
            Event::Start(element) => (element, false),
            Event::Empty(element) => (element, true),
            Event::End(element) => {
                match element.name().as_ref() {
                    b"scheme" => schemes.extend(scheme.take()),
                    b"colors" | b"attributes" if depth_in_section == 0 => section = Section::None,
                    _ if section != Section::None => {
                        depth_in_section = depth_in_section.saturating_sub(1);
                        if depth_in_section == 0
                            && let (Some(scheme), Some(key)) = (scheme.as_mut(), option_key.take())
                            && let Some(attributes) = option_value.take()
                        {
                            scheme
                                .attributes
                                .insert(key, RawAttributes::Defined(attributes));
                        }
                    }
                    _ => {}
                }
                continue;
            }
            Event::Eof => break,
            _ => continue,
        };

        let name = element.name();
        match (name.as_ref(), section) {
            (b"scheme", _) => {
                let is_default = attribute(element, "default_scheme")?
                    .is_some_and(|value| value.eq_ignore_ascii_case("true"));
                scheme = Some(RawScheme {
                    name: attribute(element, "name")?
                        .ok_or_else(|| anyhow!("<scheme> without a name"))?,
                    parent: if is_default {
                        None
                    } else {
                        attribute(element, "parent_scheme")?
                    },
                    ..RawScheme::default()
                });
                if is_empty {
                    schemes.extend(scheme.take());
                }
            }
            (b"colors", Section::None) if scheme.is_some() && !is_empty => {
                section = Section::Colors;
                depth_in_section = 0;
            }
            (b"attributes", Section::None) if scheme.is_some() && !is_empty => {
                section = Section::Attributes;
                depth_in_section = 0;
            }
            (b"option", Section::Colors) if depth_in_section == 0 => {
                let scheme = scheme.as_mut().expect("section implies a scheme");
                if let Some(key) = attribute(element, "name")? {
                    let base = attribute(element, "baseAttributes")?;
                    let color = read_value(element, os)?.and_then(|value| parse_color(&value));
                    let raw = match (color, &base) {
                        (Some(color), _) => RawColor::Color(color),
                        (None, Some(_)) => RawColor::Inherited,
                        (None, None) => RawColor::Null,
                    };
                    if let Some(base) = base {
                        scheme.fallbacks.insert(key.clone(), base);
                    }
                    scheme.colors.insert(key, raw);
                }
                if !is_empty {
                    depth_in_section += 1;
                }
            }
            (b"option", Section::Attributes) if depth_in_section == 0 => {
                let scheme = scheme.as_mut().expect("section implies a scheme");
                option_key = None;
                option_value = None;
                if let Some(key) = attribute(element, "name")? {
                    if let Some(base) = attribute(element, "baseAttributes")? {
                        scheme.fallbacks.insert(key.clone(), base);
                        // Replaced below if a `<value>` child follows.
                        scheme
                            .attributes
                            .insert(key.clone(), RawAttributes::Inherited);
                    }
                    if !is_empty {
                        option_key = Some(key);
                    }
                }
                if !is_empty {
                    depth_in_section += 1;
                }
            }
            (b"value", Section::Attributes) if depth_in_section == 1 => {
                // Upstream reads the first `<value>` child only.
                if option_key.is_some() && option_value.is_none() {
                    option_value = Some(TextAttributes::default());
                } else {
                    option_key = None;
                }
                if !is_empty {
                    depth_in_section += 1;
                }
            }
            (b"option", Section::Attributes) if depth_in_section == 2 => {
                if let (Some(attributes), Some(field)) =
                    (option_value.as_mut(), attribute(element, "name")?)
                {
                    let value = read_value(element, os)?;
                    let color = || value.as_deref().and_then(parse_color);
                    match field.as_str() {
                        "FOREGROUND" => attributes.foreground = color(),
                        "BACKGROUND" => attributes.background = color(),
                        "EFFECT_COLOR" => attributes.effect_color = color(),
                        "ERROR_STRIPE_COLOR" => attributes.error_stripe_color = color(),
                        "EFFECT_TYPE" => {
                            attributes.effect_type = value
                                .as_deref()
                                .and_then(EffectType::parse)
                                .unwrap_or_default();
                        }
                        "FONT_TYPE" => {
                            // `TextAttributesReader.FontStyle`: ordinal or name.
                            let style = value.as_deref().map(str::to_ascii_uppercase);
                            let (bold, italic) = match style.as_deref() {
                                Some("1" | "BOLD") => (true, false),
                                Some("2" | "ITALIC") => (false, true),
                                Some("3" | "BOLD_ITALIC") => (true, true),
                                _ => (false, false),
                            };
                            attributes.bold = bold;
                            attributes.italic = italic;
                        }
                        _ => {}
                    }
                }
                if !is_empty {
                    depth_in_section += 1;
                }
            }
            (_, Section::Colors | Section::Attributes) if !is_empty => {
                depth_in_section += 1;
            }
            _ => {}
        }
    }
    Ok(schemes)
}

/// Loads editor color schemes by name, resolving `parent_scheme` chains
/// across its sources.
#[derive(Clone, Debug)]
pub struct SchemeLoader {
    schemes: Vec<RawScheme>,
    os: IjOs,
}

impl SchemeLoader {
    /// A loader holding the schemes embedded in this crate (`Default`,
    /// `Darcula`, `Light`, `Dark`, `Islands Dark`), reading the values of the
    /// current operating system.
    pub fn builtin() -> Self {
        Self::builtin_for(IjOs::current())
    }

    /// A loader holding the embedded schemes, reading the per-OS values of
    /// `os`.
    pub fn builtin_for(os: IjOs) -> Self {
        let mut loader = Self::new(os);
        for source in BUILTIN_SOURCES {
            loader = loader
                .with_source(source)
                .expect("embedded color schemes are well-formed");
        }
        loader
    }

    /// An empty loader for `os`.
    pub fn new(os: IjOs) -> Self {
        Self {
            schemes: Vec::new(),
            os,
        }
    }

    /// Adds every `<scheme>` of an XML document, replacing schemes with the
    /// same name.
    pub fn with_source(mut self, xml: &str) -> Result<Self> {
        let parsed = parse_schemes(xml, self.os).context("reading a color scheme")?;
        if parsed.is_empty() {
            bail!("the document holds no <scheme> element");
        }
        for scheme in parsed {
            self.schemes.retain(|existing| existing.name != scheme.name);
            self.schemes.push(scheme);
        }
        Ok(self)
    }

    /// The scheme names this loader can load, in registration order.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.schemes.iter().map(|scheme| scheme.name.as_str())
    }

    /// Loads the scheme `name` over its whole parent chain.
    pub fn load(&self, name: &str) -> Result<EditorColorScheme> {
        let mut layers: Vec<RawScheme> = Vec::new();
        let mut next = Some(name.to_owned());
        while let Some(current) = next {
            if layers.iter().any(|layer| layer.name == current) {
                bail!("color scheme `{current}` is its own ancestor");
            }
            let scheme = self
                .schemes
                .iter()
                .find(|scheme| scheme.name == current)
                .ok_or_else(|| anyhow!("no color scheme named `{current}`"))?;
            next = scheme.parent.clone();
            layers.push(scheme.clone());
        }

        // A key's fallback is a property of the key, not of one scheme, so
        // every loaded scheme contributes; the chain being loaded wins.
        let mut fallbacks = HashMap::new();
        for scheme in &self.schemes {
            for (key, base) in &scheme.fallbacks {
                fallbacks.insert(key.clone(), base.clone());
            }
        }
        for layer in layers.iter().rev() {
            for (key, base) in &layer.fallbacks {
                fallbacks.insert(key.clone(), base.clone());
            }
        }
        Ok(EditorColorScheme { layers, fallbacks })
    }
}

/// An editor color scheme merged over its parents.
#[derive(Clone, Debug)]
pub struct EditorColorScheme {
    /// The scheme itself first, then its parents, nearest first.
    layers: Vec<RawScheme>,
    fallbacks: HashMap<String, String>,
}

impl EditorColorScheme {
    /// The scheme name.
    pub fn name(&self) -> &str {
        &self.layers[0].name
    }

    /// The scheme name followed by its parents, nearest first.
    pub fn ancestry(&self) -> impl Iterator<Item = &str> {
        self.layers.iter().map(|layer| layer.name.as_str())
    }

    /// The key that `key` takes its value from when it has none of its own.
    pub fn fallback_key(&self, key: &str) -> Option<&str> {
        self.fallbacks.get(key).map(String::as_str)
    }

    /// `getDirectlyDefinedColor`: the first definition along the parent
    /// chain, markers included.
    fn direct_color(&self, key: &str) -> Option<RawColor> {
        self.layers
            .iter()
            .find_map(|layer| layer.colors.get(key).copied())
    }

    fn direct_attributes(&self, key: &str) -> Option<RawAttributes> {
        self.layers
            .iter()
            .find_map(|layer| layer.attributes.get(key).copied())
    }

    /// The color of a `<colors>` key such as `CARET_ROW_COLOR`.
    ///
    /// `None` when no scheme of the chain defines the key or its fallbacks,
    /// or when the nearest definition is explicitly empty.
    pub fn color(&self, key: &str) -> Option<IjColor> {
        let mut current = key;
        // A fallback chain cannot be longer than the table unless it loops.
        for _ in 0..=self.fallbacks.len() {
            match self.direct_color(current) {
                Some(RawColor::Color(color)) => return Some(color),
                Some(RawColor::Null) => return None,
                Some(RawColor::Inherited) | None => current = self.fallback_key(current)?,
            }
        }
        None
    }

    /// The attributes of an `<attributes>` key such as `DEFAULT_KEYWORD`,
    /// following `baseAttributes` fallbacks.
    ///
    /// `None` when no scheme of the chain defines the key or its fallbacks.
    pub fn attributes(&self, key: &str) -> Option<TextAttributes> {
        let mut current = key;
        for _ in 0..=self.fallbacks.len() {
            match self.direct_attributes(current) {
                Some(RawAttributes::Defined(attributes)) => return Some(attributes),
                Some(RawAttributes::Inherited) | None => current = self.fallback_key(current)?,
            }
        }
        None
    }

    /// The editor text color: the foreground of the `TEXT` attributes.
    pub fn default_foreground(&self) -> Option<IjColor> {
        self.attributes("TEXT")?.foreground()
    }

    /// The editor background: the background of the `TEXT` attributes.
    pub fn default_background(&self) -> Option<IjColor> {
        self.attributes("TEXT")?.background()
    }

    /// Every `<colors>` key defined along the chain, in no particular order.
    pub fn color_keys(&self) -> impl Iterator<Item = &str> {
        let mut keys: Vec<&str> = self
            .layers
            .iter()
            .flat_map(|layer| layer.colors.keys().map(String::as_str))
            .collect();
        keys.sort_unstable();
        keys.dedup();
        keys.into_iter()
    }

    /// Every `<attributes>` key defined along the chain, in no particular
    /// order.
    pub fn attribute_keys(&self) -> impl Iterator<Item = &str> {
        let mut keys: Vec<&str> = self
            .layers
            .iter()
            .flat_map(|layer| layer.attributes.keys().map(String::as_str))
            .collect();
        keys.sort_unstable();
        keys.dedup();
        keys.into_iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(text: &str) -> IjColor {
        IjColor::parse_hex(text).unwrap()
    }

    fn load(name: &str) -> EditorColorScheme {
        SchemeLoader::builtin_for(IjOs::Linux).load(name).unwrap()
    }

    #[test]
    fn builtin_schemes_are_registered() {
        let loader = SchemeLoader::builtin_for(IjOs::Linux);
        let names: Vec<&str> = loader.names().collect();
        assert_eq!(
            names,
            ["Default", "Darcula", "Light", "Dark", "Islands Dark"]
        );
    }

    #[test]
    fn parent_chains_follow_upstream() {
        assert_eq!(
            load("Islands Dark").ancestry().collect::<Vec<_>>(),
            ["Islands Dark", "Darcula"]
        );
        assert_eq!(
            load("Light").ancestry().collect::<Vec<_>>(),
            ["Light", "Default"]
        );
        // `default_scheme="true"` drops the parent the element names.
        assert_eq!(load("Darcula").ancestry().collect::<Vec<_>>(), ["Darcula"]);
    }

    #[test]
    fn parses_colors_like_value_element_reader() {
        assert_eq!(parse_color("191A1C"), Some(hex("#191A1C")));
        assert_eq!(parse_color("FFFFFF3B"), Some(hex("#FFFFFF3B")));
        assert_eq!(parse_color("0"), Some(hex("#000000")));
        assert_eq!(parse_color("ff"), Some(hex("#0000FF")));
        assert_eq!(parse_color("zzz"), None);
    }

    #[test]
    fn inline_scheme_resolves_markers_and_fallbacks() {
        let base = r#"
            <scheme name="Base" version="1" default_scheme="true">
              <colors>
                <option name="A" value="010203"/>
                <option name="B" baseAttributes="A"/>
                <option name="C" value=""/>
                <option name="OS" value="111111" linux="222222" mac="333333"/>
              </colors>
              <attributes>
                <option name="KEYWORD">
                  <value>
                    <option name="FOREGROUND" value="cc7832"/>
                    <option name="FONT_TYPE" value="3"/>
                    <option name="EFFECT_COLOR" value="ff0000"/>
                    <option name="EFFECT_TYPE" value="2"/>
                  </value>
                </option>
                <option name="LANG_KEYWORD" baseAttributes="KEYWORD"/>
                <option name="LANG_SOFT_KEYWORD" baseAttributes="LANG_KEYWORD"/>
                <option name="EMPTY"><value/></option>
              </attributes>
            </scheme>"#;
        let child = r#"
            <scheme name="Child" version="142" parent_scheme="Base">
              <colors>
                <option name="A" value="0a0b0c"/>
              </colors>
              <attributes>
                <option name="LANG_KEYWORD">
                  <value><option name="FOREGROUND" value="00ff00"/></value>
                </option>
              </attributes>
            </scheme>"#;
        let loader = SchemeLoader::new(IjOs::Linux)
            .with_source(base)
            .unwrap()
            .with_source(child)
            .unwrap();

        let base_scheme = loader.load("Base").unwrap();
        assert_eq!(base_scheme.color("A"), Some(hex("#010203")));
        assert_eq!(base_scheme.color("B"), Some(hex("#010203")));
        assert_eq!(base_scheme.color("C"), None);
        assert_eq!(base_scheme.color("OS"), Some(hex("#222222")));
        let keyword = base_scheme.attributes("KEYWORD").unwrap();
        assert_eq!(keyword.foreground(), Some(hex("#CC7832")));
        assert!(keyword.is_bold() && keyword.is_italic());
        assert_eq!(keyword.effect_type(), EffectType::WaveUnderscore);
        assert_eq!(keyword.effect_color(), Some(hex("#FF0000")));
        assert_eq!(base_scheme.attributes("LANG_SOFT_KEYWORD"), Some(keyword));
        assert!(base_scheme.attributes("EMPTY").unwrap().is_empty());
        assert_eq!(base_scheme.attributes("MISSING"), None);

        let child_scheme = loader.load("Child").unwrap();
        // The child's own color wins, and a key inheriting from it follows.
        assert_eq!(child_scheme.color("B"), Some(hex("#0A0B0C")));
        // Attributes are replaced wholesale: no bold from the parent.
        let lang = child_scheme.attributes("LANG_SOFT_KEYWORD").unwrap();
        assert_eq!(lang.foreground(), Some(hex("#00FF00")));
        assert!(!lang.is_bold());
        assert_eq!(child_scheme.attributes("KEYWORD"), Some(keyword));

        let windows = SchemeLoader::new(IjOs::Windows)
            .with_source(base)
            .unwrap()
            .load("Base")
            .unwrap();
        assert_eq!(windows.color("OS"), Some(hex("#111111")));
    }

    #[test]
    fn islands_dark_resolves_text_and_syntax_attributes() {
        let scheme = load("Islands Dark");
        assert_eq!(scheme.name(), "Islands Dark");

        // <option name="TEXT"> FOREGROUND bcbec4, BACKGROUND 191A1C.
        let text = scheme.attributes("TEXT").unwrap();
        assert_eq!(text.foreground(), Some(hex("#BCBEC4")));
        assert_eq!(text.background(), Some(hex("#191A1C")));
        assert_eq!(scheme.default_foreground(), Some(hex("#BCBEC4")));
        assert_eq!(scheme.default_background(), Some(hex("#191A1C")));

        let keyword = scheme.attributes("DEFAULT_KEYWORD").unwrap();
        assert_eq!(keyword.foreground(), Some(hex("#CF8E6D")));
        assert!(!keyword.is_bold() && !keyword.is_italic());
        assert_eq!(keyword.background(), None);

        // FONT_TYPE 2 is italic.
        let doc_comment = scheme.attributes("DEFAULT_DOC_COMMENT").unwrap();
        assert_eq!(doc_comment.foreground(), Some(hex("#5F826B")));
        assert!(doc_comment.is_italic() && !doc_comment.is_bold());

        // <option name="ANNOTATION_NAME_ATTRIBUTES" baseAttributes="DEFAULT_METADATA"/>
        assert_eq!(
            scheme.fallback_key("ANNOTATION_NAME_ATTRIBUTES"),
            Some("DEFAULT_METADATA")
        );
        let annotation = scheme.attributes("ANNOTATION_NAME_ATTRIBUTES").unwrap();
        assert_eq!(annotation, scheme.attributes("DEFAULT_METADATA").unwrap());
        assert_eq!(annotation.foreground(), Some(hex("#B3AE60")));
        // REGEXP.META -> DEFAULT_KEYWORD.
        assert_eq!(scheme.attributes("REGEXP.META"), Some(keyword));
    }

    #[test]
    fn islands_dark_colors_come_from_the_scheme_and_from_darcula() {
        let scheme = load("Islands Dark");
        assert_eq!(scheme.color("CARET_ROW_COLOR"), Some(hex("#1F2024")));
        assert_eq!(scheme.color("CARET_COLOR"), Some(hex("#CED0D6")));
        assert_eq!(scheme.color("LINE_NUMBERS_COLOR"), Some(hex("#4B5059")));
        // 8 digits carry alpha last.
        assert_eq!(
            scheme.color("DIFF_LINE_NUMBERS_COLOR"),
            Some(hex("#FFFFFF3B"))
        );
        // Not in the Islands file: inherited from Darcula.
        assert_eq!(scheme.color("GUTTER_BACKGROUND"), Some(hex("#313335")));
        // value="" is an explicit "no color".
        assert_eq!(scheme.color("EDITOR_GUTTER_BACKGROUND"), None);
        assert_eq!(scheme.color("NO_SUCH_COLOR"), None);
    }

    #[test]
    fn light_inherits_from_default() {
        let scheme = load("Light");

        // Short values are hex integers: "80808" is #080808, "33b3" #0033B3.
        let text = scheme.attributes("TEXT").unwrap();
        assert_eq!(text.foreground(), Some(hex("#080808")));
        assert_eq!(text.background(), Some(hex("#FFFFFF")));

        // Light redefines the keyword without FONT_TYPE; Default's bold does
        // not leak through, because attributes are replaced wholesale.
        let keyword = scheme.attributes("DEFAULT_KEYWORD").unwrap();
        assert_eq!(keyword.foreground(), Some(hex("#0033B3")));
        assert!(!keyword.is_bold());
        let default_keyword = load("Default").attributes("DEFAULT_KEYWORD").unwrap();
        assert_eq!(default_keyword.foreground(), Some(hex("#000080")));
        assert!(default_keyword.is_bold());

        // Defined only by Default.
        assert_eq!(scheme.color("WHITESPACES"), Some(hex("#ADADAD")));
        assert_eq!(scheme.color("CARET_COLOR"), Some(hex("#000000")));
        // Light's own value wins over Default's.
        assert_eq!(scheme.color("CARET_ROW_COLOR"), Some(hex("#F5F8FE")));
        // Light sets value="", which hides Default's ffffff.
        assert_eq!(scheme.color("SELECTION_FOREGROUND"), None);
        assert_eq!(
            load("Default").color("SELECTION_FOREGROUND"),
            Some(hex("#FFFFFF"))
        );

        // STATIC_FINAL_FIELD_ATTRIBUTES -> STATIC_FIELD_ATTRIBUTES ->
        // DEFAULT_STATIC_FIELD (871094, italic).
        let field = scheme.attributes("STATIC_FINAL_FIELD_ATTRIBUTES").unwrap();
        assert_eq!(field.foreground(), Some(hex("#871094")));
        assert!(field.is_italic());
    }

    #[test]
    fn every_builtin_scheme_defines_the_editor_text() {
        let loader = SchemeLoader::builtin_for(IjOs::Linux);
        for name in loader.names() {
            let scheme = loader.load(name).unwrap();
            assert!(
                scheme.default_background().is_some() || name == "Default",
                "`{name}` has no editor background"
            );
            assert!(scheme.attribute_keys().count() > 100);
            assert!(scheme.color_keys().count() > 20);
        }
    }

    #[test]
    fn unknown_and_cyclic_schemes_are_errors() {
        let loader = SchemeLoader::new(IjOs::Linux)
            .with_source(r#"<scheme name="A" parent_scheme="B"/>"#)
            .unwrap()
            .with_source(r#"<scheme name="B" parent_scheme="A"/>"#)
            .unwrap();
        assert!(loader.load("A").is_err());
        assert!(loader.load("Nope").is_err());
        assert!(SchemeLoader::new(IjOs::Linux).with_source("<x/>").is_err());
    }
}
