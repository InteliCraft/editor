//! Navigation between places in files: Go to Declaration and the other
//! jumps, IntelliJ's Back and Forward (`IdeDocumentHistory`), and Go to Last
//! Edit Location.
//!
//! The editor crate cannot open tabs, so the app installs a
//! [`NavigationHost`] that opens a file in the window's workspace and
//! returns its editor.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::{App, Entity, Global, Window};
use lsp_types::Position;

use crate::FileEditor;

/// How many places Back remembers (`IdeDocumentHistoryImpl`'s back queue).
const HISTORY_LIMIT: usize = 50;

/// A caret position in a file, as an LSP position so that it survives
/// reloading the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub path: PathBuf,
    pub position: Position,
}

type OpenFile = Rc<dyn Fn(&Path, &mut Window, &mut App) -> Option<Entity<FileEditor>>>;

/// Opens a file in the window's editor area, or activates its tab, and
/// returns its editor. Installed by the app.
#[derive(Clone)]
pub struct NavigationHost(OpenFile);

impl Global for NavigationHost {}

/// Install the host that opens files for navigation.
pub fn set_navigation_host(
    cx: &mut App,
    open: impl Fn(&Path, &mut Window, &mut App) -> Option<Entity<FileEditor>> + 'static,
) {
    cx.set_global(NavigationHost(Rc::new(open)));
}

type CurrentPlace = Rc<dyn Fn(&mut Window, &mut App) -> Option<Place>>;

/// The caret of the window's active editor, which a jump from a tool
/// window (Find, Hierarchy) records for Back. Installed by the app.
#[derive(Clone)]
pub struct CurrentPlaceHost(CurrentPlace);

impl Global for CurrentPlaceHost {}

/// Install the lookup of the active editor's caret.
pub fn set_current_place_host(
    cx: &mut App,
    current: impl Fn(&mut Window, &mut App) -> Option<Place> + 'static,
) {
    cx.set_global(CurrentPlaceHost(Rc::new(current)));
}

/// Back and Forward stacks and the last edit location.
#[derive(Default)]
pub struct NavigationHistory {
    back: Vec<Place>,
    forward: Vec<Place>,
    last_edit: Option<Place>,
}

impl Global for NavigationHistory {}

impl NavigationHistory {
    /// Remember `from` before a jump. A new jump clears Forward.
    pub fn push(&mut self, from: Place) {
        if self.back.last() != Some(&from) {
            self.back.push(from);
            if self.back.len() > HISTORY_LIMIT {
                self.back.remove(0);
            }
        }
        self.forward.clear();
    }

    pub fn can_go_back(&self) -> bool {
        !self.back.is_empty()
    }

    pub fn can_go_forward(&self) -> bool {
        !self.forward.is_empty()
    }

    pub fn last_edit(&self) -> Option<&Place> {
        self.last_edit.as_ref()
    }

    pub(crate) fn set_last_edit(&mut self, place: Place) {
        self.last_edit = Some(place);
    }
}

/// Open `place`, moving its editor's caret there once the file is loaded.
/// Returns the editor, or `None` without a host or when the file can't open.
pub fn open_place(place: &Place, window: &mut Window, cx: &mut App) -> Option<Entity<FileEditor>> {
    let host = cx.try_global::<NavigationHost>()?.clone();
    let editor = (host.0)(&place.path, window, cx)?;
    let position = place.position;
    editor.update(cx, |editor, cx| editor.navigate_to_position(position, cx));
    Some(editor)
}

/// Jump from `from` (the caret before the jump; `None` for the active
/// editor's caret) to `to`, recording `from` for Back.
pub fn navigate(
    from: Option<Place>,
    to: &Place,
    window: &mut Window,
    cx: &mut App,
) -> Option<Entity<FileEditor>> {
    let from = from.or_else(|| {
        let host = cx.try_global::<CurrentPlaceHost>()?.clone();
        (host.0)(window, cx)
    });
    if let Some(from) = from.filter(|from| from != to) {
        cx.default_global::<NavigationHistory>().push(from);
    }
    open_place(to, window, cx)
}

/// Back (Ctrl+Alt+Left): return to the place before the last jump. `current`
/// is the caret now, which Forward returns to.
pub fn go_back(current: Option<Place>, window: &mut Window, cx: &mut App) -> bool {
    let history = cx.default_global::<NavigationHistory>();
    let Some(place) = history.back.pop() else {
        return false;
    };
    if let Some(current) = current {
        history.forward.push(current);
    }
    open_place(&place, window, cx).is_some()
}

/// Forward (Ctrl+Alt+Right): undo a Back.
pub fn go_forward(current: Option<Place>, window: &mut Window, cx: &mut App) -> bool {
    let history = cx.default_global::<NavigationHistory>();
    let Some(place) = history.forward.pop() else {
        return false;
    };
    if let Some(current) = current {
        history.back.push(current);
    }
    open_place(&place, window, cx).is_some()
}

/// Go to Last Edit Location (Ctrl+Shift+Backspace).
pub fn go_to_last_edit(current: Option<Place>, window: &mut Window, cx: &mut App) -> bool {
    let Some(place) = cx
        .try_global::<NavigationHistory>()
        .and_then(|history| history.last_edit.clone())
    else {
        return false;
    };
    navigate(current, &place, window, cx).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(line: u32) -> Place {
        Place {
            path: "a.rs".into(),
            position: Position::new(line, 0),
        }
    }

    #[test]
    fn a_new_jump_clears_forward_and_repeats_are_kept_once() {
        let mut history = NavigationHistory::default();
        history.push(place(1));
        history.push(place(1));
        assert_eq!(history.back, [place(1)]);
        history.forward.push(place(9));
        history.push(place(2));
        assert!(!history.can_go_forward());
        assert_eq!(history.back, [place(1), place(2)]);
    }

    #[test]
    fn back_is_bounded() {
        let mut history = NavigationHistory::default();
        for line in 0..(HISTORY_LIMIT as u32 + 5) {
            history.push(place(line));
        }
        assert_eq!(history.back.len(), HISTORY_LIMIT);
        assert_eq!(history.back[0], place(5));
    }
}
