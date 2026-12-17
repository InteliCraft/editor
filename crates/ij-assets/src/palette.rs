//! Theme recoloring of icon SVGs, following IntelliJ's `ColorPalette`.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use anyhow::{Context as _, bail};
use gpui_kit::{App, Global};

/// A color replacement map applied to icon SVGs before they are drawn.
///
/// This is the resolved form of a theme's `"icons": {"ColorPalette": {...}}`:
/// keys and values are hex colors, with palette names (`Actions.Grey`) and
/// named theme colors (`icon-default-stroke`) already resolved by the theme
/// layer. Patching follows IntelliJ's `newSvgPatcher`:
///
/// - only `fill` and `stroke` attributes are patched, never `style` or
///   `stop-color`;
/// - a color matches when it is the same hex color, ignoring case; `#abc`
///   expands to `#aabbcc` and color names such as `white` never match;
/// - a `#rrggbbaa` key matches only a color whose `fill-opacity` or
///   `stroke-opacity` gives that alpha, and wins over the `#rrggbb` key;
/// - the replacement's alpha replaces the opacity attribute, which is removed
///   when the replacement is opaque.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IconPalette {
    colors: HashMap<String, Replacement>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Replacement {
    /// `#rrggbb`, lowercase.
    rgb: String,
    alpha: u8,
}

impl IconPalette {
    /// An empty palette, which leaves icons unchanged.
    pub fn new() -> Self {
        Self::default()
    }

    /// Replaces the color `from` (`#rgb`, `#rrggbb` or `#rrggbbaa`) with `to`
    /// (`#rgb`, `#rrggbb` or `#rrggbbaa`).
    pub fn insert(&mut self, from: &str, to: &str) -> anyhow::Result<()> {
        let key =
            canonical_key(from).with_context(|| format!("invalid icon palette color {from:?}"))?;
        let (rgb, alpha) =
            parse_color(to).with_context(|| format!("invalid icon palette color {to:?}"))?;
        self.colors.insert(key, Replacement { rgb, alpha });
        Ok(())
    }

    /// Builder form of [`IconPalette::insert`].
    pub fn with_color(mut self, from: &str, to: &str) -> anyhow::Result<Self> {
        self.insert(from, to)?;
        Ok(self)
    }

    /// Whether the palette has no replacements.
    pub fn is_empty(&self) -> bool {
        self.colors.is_empty()
    }

    /// The number of replacements.
    pub fn len(&self) -> usize {
        self.colors.len()
    }

    /// Returns `svg` with the palette applied. Borrows the input when nothing
    /// matches or when it is not UTF-8.
    pub fn patch_svg<'a>(&self, svg: &'a [u8]) -> Cow<'a, [u8]> {
        if self.is_empty() {
            return Cow::Borrowed(svg);
        }
        let Ok(text) = std::str::from_utf8(svg) else {
            return Cow::Borrowed(svg);
        };
        match self.patch_text(text) {
            Some(patched) => Cow::Owned(patched.into_bytes()),
            None => Cow::Borrowed(svg),
        }
    }

    fn patch_text(&self, text: &str) -> Option<String> {
        let mut out = String::new();
        let mut copied = 0;
        let mut cursor = 0;
        while let Some(offset) = text[cursor..].find('<') {
            let start = cursor + offset;
            let rest = &text[start..];
            let end = if rest.starts_with("<!--") {
                rest.find("-->").map(|ix| start + ix + 3)
            } else if rest.starts_with("<![CDATA[") {
                rest.find("]]>").map(|ix| start + ix + 3)
            } else if rest.starts_with("<?") {
                rest.find("?>").map(|ix| start + ix + 2)
            } else if rest.starts_with("</") || rest.starts_with("<!") {
                rest.find('>').map(|ix| start + ix + 1)
            } else {
                let tag = parse_tag(text, start)?;
                let end = tag.end;
                if let Some(patched) = self.patch_tag(&tag) {
                    out.push_str(&text[copied..start]);
                    out.push_str(&patched);
                    copied = end;
                }
                Some(end)
            };
            let Some(end) = end else { break };
            cursor = end;
        }
        if copied == 0 {
            return None;
        }
        out.push_str(&text[copied..]);
        Some(out)
    }

    /// Returns the rewritten tag when a `fill` or `stroke` matched.
    fn patch_tag(&self, tag: &Tag<'_>) -> Option<String> {
        let mut attributes: Vec<(String, String)> = tag
            .attributes
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect();
        let mut changed = false;
        for name in ["fill", "stroke"] {
            changed |= self.patch_attribute(&mut attributes, name);
        }
        if !changed {
            return None;
        }
        let mut out = format!("<{}", tag.name);
        for (name, value) in &attributes {
            out.push(' ');
            out.push_str(name);
            out.push_str("=\"");
            out.push_str(&value.replace('"', "&quot;"));
            out.push('"');
        }
        out.push_str(if tag.self_closing { "/>" } else { ">" });
        Some(out)
    }

    fn patch_attribute(&self, attributes: &mut Vec<(String, String)>, name: &str) -> bool {
        let Some(color_ix) = attributes.iter().position(|(attr, _)| attr == name) else {
            return false;
        };
        let opacity_name = format!("{name}-opacity");
        let opacity_ix = attributes
            .iter()
            .position(|(attr, _)| *attr == opacity_name);
        let alpha = opacity_ix
            .and_then(|ix| attributes[ix].1.trim().parse::<f32>().ok())
            .map_or(255, |opacity| (255. * opacity).ceil().clamp(0., 255.) as u8);

        let Some(color) = canonical_rgb(&attributes[color_ix].1) else {
            return false;
        };
        let replacement = (alpha != 255)
            .then(|| self.colors.get(&format!("{color}{alpha:02x}")))
            .flatten()
            .or_else(|| self.colors.get(&color));
        let Some(replacement) = replacement else {
            return false;
        };

        attributes[color_ix].1.clone_from(&replacement.rgb);
        match (opacity_ix, replacement.alpha) {
            (Some(ix), 255) => {
                attributes.remove(ix);
            }
            (Some(ix), alpha) => attributes[ix].1 = format_opacity(alpha),
            (None, 255) => {}
            (None, alpha) => attributes.push((opacity_name, format_opacity(alpha))),
        }
        true
    }
}

fn format_opacity(alpha: u8) -> String {
    format!("{}", f32::from(alpha) / 255.)
}

/// An element start tag found in SVG text.
struct Tag<'a> {
    name: &'a str,
    attributes: Vec<(&'a str, &'a str)>,
    self_closing: bool,
    /// Byte offset just past the closing `>`.
    end: usize,
}

/// Parses the start tag at `start` (which holds `<`). `None` when malformed.
fn parse_tag(text: &str, start: usize) -> Option<Tag<'_>> {
    let bytes = text.as_bytes();
    let is_name_end = |byte: u8| byte.is_ascii_whitespace() || matches!(byte, b'>' | b'/' | b'=');
    let mut ix = start + 1;
    let name_start = ix;
    while ix < bytes.len() && !is_name_end(bytes[ix]) {
        ix += 1;
    }
    let name = &text[name_start..ix];
    if name.is_empty() {
        return None;
    }
    let mut attributes = Vec::new();
    loop {
        while ix < bytes.len() && bytes[ix].is_ascii_whitespace() {
            ix += 1;
        }
        match bytes.get(ix)? {
            b'>' => {
                return Some(Tag {
                    name,
                    attributes,
                    self_closing: false,
                    end: ix + 1,
                });
            }
            b'/' if bytes.get(ix + 1) == Some(&b'>') => {
                return Some(Tag {
                    name,
                    attributes,
                    self_closing: true,
                    end: ix + 2,
                });
            }
            _ => {}
        }
        let attr_start = ix;
        while ix < bytes.len() && !is_name_end(bytes[ix]) {
            ix += 1;
        }
        let attr = &text[attr_start..ix];
        if attr.is_empty() {
            return None;
        }
        while ix < bytes.len() && bytes[ix].is_ascii_whitespace() {
            ix += 1;
        }
        if bytes.get(ix) != Some(&b'=') {
            return None;
        }
        ix += 1;
        while ix < bytes.len() && bytes[ix].is_ascii_whitespace() {
            ix += 1;
        }
        let quote = *bytes.get(ix)?;
        if quote != b'"' && quote != b'\'' {
            return None;
        }
        let value_start = ix + 1;
        let value_end = value_start + text[value_start..].find(quote as char)?;
        attributes.push((attr, &text[value_start..value_end]));
        ix = value_end + 1;
    }
}

fn hex_digits(color: &str) -> Option<&str> {
    let digits = color.trim().strip_prefix('#')?;
    digits
        .bytes()
        .all(|byte| byte.is_ascii_hexdigit())
        .then_some(digits)
}

fn expand_short(digits: &str) -> String {
    digits.chars().flat_map(|ch| [ch, ch]).collect()
}

/// `#rrggbb` for an SVG color attribute, or `None` when it is not hex.
fn canonical_rgb(color: &str) -> Option<String> {
    let digits = hex_digits(color)?.to_ascii_lowercase();
    match digits.len() {
        3 => Some(format!("#{}", expand_short(&digits))),
        6 => Some(format!("#{digits}")),
        _ => None,
    }
}

/// A palette key: `#rrggbb`, or `#rrggbbaa` for an alpha-specific match.
fn canonical_key(color: &str) -> anyhow::Result<String> {
    let digits = hex_digits(color)
        .context("expected a #hex color")?
        .to_ascii_lowercase();
    match digits.len() {
        3 => Ok(format!("#{}", expand_short(&digits))),
        6 | 8 => Ok(format!("#{digits}")),
        _ => bail!("expected 3, 6 or 8 hex digits"),
    }
}

/// `(#rrggbb, alpha)` for a replacement color.
fn parse_color(color: &str) -> anyhow::Result<(String, u8)> {
    let digits = hex_digits(color)
        .context("expected a #hex color")?
        .to_ascii_lowercase();
    match digits.len() {
        3 => Ok((format!("#{}", expand_short(&digits)), 255)),
        6 => Ok((format!("#{digits}"), 255)),
        8 => Ok((
            format!("#{}", &digits[..6]),
            u8::from_str_radix(&digits[6..], 16)?,
        )),
        _ => bail!("expected 3, 6 or 8 hex digits"),
    }
}

/// The palette in effect for [`IjIcon`](crate::IjIcon), with a generation
/// that changes whenever the palette does so cached rasters are not reused.
pub(crate) struct IconPaletteState {
    pub(crate) palette: Arc<IconPalette>,
    pub(crate) generation: u64,
}

impl Global for IconPaletteState {}

/// Sets the palette that [`IjIcon`](crate::IjIcon) applies to every icon it
/// draws and refreshes open windows. Setting an equal palette does nothing.
///
/// Rasters drawn with the previous palette stay in GPUI's asset cache; theme
/// switches are rare enough that this is not reclaimed.
pub fn set_icon_palette(cx: &mut App, palette: IconPalette) {
    let generation = match cx.try_global::<IconPaletteState>() {
        Some(state) if *state.palette == palette => return,
        Some(state) => state.generation + 1,
        None if palette.is_empty() => return,
        None => 1,
    };
    cx.set_global(IconPaletteState {
        palette: Arc::new(palette),
        generation,
    });
    cx.refresh_windows();
}

/// The palette set with [`set_icon_palette`], if any.
pub fn icon_palette(cx: &App) -> Option<&IconPalette> {
    cx.try_global::<IconPaletteState>()
        .map(|state| state.palette.as_ref())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn patch(palette: &IconPalette, svg: &str) -> String {
        String::from_utf8(palette.patch_svg(svg.as_bytes()).into_owned()).unwrap()
    }

    #[test]
    fn replaces_fill_and_stroke_ignoring_case() {
        let palette = IconPalette::new().with_color("#6C707E", "#CED0D6").unwrap();
        let svg = r##"<svg fill="none"><path d="M1 1" fill="#6c707e"/><circle stroke="#6C707E" r="1"></circle></svg>"##;
        assert_eq!(
            patch(&palette, svg),
            r##"<svg fill="none"><path d="M1 1" fill="#ced0d6"/><circle stroke="#ced0d6" r="1"></circle></svg>"##
        );
    }

    #[test]
    fn matches_only_exact_colors() {
        let palette = IconPalette::new().with_color("#6C707E", "#000").unwrap();
        let svg = r##"<svg><path fill="#6C707F"/><path fill="white"/><path stop-color="#6C707E"/><path style="fill:#6C707E"/><path data-fill="#6C707E"/></svg>"##;
        assert!(matches!(
            palette.patch_svg(svg.as_bytes()),
            Cow::Borrowed(_)
        ));
    }

    #[test]
    fn expands_short_hex() {
        let palette = IconPalette::new().with_color("#FFF", "#123456").unwrap();
        assert_eq!(
            patch(&palette, r##"<path fill="#fff"/><path fill="#ffffff"/>"##),
            r##"<path fill="#123456"/><path fill="#123456"/>"##
        );
    }

    #[test]
    fn applies_and_removes_opacity() {
        let palette = IconPalette::new()
            .with_color("#6C707E", "#FFFFFF80")
            .unwrap()
            .with_color("#3574F0", "#000000")
            .unwrap();
        assert_eq!(
            patch(&palette, r##"<path fill="#6C707E"/>"##),
            r##"<path fill="#ffffff" fill-opacity="0.5019608"/>"##
        );
        assert_eq!(
            patch(&palette, r##"<path fill-opacity="0.5" fill="#3574F0"/>"##),
            r##"<path fill="#000000"/>"##
        );
    }

    #[test]
    fn prefers_alpha_specific_keys() {
        let palette = IconPalette::new()
            .with_color("#6C707E", "#111111")
            .unwrap()
            .with_color("#6C707E80", "#222222")
            .unwrap();
        assert_eq!(
            patch(&palette, r##"<path fill="#6C707E" fill-opacity="0.5"/>"##),
            r##"<path fill="#222222"/>"##
        );
        assert_eq!(
            patch(&palette, r##"<path fill="#6C707E" fill-opacity="0.3"/>"##),
            r##"<path fill="#111111"/>"##
        );
    }

    #[test]
    fn leaves_comments_and_unpatched_markup_verbatim() {
        let palette = IconPalette::new().with_color("#6C707E", "#000000").unwrap();
        let svg = "<!-- fill=\"#6C707E\" -->\n<svg width=\"16\"  height=\"16\">\n<path   fill=\"#6C707E\"/>\n</svg>\n";
        assert_eq!(
            patch(&palette, svg),
            "<!-- fill=\"#6C707E\" -->\n<svg width=\"16\"  height=\"16\">\n<path fill=\"#000000\"/>\n</svg>\n"
        );
    }

    #[test]
    fn rejects_invalid_colors() {
        let mut palette = IconPalette::new();
        assert!(palette.insert("Actions.Grey", "#000").is_err());
        assert!(palette.insert("#000", "icon-default-stroke").is_err());
        assert!(palette.insert("#12345", "#000").is_err());
        assert!(palette.is_empty());
    }
}
