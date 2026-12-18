//! Sample plugin: the action "Hello: Greet" (also in Tools) shows a
//! notification, the "Hello" tool window holds a counter driven by UI
//! events, and Settings › Tools › Hello Tool Window edits the greeting, the
//! counter step and how the greeting reads.

use plugin_sdk::{
    Plugin, PluginContext, UiEvent,
    actions::Action,
    menus::Menu,
    notifications::Notification,
    settings,
    status_bar::Widget,
    tool_windows::{self, Anchor},
    ui,
};

const GREET: &str = "hello-toolwindow.greet";
const TOOL_WINDOW: &str = "hello";
const STATUS: &str = "counter";

struct Hello {
    count: u32,
}

/// The settings `plugin.toml` declares, read fresh each time: the IDE
/// returns the declared default until the user changes a value.
struct Options {
    greeting: String,
    shout: bool,
    step: u32,
    punctuation: String,
}

impl Options {
    fn read() -> Self {
        Self {
            greeting: settings::get_string("greeting").unwrap_or_else(|| "Greetings".into()),
            shout: settings::get_bool("shout").unwrap_or(false),
            step: settings::get_number("step").map_or(1, |step| step as u32),
            punctuation: settings::get_string("punctuation").unwrap_or_else(|| "!".into()),
        }
    }

    fn greeting(&self, count: u32) -> String {
        let greeting = format!(
            "{}{} The counter is at {count}.",
            self.greeting, self.punctuation
        );
        if self.shout {
            greeting.to_uppercase()
        } else {
            greeting
        }
    }
}

impl Hello {
    fn content(&self) -> ui::Node {
        ui::column("root")
            .gap(8)
            .padding(12)
            .child(ui::text("count", format!("Clicked {} times", self.count)))
            .child(
                ui::row("buttons")
                    .gap(8)
                    .child(ui::button("increment", "Increment").primary())
                    .child(ui::button("reset", "Reset")),
            )
    }

    fn refresh(&self) {
        if let Err(error) = tool_windows::set_content(TOOL_WINDOW, self.content()) {
            plugin_sdk::log::error(format!("cannot update the tool window: {error}"));
        }
        if let Err(error) = Widget::new(STATUS, format!("Hello: {}", self.count)).update() {
            plugin_sdk::log::error(format!("cannot update the status widget: {error}"));
        }
    }
}

impl Plugin for Hello {
    fn activate(_context: &PluginContext) -> Result<Self, String> {
        Action::new(GREET, "Hello: Greet")
            .description("Shows a greeting from a WebAssembly plugin")
            .menu(Menu::ToolsMenu)
            .register()?;
        tool_windows::register(
            TOOL_WINDOW,
            "Hello",
            "toolwindows/toolWindowMessages",
            Anchor::Right,
        )?;
        Widget::new(STATUS, "Hello: 0")
            .tooltip("Clicks counted by the Hello plugin")
            .on_click(GREET)
            .register()?;
        let plugin = Self { count: 0 };
        tool_windows::set_content(TOOL_WINDOW, plugin.content())?;
        Ok(plugin)
    }

    fn on_action(&mut self, id: &str) {
        if id == GREET {
            Notification::info("Hello", Options::read().greeting(self.count))
                .action("Greet again", GREET)
                .show();
        }
    }

    fn on_ui_event(&mut self, tool_window_id: &str, node_id: &str, event: UiEvent) {
        if tool_window_id != TOOL_WINDOW || !matches!(event, UiEvent::Clicked) {
            return;
        }
        match node_id {
            "increment" => self.count += Options::read().step,
            "reset" => self.count = 0,
            _ => return,
        }
        self.refresh();
    }

    fn on_settings_changed(&mut self, key: &str, value: Option<&str>) {
        plugin_sdk::log::info(format!(
            "setting {key} is now {}",
            value.unwrap_or("its default")
        ));
    }
}

plugin_sdk::export_plugin!(Hello);
