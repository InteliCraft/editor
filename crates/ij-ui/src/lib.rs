//! IntelliJ New UI components for Intelicraft.
//!
//! Reusable, product-free building blocks that look like IntelliJ IDEA's New
//! UI in the Islands Dark and Islands Light themes. Every pixel and color
//! comes from [`ij_theme`] tokens; icons come from [`ij_assets`].
//!
//! | Component | What it is |
//! | --- | --- |
//! | [`ActionButton`] | A square icon button of a toolbar or a tool window header. |
//! | [`PushButton`], [`CheckBox`] | Dialog buttons and check boxes. |
//! | [`ToolbarButton`] | A main toolbar button: icon only, or a widget with icon, text and chevron. |
//! | [`StripeButton`] | A tool window button on the left or right stripe. |
//! | [`ToolWindowHeader`] | The title bar of a tool window. |
//! | [`EditorTab`], [`EditorTabStrip`] | Editor tabs and their scrolling strip. |
//! | [`EmptyState`], [`EmptyStateLine`] | The text of an empty tool window, list or tree. |
//! | [`Island`], [`IslandsFrame`] | The rounded areas of the Islands layout. |
//! | [`ListRow`], [`TreeRow`], [`RowTextStyle`] | List and tree rows and their text styles. |
//! | [`LazyTree`], [`TreeState`], [`TreeDelegate`] | A virtualized tree with lazily loaded children. |
//! | [`JbPopup`], [`PopupList`], [`PopupListRow`] | Popup surfaces and their rows. |
//! | [`IjMenu`], [`MenuItem`], [`open_context_menu`] | Swing popup menus: the main menu's and context menus. |
//! | [`open_anchored_popup`] | A lightweight popup at a point of the window. |
//! | [`SearchField`] | A search text field around a gpui-kit `Input`. |
//! | [`Separator`] | A horizontal or vertical line. |
//! | [`StatusBarWidget`] | A text or icon segment of the status bar. |
//! | [`IjTooltip`] | A help tooltip with an optional shortcut. |
//!
//! Call [`init`] once after `gpui_kit::init`, `ij_theme::init` and
//! `actions::init`: it binds the tree's and the menus' keys.
//!
//! # Static states
//!
//! Hover and pressed looks normally follow the pointer. Buttons also take a
//! [`Highlight`] that pins one of them, as IntelliJ does while a button's
//! popup is open; previews use it to show every state at once.

mod action_button;
mod appearance;
mod controls;
mod editor_tab;
mod empty_state;
mod island;
mod link_label;
mod menu;
mod overlay;
mod popup;
mod popup_menu;
mod row;
mod search_field;
mod separator;
mod status_bar;
mod stripe_button;
mod style;
mod tool_window_header;
mod toolbar_button;
mod tooltip;
mod tree;

pub use action_button::ActionButton;
pub use appearance::{AppearanceOption, AppearanceOptions};
pub use controls::{CheckBox, OnOffButton, PushButton};
pub use editor_tab::{EditorTab, EditorTabStrip};
pub use empty_state::{EmptyState, EmptyStateLine, shortcut_text};
pub use island::{Island, IslandKind, IslandsFrame, island_insets};
pub use link_label::LinkLabel;
pub use overlay::open_anchored_popup;
pub use popup::{JbPopup, PopupList, PopupListRow};
pub use popup_menu::{
    IjMenu, MenuBarStep, MenuItem, MenuKind, MenuLayer, is_context_menu_open, open_context_menu,
    open_context_menu_entity,
};
pub use row::{ListRow, RowTextStyle, TreeRow, tree_renderer_offset};
pub use search_field::SearchField;
pub use separator::Separator;
pub use status_bar::StatusBarWidget;
pub use stripe_button::{StripeButton, StripeSide};
pub use style::{Highlight, label_baseline_padding};
pub use tool_window_header::{HeaderTab, TOOL_WINDOW_GROUP, ToolWindowHeader};
pub use toolbar_button::ToolbarButton;
pub use tooltip::IjTooltip;
pub use tree::{LazyTree, TreeDelegate, TreeEvent, TreeNode, TreeState};

/// Binds the keys of [`LazyTree`] and [`IjMenu`] and installs the context
/// menu layer for windows opened from now on.
pub fn init(cx: &mut gpui_kit::App) {
    tree::init(cx);
    popup_menu::init(cx);
}
