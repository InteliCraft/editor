//! Renders an Intelicraft scene headlessly and saves it as a PNG.
//!
//! ```sh
//! cargo run -p snapshot -- <scene> <out.png> [--theme dark|light] [--size WxH] [--scale N]
//! cargo run -p snapshot -- --list
//! ```
//!
//! Text is shaped by the platform text system with the bundled Inter and
//! JetBrains Mono, so it measures as in the application. The headless window
//! renders at scale factor 2 by default, the scale the visual references in
//! `tests/visual` are captured at; `--scale 1` renders one device pixel per
//! logical pixel. Scenes live in [`scenes`].

mod app_scene;
mod code_views_scene;
mod debug_scene;
mod editor_scene;
mod find_scene;
mod git_extras_scene;
mod plugins_scene;
mod popups_scene;
mod project_scene;
mod refactoring_scene;
mod run_console_scene;
mod scenes;
mod scratch;
mod search_scene;
mod services_scene;
mod settings_scene;
mod showcase;
mod terminal_scene;
mod vcs_scene;
mod welcome_scene;
mod workspace_scene;

use std::sync::Arc;

use anyhow::{Context as _, Result, bail};
use gpui_kit::{AppContext as _, HeadlessAppContext, px, size};
use ij_theme::IjThemeKind;

struct Options {
    scene: String,
    out: String,
    theme: IjThemeKind,
    size: Option<(f32, f32)>,
    scale: Option<f32>,
}

const USAGE: &str = "usage: snapshot <scene> <out.png> [--theme dark|light] [--size WxH] [--scale N]\n       snapshot --list";

fn parse_args() -> Result<Option<Options>> {
    let mut args = std::env::args().skip(1);
    let mut positional = Vec::new();
    let mut theme = IjThemeKind::IslandsDark;
    let mut window_size = None;
    let mut scale = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--list" => {
                for scene in scenes::SCENES {
                    let (width, height) = scene.size();
                    println!("{:<12} {width}x{height}  {}", scene.name(), scene.about());
                }
                return Ok(None);
            }
            "--theme" => {
                theme = match args.next().as_deref() {
                    Some("dark") => IjThemeKind::IslandsDark,
                    Some("light") => IjThemeKind::IslandsLight,
                    other => bail!("--theme takes dark or light, got {other:?}"),
                }
            }
            "--size" => {
                let value = args.next().context("--size needs WxH")?;
                let (width, height) = value
                    .split_once('x')
                    .with_context(|| format!("--size {value}: expected WxH"))?;
                window_size = Some((width.parse()?, height.parse()?));
            }
            "--scale" => {
                let value = args.next().context("--scale needs a number")?;
                scale = Some(value.parse()?);
            }
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(None);
            }
            flag if flag.starts_with("--") => bail!("unknown option {flag}\n{USAGE}"),
            _ => positional.push(arg),
        }
    }
    let [scene, out] = <[String; 2]>::try_from(positional)
        .map_err(|_| anyhow::anyhow!("expected a scene and an output path\n{USAGE}"))?;
    Ok(Some(Options {
        scene,
        out,
        theme,
        size: window_size,
        scale,
    }))
}

fn main() -> Result<()> {
    let Some(options) = parse_args()? else {
        return Ok(());
    };
    // Declared before the application, so it drops after it: the scenes'
    // per-run directories go once nothing uses them.
    let _scratch = scratch::Cleanup;
    let scene = scenes::find(&options.scene).with_context(|| {
        let names: Vec<_> = scenes::SCENES.iter().map(|scene| scene.name()).collect();
        format!(
            "unknown scene {:?}; scenes: {}",
            options.scene,
            names.join(", ")
        )
    })?;
    let (width, height) = options.size.unwrap_or_else(|| {
        let (width, height) = scene.size();
        (width as f32, height as f32)
    });

    let text_system = gpui_kit::platform::current_platform(true).text_system();
    let mut cx =
        HeadlessAppContext::with_platform(text_system, Arc::new(ij_assets::IjAssets), || {
            gpui_kit::platform::current_headless_renderer()
        });
    cx.update(|cx| -> Result<()> {
        gpui_kit::init(cx);
        ij_assets::init(cx)?;
        ij_theme::init(cx);
        ij_theme::set_active(options.theme, cx);
        actions::init(cx);
        ij_ui::init(cx);
        // The keymap supplies the shortcuts that tooltips and the empty
        // editor area show.
        let keymap = actions::KeymapLibrary::bundled()?.resolve(actions::LINUX_DEFAULT_KEYMAP)?;
        actions::install_keymap(&keymap, cx);
        workspace::init(cx);
        Ok(())
    })?;
    let window = cx.open_window(size(px(width), px(height)), |window, cx| {
        let view = scene.build(window, cx);
        cx.new(|cx| gpui_kit::base::Root::new(view, window, cx))
    })?;
    if let Some(scale) = options.scale {
        cx.simulate_window_scale_factor_change(window.into(), scale);
    }
    // Icons rasterize on the background executor; let them land, then draw
    // the frame that shows them.
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, _| window.refresh())?;
    cx.run_until_parked();
    if let Some(after_draw) = scene.after_draw() {
        cx.update_window(window.into(), |_, window, cx| after_draw(window, cx))?;
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, _| window.refresh())?;
        cx.run_until_parked();
    }
    let image = cx.capture_screenshot(window.into())?;
    image.save(&options.out)?;
    println!(
        "saved {} ({}, {}x{})",
        options.out,
        scene.name(),
        image.width(),
        image.height()
    );
    Ok(())
}
