//! [`IjIcon`]: a full-color IntelliJ icon element.

use std::hash::{Hash, Hasher};
use std::sync::Arc;

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{
    App, Asset, AssetSource as _, DevicePixels, ImageCacheError, ImageSource, IntoElement, Pixels,
    RenderImage, RenderOnce, Styled, SvgRenderer, SvgSize, Window, img, size,
};

use crate::assets::IjAssets;
use crate::icon::{IconKey, IconSize};
use crate::palette::{IconPalette, IconPaletteState};

/// Draws an IntelliJ New UI icon in its own colors.
///
/// The icon follows the gpui-kit theme mode (the `_dark` file in dark mode),
/// is recolored by the palette set with
/// [`set_icon_palette`](crate::set_icon_palette), and is
/// [`IconSize::pixels`] large, so it scales with the window's rem size.
///
/// Unlike gpui-kit's `Icon`, which draws a single-color mask, this
/// rasterizes the SVG with its fills and strokes at the window's device pixel
/// size, so it stays sharp at any scale factor.
///
/// ```no_run
/// use ij_assets::{IconSize, IjIcon, icons};
///
/// let toolbar_run = IjIcon::new(icons::run::RUN).size(IconSize::Toolbar);
/// ```
#[derive(IntoElement)]
pub struct IjIcon {
    key: IconKey,
    size: IconSize,
    /// A logical size other than the tier's, for icons whose file is drawn
    /// smaller than 16 (IntelliJ paints an icon at its file's size).
    pixels: Option<Pixels>,
}

/// Shorthand for [`IjIcon::new`].
pub fn ij_icon(key: IconKey) -> IjIcon {
    IjIcon::new(key)
}

impl IjIcon {
    /// A 16px ([`IconSize::Small`]) icon.
    pub fn new(key: IconKey) -> Self {
        Self {
            key,
            size: IconSize::default(),
            pixels: None,
        }
    }

    /// Sets the size tier.
    pub fn size(mut self, size: IconSize) -> Self {
        self.size = size;
        self
    }

    /// Draws the icon `pixels` wide and high (logical pixels, already
    /// scaled): for files drawn at their own, smaller size, such as the
    /// 9×9 `general/projectConfigurable`.
    pub fn pixels(mut self, pixels: Pixels) -> Self {
        self.pixels = Some(pixels);
        self
    }
}

impl RenderOnce for IjIcon {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let mode = cx
            .try_global::<Theme>()
            .map_or(ThemeMode::Light, |theme| theme.mode);
        let logical = match self.pixels {
            Some(pixels) => pixels,
            None => self.size.pixels(window.rem_size()),
        };
        let device = (logical.as_f32() * window.scale_factor()).round().max(1.) as i32;
        let (palette, generation) = cx
            .try_global::<IconPaletteState>()
            .map_or((None, 0), |state| {
                (Some(state.palette.clone()), state.generation)
            });
        let source = RasterSource {
            path: self.key.asset_path(self.size, mode),
            device_size: device,
            palette,
            generation,
        };
        img(ImageSource::Custom(Arc::new(move |window, cx| {
            window.use_asset::<IconRaster>(&source, cx)
        })))
        .size(logical)
        .flex_none()
    }
}

/// What a rasterized icon is cached under: the file, the device size and the
/// palette generation. The palette itself is carried along but not hashed.
#[derive(Clone)]
pub(crate) struct RasterSource {
    pub(crate) path: &'static str,
    pub(crate) device_size: i32,
    pub(crate) palette: Option<Arc<IconPalette>>,
    pub(crate) generation: u64,
}

impl Hash for RasterSource {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.path.hash(state);
        self.device_size.hash(state);
        self.generation.hash(state);
    }
}

/// Loads an icon from the embedded files, applies the palette and rasterizes it.
///
/// Reads [`IjAssets`] directly rather than the application's asset source, so
/// icons draw with any application asset source.
pub(crate) enum IconRaster {}

impl Asset for IconRaster {
    type Source = RasterSource;
    type Output = Result<Arc<RenderImage>, ImageCacheError>;

    fn load(
        source: Self::Source,
        cx: &mut App,
    ) -> impl Future<Output = Self::Output> + Send + 'static {
        rasterize(source, cx.svg_renderer())
    }
}

async fn rasterize(
    source: RasterSource,
    renderer: SvgRenderer,
) -> Result<Arc<RenderImage>, ImageCacheError> {
    let bytes = IjAssets
        .load(source.path)?
        .ok_or_else(|| ImageCacheError::Asset(format!("icon not found: {}", source.path).into()))?;
    let bytes = match &source.palette {
        Some(palette) => palette.patch_svg(&bytes).into_owned(),
        None => bytes.into_owned(),
    };
    let svg = renderer.parse_svg(&bytes)?;
    let device = DevicePixels(source.device_size);
    Ok(renderer.render_parsed(&svg, SvgSize::ExactSize(size(device, device)))?)
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;

    use super::*;
    use crate::icon::icons;

    async fn raster(
        cx: &mut TestAppContext,
        path: &'static str,
        device_size: i32,
        palette: Option<IconPalette>,
    ) -> Arc<RenderImage> {
        let source = RasterSource {
            path,
            device_size,
            palette: palette.map(Arc::new),
            generation: 0,
        };
        let renderer = cx.update(|cx| cx.svg_renderer());
        rasterize(source, renderer).await.expect("icon rasterizes")
    }

    /// The BGRA pixel at the center of the image.
    fn center_pixel(image: &RenderImage) -> [u8; 4] {
        let size = image.size(0);
        let (width, height) = (size.width.0 as usize, size.height.0 as usize);
        let offset = ((height / 2) * width + width / 2) * 4;
        image.as_bytes(0).unwrap()[offset..offset + 4]
            .try_into()
            .unwrap()
    }

    #[gpui_kit::test]
    async fn rasterizes_at_the_device_size(cx: &mut TestAppContext) {
        let path = icons::general::ADD.asset_path(IconSize::Toolbar, ThemeMode::Dark);
        let image = raster(cx, path, 40, None).await;
        assert_eq!(image.size(0), size(DevicePixels(40), DevicePixels(40)));
    }

    #[gpui_kit::test]
    async fn applies_the_palette(cx: &mut TestAppContext) {
        // `actions/stop` fills a square with #FFF7F7 under the center pixel.
        let path = icons::run::STOP.asset_path(IconSize::Small, ThemeMode::Light);
        let plain = raster(cx, path, 32, None).await;
        assert_eq!(center_pixel(&plain), [0xF7, 0xF7, 0xFF, 0xFF]);

        let palette = IconPalette::new().with_color("#fff7f7", "#00FF00").unwrap();
        let patched = raster(cx, path, 32, Some(palette)).await;
        assert_eq!(center_pixel(&patched), [0x00, 0xFF, 0x00, 0xFF]);
    }
}
