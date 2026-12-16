//! Intelicraft application shell: bootstraps GPUI Kit and composes feature crates.

use gpui_kit::component::label::Label;
use gpui_kit::*;

struct Shell;

impl Render for Shell {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(Label::new("Intelicraft"))
    }
}

fn main() {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(|cx| {
            gpui_kit::init(cx);
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| cx.new(|_| Shell))
                .detach_and_log_err(cx);
        });
}
