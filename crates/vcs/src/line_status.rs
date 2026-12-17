//! [`LineStatusTracker`]: the change markers of the active editor, as
//! IntelliJ's `LineStatusTracker` keeps them: the editor's text against the
//! file in `HEAD`, recomputed off the UI thread shortly after each edit.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use editor::{ChangeKind, ChangeMarker, FileEditor, FileEditorEvent};
use gpui_kit::base::input::InputEvent;
use gpui_kit::{AppContext as _, Context, Entity, EntityId, Subscription, Task, WeakEntity};

use crate::git::line_status::{LineChange, LineRange, byte_range, line_ranges, line_starts};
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
                cx.subscribe(&editor, |this, _, event: &FileEditorEvent, cx| {
                    if matches!(event, FileEditorEvent::Loaded) {
                        this.schedule(Duration::ZERO, cx);
                    }
                }),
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
