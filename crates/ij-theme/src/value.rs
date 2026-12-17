//! Value model shared by the theme loader, the editor scheme, and the tokens.
//!
//! All metrics are unscaled JBUI integers, exactly as written in the IntelliJ
//! sources. Conversion to pixels happens once, in [`crate::ij_px`].

use std::fmt;

/// An sRGB color with straight alpha, as IntelliJ's `java.awt.Color`.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct IjColor {
    red: u8,
    green: u8,
    blue: u8,
    alpha: u8,
}

impl IjColor {
    /// Fully transparent black, IntelliJ's `Gray.TRANSPARENT`.
    pub const TRANSPARENT: Self = Self::from_rgba(0, 0, 0, 0);

    /// Creates an opaque color.
    pub const fn from_rgb(red: u8, green: u8, blue: u8) -> Self {
        Self::from_rgba(red, green, blue, 0xFF)
    }

    /// Creates a color from its four channels.
    pub const fn from_rgba(red: u8, green: u8, blue: u8, alpha: u8) -> Self {
        Self {
            red,
            green,
            blue,
            alpha,
        }
    }

    /// Creates an opaque color from `0xRRGGBB`.
    pub const fn from_rgb_u32(rgb: u32) -> Self {
        Self::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
    }

    /// Parses a hex color the way `com.intellij.ui.ColorHexUtil.fromHexOrNull`
    /// does: an optional `#` or `0x` prefix followed by `RGB`, `RGBA`,
    /// `RRGGBB`, or `RRGGBBAA`. Alpha comes last.
    pub fn parse_hex(text: &str) -> Option<Self> {
        let digits = text
            .strip_prefix('#')
            .or_else(|| text.strip_prefix("0x"))
            .unwrap_or(text);
        if !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        let nibble = |ix: usize| u8::from_str_radix(&digits[ix..ix + 1], 16).ok();
        let short = |ix: usize| nibble(ix).map(|value| value * 17);
        let long = |ix: usize| u8::from_str_radix(&digits[ix..ix + 2], 16).ok();
        match digits.len() {
            3 => Some(Self::from_rgb(short(0)?, short(1)?, short(2)?)),
            4 => Some(Self::from_rgba(short(0)?, short(1)?, short(2)?, short(3)?)),
            6 => Some(Self::from_rgb(long(0)?, long(2)?, long(4)?)),
            8 => Some(Self::from_rgba(long(0)?, long(2)?, long(4)?, long(6)?)),
            _ => None,
        }
    }

    /// The red channel.
    pub const fn red(self) -> u8 {
        self.red
    }

    /// The green channel.
    pub const fn green(self) -> u8 {
        self.green
    }

    /// The blue channel.
    pub const fn blue(self) -> u8 {
        self.blue
    }

    /// The alpha channel, 255 is opaque.
    pub const fn alpha(self) -> u8 {
        self.alpha
    }

    /// Whether the color is fully opaque.
    pub const fn is_opaque(self) -> bool {
        self.alpha == 0xFF
    }

    /// The same color with another alpha channel.
    pub const fn with_alpha(self, alpha: u8) -> Self {
        Self::from_rgba(self.red, self.green, self.blue, alpha)
    }

    /// The color as `0xRRGGBBAA`.
    pub const fn to_rgba_u32(self) -> u32 {
        ((self.red as u32) << 24)
            | ((self.green as u32) << 16)
            | ((self.blue as u32) << 8)
            | self.alpha as u32
    }

    /// The color as `#RRGGBB`, or `#RRGGBBAA` when it is not opaque.
    pub fn to_hex(self) -> String {
        if self.is_opaque() {
            format!("#{:02X}{:02X}{:02X}", self.red, self.green, self.blue)
        } else {
            self.to_hex_with_alpha()
        }
    }

    /// The color as `#RRGGBBAA`.
    pub fn to_hex_with_alpha(self) -> String {
        format!(
            "#{:02X}{:02X}{:02X}{:02X}",
            self.red, self.green, self.blue, self.alpha
        )
    }

    /// Paints `self` over an opaque `backdrop` and returns the opaque result.
    pub fn over(self, backdrop: Self) -> Self {
        let alpha = u32::from(self.alpha);
        let mix = |top: u8, bottom: u8| {
            ((u32::from(top) * alpha + u32::from(bottom) * (255 - alpha) + 127) / 255) as u8
        };
        Self::from_rgb(
            mix(self.red, backdrop.red),
            mix(self.green, backdrop.green),
            mix(self.blue, backdrop.blue),
        )
    }
}

impl fmt::Debug for IjColor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "IjColor({})", self.to_hex())
    }
}

impl fmt::Display for IjColor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

/// Unscaled insets in IntelliJ order: top, left, bottom, right.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct IjInsets {
    pub top: i32,
    pub left: i32,
    pub bottom: i32,
    pub right: i32,
}

impl IjInsets {
    /// Creates insets in IntelliJ order: top, left, bottom, right.
    pub const fn new(top: i32, left: i32, bottom: i32, right: i32) -> Self {
        Self {
            top,
            left,
            bottom,
            right,
        }
    }

    /// The same inset on every side.
    pub const fn uniform(value: i32) -> Self {
        Self::new(value, value, value, value)
    }

    /// `top + bottom`.
    pub const fn vertical(self) -> i32 {
        self.top + self.bottom
    }

    /// `left + right`.
    pub const fn horizontal(self) -> i32 {
        self.left + self.right
    }

    /// Parses `"top,left,bottom,right"`.
    pub fn parse(text: &str) -> Option<Self> {
        match parse_ints(text)?.as_slice() {
            [top, left, bottom, right] => Some(Self::new(*top, *left, *bottom, *right)),
            _ => None,
        }
    }
}

/// An unscaled size: width, height.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct IjSize {
    pub width: i32,
    pub height: i32,
}

impl IjSize {
    /// Creates a size.
    pub const fn new(width: i32, height: i32) -> Self {
        Self { width, height }
    }

    /// Parses `"width,height"`.
    pub fn parse(text: &str) -> Option<Self> {
        match parse_ints(text)?.as_slice() {
            [width, height] => Some(Self::new(*width, *height)),
            _ => None,
        }
    }
}

/// A border written as `"top,left,bottom,right"` (empty border) or
/// `"top,left,bottom,right,#color"` (line border).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct IjBorder {
    pub insets: IjInsets,
    /// `None` for an empty border that only reserves space.
    pub color: Option<IjColor>,
}

impl IjBorder {
    /// Creates a border.
    pub const fn new(insets: IjInsets, color: Option<IjColor>) -> Self {
        Self { insets, color }
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        let parts: Vec<&str> = split_multi_value(text).collect();
        match parts.as_slice() {
            [top, left, bottom, right] => Some(Self::new(
                IjInsets::new(
                    top.parse().ok()?,
                    left.parse().ok()?,
                    bottom.parse().ok()?,
                    right.parse().ok()?,
                ),
                None,
            )),
            [top, left, bottom, right, color] => Some(Self::new(
                IjInsets::new(
                    top.parse().ok()?,
                    left.parse().ok()?,
                    bottom.parse().ok()?,
                    right.parse().ok()?,
                ),
                Some(IjColor::parse_hex(color)?),
            )),
            _ => None,
        }
    }
}

/// A resolved value of an IntelliJ theme `ui` key.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum IjValue {
    /// A color, either a literal or a resolved named color.
    Color(IjColor),
    /// An unscaled JBUI integer.
    Int(i32),
    /// A fraction such as an alpha or a font size offset.
    Float(f32),
    Bool(bool),
    Insets(IjInsets),
    Size(IjSize),
    Border(IjBorder),
    /// Anything else: Swing class names, icon paths, and named color
    /// references that did not resolve.
    Text(String),
}

impl IjValue {
    /// The color, if this value is one.
    pub fn as_color(&self) -> Option<IjColor> {
        match self {
            Self::Color(color) => Some(*color),
            _ => None,
        }
    }

    /// The integer, if this value is one.
    pub fn as_int(&self) -> Option<i32> {
        match self {
            Self::Int(value) => Some(*value),
            _ => None,
        }
    }

    /// The number as a float; integers convert.
    pub fn as_float(&self) -> Option<f32> {
        match self {
            Self::Float(value) => Some(*value),
            Self::Int(value) => Some(*value as f32),
            _ => None,
        }
    }

    /// The boolean, if this value is one.
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(value) => Some(*value),
            _ => None,
        }
    }

    /// The insets, if this value is one. An empty border counts as insets.
    pub fn as_insets(&self) -> Option<IjInsets> {
        match self {
            Self::Insets(insets) => Some(*insets),
            Self::Border(border) if border.color.is_none() => Some(border.insets),
            _ => None,
        }
    }

    /// The size, if this value is one.
    pub fn as_size(&self) -> Option<IjSize> {
        match self {
            Self::Size(size) => Some(*size),
            _ => None,
        }
    }

    /// The text, if this value is unparsed text.
    pub fn as_text(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(text),
            _ => None,
        }
    }
}

/// Splits like `parseMultiValue` in upstream `uiThemeParser.kt`: on commas,
/// trimmed, empty parts dropped.
pub(crate) fn split_multi_value(text: &str) -> impl Iterator<Item = &str> {
    text.split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
}

fn parse_ints(text: &str) -> Option<Vec<i32>> {
    split_multi_value(text)
        .map(|part| part.parse().ok())
        .collect()
}

/// UI density, IntelliJ's `UIDensity`. Compact mode swaps in every
/// `<key>.compact` value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum IjDensity {
    #[default]
    Default,
    Compact,
}

impl IjDensity {
    /// Whether this is the compact density.
    pub const fn is_compact(self) -> bool {
        matches!(self, Self::Compact)
    }

    /// Picks between a default and a compact value.
    pub const fn pick<T: Copy>(self, default: T, compact: T) -> T {
        match self {
            Self::Default => default,
            Self::Compact => compact,
        }
    }
}

/// The operating system whose `os.*` theme values and scheme attributes are
/// selected while loading.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum IjOs {
    Linux,
    Mac,
    Windows,
}

impl IjOs {
    /// The operating system this binary was built for. Anything that is not
    /// macOS or Windows reads the Linux values, as IntelliJ does.
    pub const fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::Mac
        } else if cfg!(target_os = "windows") {
            Self::Windows
        } else {
            Self::Linux
        }
    }

    /// The key used inside theme JSON objects: `os.linux`, `os.mac`,
    /// `os.windows`.
    pub(crate) const fn theme_key(self) -> &'static str {
        match self {
            Self::Linux => "os.linux",
            Self::Mac => "os.mac",
            Self::Windows => "os.windows",
        }
    }

    /// The attribute used on color scheme options: `linux`, `mac`, `windows`.
    pub(crate) const fn scheme_attribute(self) -> &'static str {
        match self {
            Self::Linux => "linux",
            Self::Mac => "mac",
            Self::Windows => "windows",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_every_hex_form() {
        assert_eq!(
            IjColor::parse_hex("#FFF"),
            Some(IjColor::from_rgb(255, 255, 255))
        );
        assert_eq!(
            IjColor::parse_hex("#1238"),
            Some(IjColor::from_rgba(0x11, 0x22, 0x33, 0x88))
        );
        assert_eq!(
            IjColor::parse_hex("#191A1C"),
            Some(IjColor::from_rgb(0x19, 0x1A, 0x1C))
        );
        assert_eq!(
            IjColor::parse_hex("#191A1C00"),
            Some(IjColor::from_rgba(0x19, 0x1A, 0x1C, 0))
        );
        assert_eq!(
            IjColor::parse_hex("bcbec4"),
            Some(IjColor::from_rgb(0xBC, 0xBE, 0xC4))
        );
        assert_eq!(IjColor::parse_hex("#12345"), None);
        assert_eq!(IjColor::parse_hex("gray-10"), None);
        assert_eq!(IjColor::parse_hex("#é12"), None);
    }

    #[test]
    fn formats_hex_with_alpha_only_when_translucent() {
        assert_eq!(IjColor::from_rgb(0x19, 0x1A, 0x1C).to_hex(), "#191A1C");
        assert_eq!(
            IjColor::from_rgba(0xFF, 0xFF, 0xFF, 0x29).to_hex(),
            "#FFFFFF29"
        );
    }

    #[test]
    fn parses_insets_sizes_and_borders() {
        assert_eq!(
            IjInsets::parse("7, 10,7,8"),
            Some(IjInsets::new(7, 10, 7, 8))
        );
        assert_eq!(IjInsets::parse("7,10,7"), None);
        assert_eq!(IjSize::parse("72,28"), Some(IjSize::new(72, 28)));
        assert_eq!(
            IjBorder::parse("1,1,1,1,#B5B7BD"),
            Some(IjBorder::new(
                IjInsets::uniform(1),
                Some(IjColor::from_rgb(0xB5, 0xB7, 0xBD))
            ))
        );
        assert_eq!(IjBorder::parse("com.intellij.Foo"), None);
    }

    #[test]
    fn blends_translucent_over_opaque() {
        let white_10 = IjColor::from_rgba(255, 255, 255, 0);
        assert_eq!(
            white_10.over(IjColor::from_rgb(1, 2, 3)),
            IjColor::from_rgb(1, 2, 3)
        );
        assert_eq!(
            IjColor::from_rgb(9, 9, 9).over(IjColor::from_rgb(1, 2, 3)),
            IjColor::from_rgb(9, 9, 9)
        );
    }
}
