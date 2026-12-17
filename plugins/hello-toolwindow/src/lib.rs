//! Sample plugin: the action "Hello: Greet" shows a notification, and the
//! "Hello" tool window holds a counter driven by UI events.

use plugin_sdk::{
    Plugin, PluginContext, UiEvent,
    actions::Action,
    notifications::Notification,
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
            Notification::info(
                "Hello",
                format!("Greetings! The counter is at {}.", self.count),
            )
            .action("Greet again", GREET)
            .show();
        }
    }

    fn on_ui_event(&mut self, tool_window_id: &str, node_id: &str, event: UiEvent) {
        if tool_window_id != TOOL_WINDOW || !matches!(event, UiEvent::Clicked) {
            return;
        }
        match node_id {
            "increment" => self.count += 1,
            "reset" => self.count = 0,
            _ => return,
        }
        self.refresh();
    }
}

plugin_sdk::export_plugin!(Hello);
