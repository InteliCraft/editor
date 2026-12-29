//! Git for Intelicraft, recreating IntelliJ's Git integration.
//!
//! - [`Repository`]: one working tree's `HEAD`, branches and changed files,
//!   read with gix off the UI thread and refreshed when `.git` or the
//!   working tree changes; writes go through the git CLI ([`git::cli`]) so
//!   hooks, credentials and signing behave as on the command line.
//! - [`VcsSession`]: Git in one project window: the header branch widget
//!   and its popup, the active editor's change markers
//!   ([`LineStatusTracker`]), the Commit and Git tool windows, the diff
//!   viewer ([`DiffView`]), and the VCS actions.
//! - [`project::FileStatuses`] carries the file status colors to the
//!   Project view and editor tabs.
//!
//! Call [`init`] once after `workspace::init`.

mod annotate;
mod branch_dialog;
mod branch_popup;
mod change_popup;
mod commit_message;
mod commit_view;
mod diff_view;
pub mod git;
mod line_status;
mod log_view;
mod merge_dialog;
mod overlay;
mod repository;
mod session;
mod shelf_view;
#[doc(hidden)]
pub mod testing;
mod toolbar;
mod widgets;

pub use annotate::{AnnotationColumns, color_sequence, format_annotation_date, gutter_annotations};
pub use branch_dialog::{BranchDialog, BranchDialogKind};
pub use branch_popup::{BranchAction, BranchPopup, PopupAction, PopupRow};
pub use change_popup::ChangePopup;
pub use commit_message::{CommitMessageRules, set_commit_message_rules};
pub use commit_view::{
    ChangeGroup, ChangeNode, ChangeRow, CheckState, CommitTab, CommitView, CommitViewEvent,
};
pub use diff_view::{DIFF_CONTEXT, DiffLoader, DiffRequest, DiffView};
pub use line_status::{LINE_STATUS_DEBOUNCE, LineStatusEvent, LineStatusTracker, change_markers};
pub use log_view::{DateFilter, GitTab, LOG_PAGE_SIZE, LogView, LogViewEvent, format_date};
pub use repository::{REFRESH_DEBOUNCE, Repository, RepositoryEvent};
pub use session::{COMMIT_TOOL_WINDOW, VCS_TOOL_WINDOW, VcsSession};
pub use shelf_view::{ShelfNode, ShelfView, ShelfViewEvent, ShelveDialog};
pub use widgets::{CheckBox, PushButton, balloon};

/// The right title of a diff of local changes, as IntelliJ names it.
pub const YOUR_VERSION: &str = "Your version";

/// Binds the keys of the branch popup and the log, and registers the VCS
/// actions. Idempotent.
pub fn init(cx: &mut gpui_kit::App) {
    struct Initialized;
    impl gpui_kit::Global for Initialized {}
    if cx.has_global::<Initialized>() {
        return;
    }
    cx.set_global(Initialized);
    use workspace::{NotificationDisplayType, notification_group_ids as groups};
    workspace::register_notification_group(
        groups::VCS_NOTIFICATIONS,
        "VCS Notifications",
        NotificationDisplayType::Balloon,
        cx,
    );
    workspace::register_notification_group(
        groups::VCS_IMPORTANT,
        "VCS Important Messages",
        NotificationDisplayType::StickyBalloon,
        cx,
    );
    branch_popup::bind_keys(cx);
    log_view::bind_keys(cx);
    session::init(cx);
}
