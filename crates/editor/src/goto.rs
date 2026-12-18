//! Navigate | Declaration or Usages (Ctrl+B), Implementation(s)
//! (Ctrl+Alt+B), Type Declaration (Ctrl+Shift+B) and Super Method
//! (Ctrl+U), as IntelliJ's `GotoDeclarationAction`,
//! `GotoImplementationAction`, `GotoTypeDeclarationAction` and
//! `GotoSuperAction` do them over a language service.
//!
//! One target opens at once; several open the "Choose …" list popup
//! ([`TargetChooser`]). Every jump goes through [`crate::navigate`], so
//! Back returns. Ctrl+B on a declaration itself shows its usages instead.

use gpui_kit::{AppContext as _, Context, Window};
use lang_api::{Capability, LangFuture, SharedLanguageService};
use lang_lsp::bridge::definition_links;
use lsp_types::{Location, Position, Range};

use crate::popup::{TargetChooser, TargetRow};
use crate::{FileEditor, Place, UsagesMode};

/// Which Go to action runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GotoKind {
    Declaration,
    Implementation,
    TypeDeclaration,
    SuperMethod,
}

impl GotoKind {
    fn from_action(id: &str) -> Option<Self> {
        Some(match id {
            "GotoDeclaration" => Self::Declaration,
            "GotoImplementation" => Self::Implementation,
            "GotoTypeDeclaration" => Self::TypeDeclaration,
            "GotoSuperMethod" => Self::SuperMethod,
            _ => return None,
        })
    }

    /// The chooser's title (`CodeInsightBundle`).
    fn chooser_title(self, symbol: &str, count: usize) -> String {
        match self {
            Self::Declaration => "Choose Declaration".to_owned(),
            Self::Implementation => format!("Choose Implementation of {symbol} ({count} found)"),
            Self::TypeDeclaration => "Choose Type Declaration".to_owned(),
            Self::SuperMethod => format!("Choose super method of {symbol}"),
        }
    }

    /// The service request listing the targets at `position`.
    fn request(
        self,
        service: &SharedLanguageService,
        document: &lang_api::DocumentId,
        position: Position,
    ) -> LangFuture<Vec<Location>> {
        let locations = |response: LangFuture<Option<lsp_types::GotoDefinitionResponse>>| {
            Box::pin(async move {
                Ok(definition_links(response.await?)
                    .into_iter()
                    .map(|link| Location::new(link.target_uri, link.target_selection_range))
                    .collect())
            }) as LangFuture<Vec<Location>>
        };
        match self {
            Self::Declaration => {
                if service.supports(Capability::Definition) {
                    locations(service.definition(document, position))
                } else {
                    locations(service.declaration(document, position))
                }
            }
            Self::Implementation => locations(service.implementation(document, position)),
            Self::TypeDeclaration => locations(service.type_definition(document, position)),
            Self::SuperMethod if service.supports(Capability::TypeHierarchy) => {
                let prepare = service.prepare_type_hierarchy(document, position);
                let service = service.clone();
                Box::pin(async move {
                    let mut targets = Vec::new();
                    for item in prepare.await? {
                        for parent in service.supertypes(item).await? {
                            targets.push(Location::new(parent.uri, parent.selection_range));
                        }
                    }
                    Ok(targets)
                })
            }
            Self::SuperMethod => locations(service.declaration(document, position)),
        }
    }
}

fn contains(range: &Range, position: Position) -> bool {
    range.start <= position && position <= range.end
}

/// The rows of the chooser: each target's file and the code on its line,
/// read from the open editor or the disk.
fn target_rows(targets: &[Location], cx: &gpui_kit::App) -> Vec<TargetRow> {
    targets
        .iter()
        .filter_map(|location| {
            let path = lang_api::uri_to_path(&location.uri)?;
            let line = location.range.start.line;
            let code = match crate::open_editor(&path, cx) {
                Some(editor) => {
                    use gpui_kit::base::input::RopeExt as _;
                    let text = editor.read(cx).editor_state().read(cx).text().clone();
                    if (line as usize) < text.lines_len() {
                        text.slice_line(line as usize).to_string()
                    } else {
                        String::new()
                    }
                }
                None => std::fs::read_to_string(&path)
                    .ok()
                    .and_then(|text| text.lines().nth(line as usize).map(str::to_owned))
                    .unwrap_or_default(),
            };
            Some(TargetRow::new(
                Place {
                    path,
                    position: location.range.start,
                },
                code.trim().to_owned(),
            ))
        })
        .collect()
}

impl FileEditor {
    /// Runs a Go to action at the caret.
    pub(crate) fn run_goto_action(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(kind) = GotoKind::from_action(id) else {
            cx.propagate();
            return;
        };
        let Some((service, document)) = self.language_service_and_document() else {
            cx.propagate();
            return;
        };
        let Some(from) = self.place(cx) else {
            return;
        };
        let request = kind.request(&service, &document, from.position);
        let anchor = {
            let state = self.state.read(cx);
            let cursor = state.cursor();
            state
                .range_to_bounds(&(cursor..cursor))
                .map(|bounds| bounds.bottom_left())
        };
        let symbol = {
            let text = self.state.read(cx).text();
            crate::usages::identifier_at(text, self.state.read(cx).cursor())
                .map(|range| text.slice(range).to_string())
                .unwrap_or_default()
        };
        let own_uri = document.uri().clone();
        cx.spawn_in(window, async move |this, cx| {
            let Ok(mut targets) = request.await else {
                return;
            };
            targets.dedup_by(|a, b| a.uri == b.uri && a.range.start == b.range.start);
            let _ = this.update_in(cx, |this, window, cx| {
                // Ctrl+B on the declaration itself: its usages
                // (`GotoDeclarationOrUsageHandler2`).
                let on_declaration = targets.is_empty()
                    || targets.iter().all(|target| {
                        target.uri == own_uri && contains(&target.range, from.position)
                    });
                if kind == GotoKind::Declaration && on_declaration {
                    this.run_usages_action(UsagesMode::Popup, window, cx);
                    return;
                }
                match targets.as_slice() {
                    [] => {}
                    [target] => {
                        if let Some(path) = lang_api::uri_to_path(&target.uri) {
                            let to = Place {
                                path,
                                position: target.range.start,
                            };
                            let from = from.clone();
                            window.defer(cx, move |window, cx| {
                                crate::navigate(Some(from), &to, window, cx);
                            });
                        }
                    }
                    targets => {
                        let targets = targets.to_vec();
                        let from = from.clone();
                        let position = anchor.unwrap_or_default();
                        // The rows read the open editors, this one too.
                        window.defer(cx, move |window, cx| {
                            let rows = target_rows(&targets, cx);
                            let title = kind.chooser_title(&symbol, rows.len());
                            let chooser =
                                cx.new(|cx| TargetChooser::new(title, rows, Some(from), cx));
                            TargetChooser::open(chooser, position, window, cx);
                        });
                    }
                }
            });
        })
        .detach();
    }
}
