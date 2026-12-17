//! [`LineStatusTracker`]: the change markers of the active editor, as
//! IntelliJ's `LineStatusTracker` keeps them: the editor's text against the
//! file in `HEAD`, recomputed off the UI thread shortly after each edit.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use editor::{ChangeKind, ChangeMarker, FileEditor, FileEditorEvent};
use gpui_kit::base::input::InputEvent;
use gpui_kit::{
    App, AppContext as _, Context, Entity, EntityId, EventEmitter, Pixels, Point, Subscription,
    Task, WeakEntity, Window,
};

use crate::git::line_status::{
    LineChange, LineRange, byte_range, line_ranges, line_starts, lines_text,
};
use crate::git::read;
use crate::{Repository, RepositoryEvent};

/// How long after an edit the ranges are computed again.
pub const LINE_STATUS_DEBOUNCE: Duration = Duration::from_millis(300);

struct Tracked {
    id: EntityId,
    editor: WeakEntity<FileEditor>,
    path: PathBuf,
    _subscriptions: Vec<Subscription>,
}

/// What the tracker reports to its owner.
#[derive(Clone, Debug, PartialEq)]
pub enum LineStatusEvent {
    /// A change marker was clicked: the index of its range in
    /// [`LineStatusTracker::ranges`], and the click's window position,
    /// where IntelliJ opens the change popup.
    MarkerClicked {
        range_ix: usize,
        position: Point<Pixels>,
    },
}

/// Follows one editor at a time (the active one) and keeps its change
/// markers in step with `HEAD`.
pub struct LineStatusTracker {
    repository: Entity<Repository>,
    tracked: Option<Tracked>,
    /// The file as `HEAD` has it; `None` when it is not in `HEAD`.
    base: Option<Arc<str>>,
    ranges: Vec<LineRange>,
    load: Option<Task<()>>,
    compute: Option<Task<()>>,
    _repository: Subscription,
}

impl EventEmitter<LineStatusEvent> for LineStatusTracker {}

impl LineStatusTracker {
    pub fn new(repository: Entity<Repository>, cx: &mut Context<Self>) -> Self {
        let subscription = cx.subscribe(&repository, |this, _, event, cx| {
            // A commit, checkout or rollback moves the base.
            if matches!(
                event,
                RepositoryEvent::HeadChanged | RepositoryEvent::StatusChanged
            ) {
                this.load_base(cx);
            }
        });
        Self {
            repository,
            tracked: None,
            base: None,
            ranges: Vec::new(),
            load: None,
            compute: None,
            _repository: subscription,
        }
    }

    /// The ranges last computed for the tracked editor.
    pub fn ranges(&self) -> &[LineRange] {
        &self.ranges
    }

    /// The tracked editor.
    pub fn editor(&self) -> Option<Entity<FileEditor>> {
        self.tracked.as_ref()?.editor.upgrade()
    }

    /// The range whose marker starts at byte `offset` of `text`.
    fn range_at(&self, text: &str, offset: usize) -> Option<usize> {
        let starts = line_starts(text);
        self.ranges
            .iter()
            .position(|range| byte_range(&starts, range.current()).start == offset)
    }

    /// The `HEAD` text of range `ix`: the lines it replaced.
    pub fn base_text(&self, ix: usize) -> Option<String> {
        let range = self.ranges.get(ix)?;
        Some(lines_text(self.base.as_deref()?, range.base()).to_owned())
    }

    /// The editor's current text.
    pub fn current_text(&self, cx: &App) -> Option<String> {
        let editor = self.editor()?;
        Some(editor.read(cx).editor_state().read(cx).text().to_string())
    }

    /// Rollback of one change (`RollbackLineStatusAction`): puts the `HEAD`
    /// lines of range `ix` back into the editor's buffer, as an edit the
    /// user can undo, then computes the markers again.
    pub fn rollback(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(editor), Some(range), Some(base_text)) = (
            self.editor(),
            self.ranges.get(ix).cloned(),
            self.base_text(ix),
        ) else {
            return;
        };
        let text = editor.read(cx).editor_state().read(cx).text().to_string();
        let starts = line_starts(&text);
        let mut bytes = byte_range(&starts, range.current());
        let mut replacement = base_text;
        // Lines restored after a last line without a newline need one.
        if bytes.start == text.len() && !text.is_empty() && !text.ends_with('\n') {
            replacement.insert(0, '\n');
        }
        // A replaced last line without a newline keeps that ending.
        if bytes.end == text.len() && !text.ends_with('\n') && replacement.ends_with('\n') {
            replacement.pop();
        }
        if bytes.is_empty() && replacement.is_empty() {
            return;
        }
        bytes.end = bytes.end.max(bytes.start);
        editor.update(cx, |editor, cx| editor.select(bytes, cx));
        let state = editor.read(cx).editor_state().clone();
        state.update(cx, |state, cx| state.replace(replacement, window, cx));
        self.schedule(Duration::ZERO, cx);
    }

    /// The file of the tracked editor.
    pub fn tracked_path(&self) -> Option<&std::path::Path> {
        self.tracked.as_ref().map(|tracked| tracked.path.as_path())
    }

    /// The `HEAD` text of the tracked file.
    pub fn base(&self) -> Option<&str> {
        self.base.as_deref()
    }

    /// Tracks `editor` instead of the previous one, whose markers are
    /// cleared.
    pub fn set_editor(&mut self, editor: Option<Entity<FileEditor>>, cx: &mut Context<Self>) {
        let id = editor.as_ref().map(Entity::entity_id);
        if id == self.tracked.as_ref().map(|tracked| tracked.id) {
            return;
        }
        if let Some(old) = self
            .tracked
            .take()
            .and_then(|tracked| tracked.editor.upgrade())
        {
            old.update(cx, |editor, cx| editor.set_change_markers([], cx));
        }
        self.base = None;
        self.ranges.clear();
        self.compute = None;
        let root = self.repository.read(cx).root().to_path_buf();
        self.tracked = editor.and_then(|editor| {
            let path = editor.read(cx).path()?.to_path_buf();
            if !path.starts_with(&root) {
                return None;
            }
            let state = editor.read(cx).editor_state().clone();
            let subscriptions = vec![
                cx.subscribe(&state, |this, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.schedule(LINE_STATUS_DEBOUNCE, cx);
                    }
                }),
                cx.subscribe(
                    &editor,
                    |this, editor, event: &FileEditorEvent, cx| match event {
                        FileEditorEvent::Loaded => this.schedule(Duration::ZERO, cx),
                        FileEditorEvent::ChangeMarkerClicked {
                            range, position, ..
                        } => {
                            let text = editor.read(cx).editor_state().read(cx).text().to_string();
                            if let Some(range_ix) = this.range_at(&text, range.start) {
                                cx.emit(LineStatusEvent::MarkerClicked {
                                    range_ix,
                                    position: *position,
                                });
                            }
                        }
                        _ => {}
                    },
                ),
            ];
            Some(Tracked {
                id: editor.entity_id(),
                editor: editor.downgrade(),
                path,
                _subscriptions: subscriptions,
            })
        });
        self.load_base(cx);
    }

    fn load_base(&mut self, cx: &mut Context<Self>) {
        let Some(tracked) = &self.tracked else {
            return;
        };
        let repository = self.repository.read(cx);
        let Some(relative) = repository.relative(&tracked.path) else {
            return;
        };
        let root = repository.root().to_path_buf();
        self.load = Some(cx.spawn(async move |this, cx| {
            let base = cx
                .background_spawn(async move {
                    read::head_blob(&root, &relative)
                        .ok()
                        .flatten()
                        .map(|bytes| Arc::<str>::from(String::from_utf8_lossy(&bytes).as_ref()))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.base = base;
                this.schedule(Duration::ZERO, cx);
            });
        }));
    }

    fn schedule(&mut self, delay: Duration, cx: &mut Context<Self>) {
        let Some(editor) = self.tracked.as_ref().and_then(|t| t.editor.upgrade()) else {
            return;
        };
        let Some(base) = self.base.clone() else {
            self.ranges.clear();
            editor.update(cx, |editor, cx| editor.set_change_markers([], cx));
            return;
        };
        self.compute = Some(cx.spawn(async move |this, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let text = cx.update(|cx| editor.read(cx).editor_state().read(cx).text().to_string());
            let (ranges, markers) = cx
                .background_spawn(async move {
                    let ranges = line_ranges(&base, &text);
                    let markers = change_markers(&text, &ranges);
                    (ranges, markers)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.ranges = ranges;
                editor.update(cx, |editor, cx| editor.set_change_markers(markers, cx));
                cx.notify();
            });
        }));
    }
}

/// The editor's markers for `ranges` of `text`.
pub fn change_markers(text: &str, ranges: &[LineRange]) -> Vec<ChangeMarker> {
    let starts = line_starts(text);
    ranges
        .iter()
        .map(|range| {
            let kind = match range.kind() {
                LineChange::Added => ChangeKind::Added,
                LineChange::Modified => ChangeKind::Modified,
                LineChange::Deleted => ChangeKind::Deleted,
            };
            ChangeMarker::new(byte_range(&starts, range.current()), kind)
        })
        .collect()
}
