//! The bundled Inter and JetBrains Mono typefaces.

use gpui_kit::App;

use crate::assets::FontFiles;

/// Family name of the UI font, as in the font files' name table.
pub const UI_FONT_FAMILY: &str = "Inter";
/// Family name of the editor font, as in the font files' name table.
pub const EDITOR_FONT_FAMILY: &str = "JetBrains Mono";

/// Adds every bundled Inter and JetBrains Mono face to the text system.
///
/// Call once at startup, before the first window renders text in them. The
/// font data is embedded in the binary and borrowed, not copied.
pub fn register_fonts(cx: &App) -> anyhow::Result<()> {
    let fonts = FontFiles::iter()
        .filter_map(|name| FontFiles::get(&name))
        .map(|file| file.data)
        .collect();
    cx.text_system().add_fonts(fonts)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The typographic family (name ID 16), falling back to the family (ID 1).
    fn family_name(data: &[u8]) -> String {
        let face = ttf_parser::Face::parse(data, 0).expect("valid font");
        let names = face.names();
        let find = |id| {
            names
                .into_iter()
                .filter(|name| name.name_id == id && name.is_unicode())
                .find_map(|name| name.to_string())
        };
        find(ttf_parser::name_id::TYPOGRAPHIC_FAMILY)
            .or_else(|| find(ttf_parser::name_id::FAMILY))
            .expect("family name")
    }

    #[test]
    fn family_constants_match_the_font_files() {
        let mut inter = 0;
        let mut mono = 0;
        for name in FontFiles::iter() {
            let file = FontFiles::get(&name).unwrap();
            let family = family_name(&file.data);
            if name.starts_with("inter/") {
                assert_eq!(family, UI_FONT_FAMILY, "{name}");
                inter += 1;
            } else if name.starts_with("jetbrains-mono/") {
                assert_eq!(family, EDITOR_FONT_FAMILY, "{name}");
                mono += 1;
            } else {
                panic!("unexpected font {name}");
            }
        }
        assert_eq!((inter, mono), (18, 16));
    }
}
