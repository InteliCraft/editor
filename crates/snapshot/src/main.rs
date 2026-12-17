//! Spike: render a view headlessly and save a PNG.

use std::sync::Arc;

use anyhow::Result;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::*;

struct Probe;

impl Render for Probe {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .p_4()
            .gap_2()
            .flex()
            .flex_col()
            .child("Intelicraft headless snapshot — Inter 13")
            .child(
                div()
                    .font_family("JetBrains Mono")
                    .child("fn main() { println!(\"JetBrains Mono\"); }"),
            )
            .child(ij_assets::ij_icon(ij_assets::icons::general::SETTINGS))
    }
}

fn main() -> Result<()> {
    let out = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "snapshot.png".into());
    let text_system = gpui_kit::platform::current_platform(true).text_system();
    let mut cx =
        HeadlessAppContext::with_platform(text_system, Arc::new(ij_assets::IjAssets), || {
            gpui_kit::platform::current_headless_renderer()
        });
    cx.update(|cx| -> Result<()> {
        gpui_kit::init(cx);
        ij_assets::init(cx)?;
        ij_theme::init(cx);
        Ok(())
    })?;
    let window = cx.open_window(size(px(600.), px(200.)), |_, cx| cx.new(|_| Probe))?;
    cx.run_until_parked();
    let image = cx.capture_screenshot(window.into())?;
    image.save(&out)?;
    println!("saved {out} {}x{}", image.width(), image.height());
    Ok(())
}
