//! Intelicraft application shell: bootstraps GPUI Kit and composes feature crates.

use anyhow::Result;
use gpui_kit::component::label::Label;
use gpui_kit::*;

struct Shell;

impl Render for Shell {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .on_action(actions::handle_run_action)
            .child(Label::new("Intelicraft"))
    }
}

/// Initialize the foundation layers in dependency order: GPUI Kit first, then
/// assets (fonts, icon remap), the IntelliJ theme, and actions with the
/// platform keymap.
fn init(cx: &mut App) -> Result<()> {
    gpui_kit::init(cx);
    ij_assets::init(cx)?;
    ij_theme::init(cx);
    actions::init(cx);
    let keymap = actions::KeymapLibrary::bundled()?.resolve(actions::LINUX_DEFAULT_KEYMAP)?;
    actions::install_keymap(&keymap, cx);
    Ok(())
}

fn main() {
    gpui_kit::application()
        .with_assets(ij_assets::IjAssets)
        .run(|cx| {
            if let Err(error) = init(cx) {
                eprintln!("intelicraft: failed to initialize: {error:#}");
                cx.quit();
                return;
            }
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| cx.new(|_| Shell))
                .detach_and_log_err(cx);
        });
}
