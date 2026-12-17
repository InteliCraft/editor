//! GPUI context tests: fonts, the component icon resolver, palettes and the
//! icon element in a window.

use gpui_kit::component::{IconName, IconNamed, resolve_icon_path};
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    AppContext, Bounds, Context, IntoElement, ParentElement, Render, Styled, TestAppContext,
    Window, WindowBounds, WindowOptions, div, px, size,
};
use ij_assets::{
    IconPalette, IconSize, icon_palette, icons, ij_icon, install_icon_resolver, register_fonts,
    set_icon_palette,
};

#[gpui_kit::test]
fn registers_fonts(cx: &mut TestAppContext) {
    cx.update(|cx| register_fonts(cx).expect("fonts load"));
}

#[gpui_kit::test]
fn redirects_component_icons(cx: &mut TestAppContext) {
    cx.update(|cx| {
        install_icon_resolver(cx);
        assert_eq!(
            resolve_icon_path(IconName::ChevronDown.path(), cx),
            "ij/icons/general/chevronDown.svg"
        );
        let loader = IconName::Loader.path();
        assert_eq!(resolve_icon_path(loader.clone(), cx), loader);
    });
}

#[gpui_kit::test]
fn sets_the_palette_once(cx: &mut TestAppContext) {
    cx.update(|cx| {
        assert!(icon_palette(cx).is_none());
        set_icon_palette(cx, IconPalette::new());
        assert!(icon_palette(cx).is_none(), "an empty palette is a no-op");

        let palette = IconPalette::new().with_color("#CED0D6", "#FFFFFF").unwrap();
        set_icon_palette(cx, palette.clone());
        assert_eq!(icon_palette(cx), Some(&palette));
    });
}

struct Toolbar;

impl Render for Toolbar {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .child(ij_icon(icons::general::ADD))
            .child(ij_icon(icons::run::RUN).size(IconSize::Toolbar))
    }
}

#[gpui_kit::test]
async fn draws_icons_in_a_window(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (handle, _) = cx
        .update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        Default::default(),
                        size(px(200.), px(100.)),
                    ))),
                    ..Default::default()
                },
                cx,
                |_, cx| cx.new(|_| Toolbar),
            )
        })
        .await
        .expect("open test window");
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
    })
    .unwrap();
}
