//! The application asset source: IntelliJ icons, bundled fonts and the
//! gpui-kit component icons.

use std::borrow::Cow;

use anyhow::anyhow;
use gpui_kit::{AssetSource, Result, SharedString};
use rust_embed::RustEmbed;

/// Path prefix of the IntelliJ New UI icons.
pub const ICON_PREFIX: &str = "ij/icons/";
/// Path prefix of the bundled fonts, such as `fonts/inter/Inter-Regular.ttf`.
pub const FONT_PREFIX: &str = "fonts/";

#[derive(RustEmbed)]
#[folder = "../../assets/ij/icons/expui"]
#[include = "*.svg"]
struct IconFiles;

#[derive(RustEmbed)]
#[folder = "../../assets/fonts"]
#[include = "*.ttf"]
pub(crate) struct FontFiles;

/// The asset source to pass to `Application::with_assets`.
///
/// Serves, from data embedded in the binary in every build profile:
///
/// - `ij/icons/<category>/<name>[@WxH][_dark].svg`: the IntelliJ New UI icons;
/// - `fonts/<family>/<file>.ttf`: Inter and JetBrains Mono;
/// - everything else from [`gpui_kit::assets::Assets`], which holds the Lucide
///   icons gpui-kit components draw.
///
/// A missing path is an error, as in `gpui_kit::assets::Assets`.
#[derive(Clone, Copy, Debug, Default)]
pub struct IjAssets;

impl AssetSource for IjAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some(name) = path.strip_prefix(ICON_PREFIX) {
            IconFiles::get(name)
                .map(|file| Some(file.data))
                .ok_or_else(|| anyhow!("could not find icon at path \"{path}\""))
        } else if let Some(name) = path.strip_prefix(FONT_PREFIX) {
            FontFiles::get(name)
                .map(|file| Some(file.data))
                .ok_or_else(|| anyhow!("could not find font at path \"{path}\""))
        } else {
            gpui_kit::assets::Assets.load(path)
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let icons = IconFiles::iter().map(|name| format!("{ICON_PREFIX}{name}"));
        let fonts = FontFiles::iter().map(|name| format!("{FONT_PREFIX}{name}"));
        let mut names: Vec<SharedString> = icons
            .chain(fonts)
            .filter(|name| name.starts_with(path))
            .map(SharedString::from)
            .collect();
        names.extend(gpui_kit::assets::Assets.list(path)?);
        Ok(names)
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::{IconName, IconNamed, ThemeMode};

    use super::*;
    use crate::{IconKey, IconSize};

    #[test]
    fn every_icon_constant_resolves_to_an_embedded_file() {
        let sizes = [IconSize::XSmall, IconSize::Small, IconSize::Toolbar];
        let modes = [ThemeMode::Light, ThemeMode::Dark];
        for key in IconKey::all() {
            for size in sizes {
                for mode in modes {
                    let path = key.asset_path(size, mode);
                    let data = IjAssets
                        .load(path)
                        .unwrap_or_else(|err| panic!("{}: {err}", key.name()));
                    assert!(
                        data.is_some_and(|data| data.trim_ascii_start().starts_with(b"<")),
                        "{path}"
                    );
                }
            }
        }
    }

    #[test]
    fn every_embedded_icon_has_a_constant() {
        let listed = IjAssets.list(ICON_PREFIX).unwrap();
        assert!(listed.len() > 1700);
        let resolvable: std::collections::HashSet<&str> = IconKey::all()
            .iter()
            .flat_map(|key| {
                [IconSize::XSmall, IconSize::Small, IconSize::Toolbar]
                    .into_iter()
                    .flat_map(move |size| {
                        [ThemeMode::Light, ThemeMode::Dark].map(|mode| key.asset_path(size, mode))
                    })
            })
            .collect();
        for path in &listed {
            assert!(resolvable.contains(path.as_ref()), "{path} is unreachable");
        }
    }

    #[test]
    fn serves_fonts() {
        let font = IjAssets.load("fonts/inter/Inter-Regular.ttf").unwrap();
        assert!(font.is_some_and(|data| data.len() > 100_000));
        assert!(IjAssets.load("fonts/inter/Missing.ttf").is_err());
    }

    #[test]
    fn falls_back_to_gpui_kit_assets() {
        let path = IconName::ChevronDown.path();
        let svg = IjAssets.load(&path).unwrap().expect("lucide icon");
        assert!(svg.starts_with(b"<svg"));
        assert!(IjAssets.list("icons/").unwrap().contains(&path));
        assert!(IjAssets.load("ij/icons/general/missing.svg").is_err());
    }
}
