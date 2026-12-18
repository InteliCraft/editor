//! Parameter Info (`ParameterInfo`, Ctrl+P, and on the server's signature
//! help trigger characters): IntelliJ's hint above the call
//! (`ParameterInfoController`, `ParameterInfoComponent`), each signature's
//! parameters with the current one in bold. It follows the caret and the
//! text, and closes on Escape or when the caret leaves the call.

use gpui_kit::base::input::{InputEditsEvent, Rope};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, FontWeight, IntoElement, RenderOnce, SharedString, Window, div};
use ij_assets::UI_FONT_FAMILY;
use ij_theme::{ActiveIjTheme as _, ij_px, ij_px_f};
use lang_api::Capability;
use lsp_types::{
    ParameterInformation, ParameterLabel, SignatureHelp, SignatureHelpContext,
    SignatureHelpTriggerKind, SignatureInformation,
};

use super::FileEditor;
use crate::style::{EditorLook, EditorMetrics};

/// `CodeInsightBundle` "parameter.info.no.parameters".
const NO_PARAMETERS: &str = "<no parameters>";

/// How far back the opening parenthesis of the call is looked for.
const CALL_SCAN_LIMIT: usize = 4096;

/// The hint's content.
pub(super) struct ParameterInfo {
    help: SignatureHelp,
    /// The call's opening parenthesis, where the hint is anchored
    /// (`ParameterInfoController`'s `lbraceOffset`).
    anchor: usize,
}

impl ParameterInfo {
    pub(super) fn anchor(&self) -> usize {
        self.anchor
    }

    pub(super) fn view(&self, look: &EditorLook, _: EditorMetrics, _: &App) -> ParameterInfoView {
        ParameterInfoView {
            signatures: signatures(&self.help),
            active: self.help.active_signature.unwrap_or(0) as usize,
            background: look.background(),
        }
    }
}

/// One signature as shown: its parameters and the current one.
#[derive(Clone, Debug, PartialEq)]
struct Signature {
    parameters: Vec<String>,
    current: Option<usize>,
}

fn parameter_text(signature: &SignatureInformation, parameter: &ParameterInformation) -> String {
    match &parameter.label {
        ParameterLabel::Simple(label) => label.clone(),
        ParameterLabel::LabelOffsets([start, end]) => {
            // UTF-16 offsets into the signature's label.
            let units: Vec<u16> = signature.label.encode_utf16().collect();
            let (start, end) = (*start as usize, (*end as usize).min(units.len()));
            String::from_utf16_lossy(&units[start.min(end)..end])
        }
    }
}

fn signatures(help: &SignatureHelp) -> Vec<Signature> {
    let active = help.active_signature.unwrap_or(0) as usize;
    help.signatures
        .iter()
        .enumerate()
        .map(|(ix, signature)| {
            let parameters: Vec<String> = signature
                .parameters
                .iter()
                .flatten()
                .map(|parameter| parameter_text(signature, parameter))
                .collect();
            // A signature's own active parameter wins over the help's,
            // which is for the active signature.
            let current = signature
                .active_parameter
                .or(if ix == active {
                    help.active_parameter
                } else {
                    None
                })
                .map(|ix| ix as usize)
                .filter(|ix| *ix < parameters.len());
            Signature {
                parameters,
                current,
            }
        })
        .collect()
}

/// The unmatched `(` before `offset`, if the caret is in a call.
fn call_start(text: &Rope, offset: usize) -> Option<usize> {
    let start = offset.saturating_sub(CALL_SCAN_LIMIT);
    let mut start = start.min(text.len());
    while start > 0 && !text.is_char_boundary(start) {
        start -= 1;
    }
    let before = text.slice(start..offset.min(text.len())).to_string();
    let mut depth = 0usize;
    for (ix, ch) in before.char_indices().rev() {
        match ch {
            ')' | ']' => depth += 1,
            '(' | '[' if depth > 0 => depth -= 1,
            '(' => return Some(start + ix),
            ';' | '{' | '}' => return None,
            _ => {}
        }
    }
    None
}

impl FileEditor {
    /// The signatures Parameter Info shows: each one's parameters joined
    /// with ", ", the current parameter in `[` `]`. Empty while it is
    /// closed.
    pub fn parameter_info(&self) -> Vec<String> {
        let Some(info) = &self.insight.parameter_info else {
            return Vec::new();
        };
        signatures(&info.help)
            .into_iter()
            .map(|signature| {
                if signature.parameters.is_empty() {
                    return NO_PARAMETERS.to_owned();
                }
                signature
                    .parameters
                    .iter()
                    .enumerate()
                    .map(|(ix, parameter)| {
                        if Some(ix) == signature.current {
                            format!("[{parameter}]")
                        } else {
                            parameter.clone()
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .collect()
    }

    /// Asks for the signatures at the caret: explicitly (`trigger` `None`),
    /// or because `trigger` was typed.
    pub(super) fn show_parameter_info(
        &mut self,
        trigger: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(request) = self.request(cx) else {
            return;
        };
        if !request.service.supports(Capability::SignatureHelp) {
            return;
        }
        let shown = self.insight.parameter_info.as_ref();
        let context = SignatureHelpContext {
            trigger_kind: match (&trigger, shown) {
                (Some(_), _) => SignatureHelpTriggerKind::TRIGGER_CHARACTER,
                (None, Some(_)) => SignatureHelpTriggerKind::CONTENT_CHANGE,
                (None, None) => SignatureHelpTriggerKind::INVOKED,
            },
            trigger_character: trigger,
            is_retrigger: shown.is_some(),
            active_signature_help: shown.map(|info| info.help.clone()),
        };
        let anchor = call_start(&request.text, request.offset).unwrap_or(request.offset);
        let help =
            request
                .service
                .signature_help(&request.document, request.position, Some(context));
        let offset = request.offset;
        self.insight.parameter_info_task = Some(cx.spawn_in(window, async move |this, cx| {
            let help = help.await;
            let _ = this.update(cx, |this, cx| {
                if this.state.read(cx).cursor() != offset {
                    return; // the caret moved on; its own request follows
                }
                this.insight.parameter_info = match help {
                    Ok(Some(help)) if !help.signatures.is_empty() => {
                        this.insight.caret = Some(offset);
                        Some(ParameterInfo { help, anchor })
                    }
                    _ => None,
                };
                cx.notify();
            });
        }));
    }

    /// A typed trigger character opens the hint; any other edit updates an
    /// open one.
    pub(super) fn parameter_info_on_edits(
        &mut self,
        event: &InputEditsEvent,
        cx: &mut Context<Self>,
    ) {
        let Some((edit, text)) = event.edits().last() else {
            return;
        };
        let typed = text
            .slice(edit.start_byte..edit.new_end_byte.min(text.len()))
            .to_string();
        let trigger = self.lsp.as_ref().and_then(|lsp| {
            let service = lsp.service();
            if !service.supports(Capability::SignatureHelp) || typed.is_empty() {
                return None;
            }
            service
                .signature_help_trigger_characters()
                .into_iter()
                .find(|trigger| !trigger.is_empty() && typed.contains(trigger.as_str()))
        });
        if trigger.is_some() || self.insight.parameter_info.is_some() {
            self.defer_in_window(cx, move |this, window, cx| {
                this.show_parameter_info(trigger, window, cx)
            });
        }
    }

    /// A caret move updates the open hint, which closes once the server
    /// has no signature there.
    pub(super) fn parameter_info_on_caret(&mut self, cx: &mut Context<Self>) {
        if self.insight.parameter_info.is_some() {
            self.defer_in_window(cx, |this, window, cx| {
                if this.insight.parameter_info.is_some() {
                    this.show_parameter_info(None, window, cx)
                }
            });
        }
    }
}

/// The hint: one row per signature, the matched one highlighted when there
/// are several.
#[derive(IntoElement)]
pub(super) struct ParameterInfoView {
    signatures: Vec<Signature>,
    active: usize,
    background: gpui_kit::Hsla,
}

impl RenderOnce for ParameterInfoView {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = *cx.ij_tokens().code_insight();
        let popup = *cx.ij_tokens().popup();
        let insets = tokens.parameter_info_insets();
        let line_gap = ij_px(tokens.parameter_info_line_gap(), cx);
        let side = ij_px(tokens.parameter_info_side_padding(), cx);
        let many = self.signatures.len() > 1;
        let foreground = cx.ij_theme().scheme().default_foreground();
        let rows = self
            .signatures
            .into_iter()
            .enumerate()
            .map(|(ix, signature)| {
                let mut row = div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .py(line_gap)
                    .px(side)
                    .whitespace_nowrap();
                if many && ix == self.active {
                    row = row.bg(tokens.parameter_info_matched_overload_background());
                }
                if signature.parameters.is_empty() {
                    return row.child(NO_PARAMETERS);
                }
                let count = signature.parameters.len();
                row.children(signature.parameters.into_iter().enumerate().map(
                    move |(ix, parameter)| {
                        let current = Some(ix) == signature.current;
                        let text: SharedString = if ix + 1 < count {
                            format!("{parameter}, ").into()
                        } else {
                            parameter.into()
                        };
                        div()
                            .when(current, |this| this.font_weight(FontWeight::BOLD))
                            .when(!current, |this| {
                                this.text_color(tokens.parameter_info_other_foreground())
                            })
                            .child(text)
                    },
                ))
            });
        div().occlude().child(
            div()
                .flex()
                .flex_col()
                .pt(ij_px(insets.top, cx))
                .pb(ij_px(insets.bottom, cx))
                .pl(ij_px(insets.left, cx))
                .pr(ij_px(insets.right, cx))
                .bg(self.background)
                .border(ij_px_f(1., cx))
                .border_color(tokens.parameter_info_border())
                .rounded(ij_px(popup.corner_radius(), cx))
                .shadow_md()
                .font_family(UI_FONT_FAMILY)
                .text_size(ij_px(ij_theme::tokens::UI_FONT_SIZE, cx))
                .when_some(foreground, |this, color| this.text_color(color))
                .children(rows),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_call_starts_at_the_unmatched_parenthesis() {
        let text = Rope::from("fn f() { add(1, g(2), ");
        assert_eq!(call_start(&text, text.len()), Some(12));
        let text = Rope::from("let x = 1; y");
        assert_eq!(call_start(&text, text.len()), None);
    }

    #[test]
    fn label_offsets_pick_the_parameter_from_the_label() {
        let signature = SignatureInformation {
            label: "fn add(a: i32, b: i32) -> i32".to_owned(),
            documentation: None,
            parameters: Some(vec![
                ParameterInformation {
                    label: ParameterLabel::LabelOffsets([7, 13]),
                    documentation: None,
                },
                ParameterInformation {
                    label: ParameterLabel::Simple("b: i32".to_owned()),
                    documentation: None,
                },
            ]),
            active_parameter: None,
        };
        let help = SignatureHelp {
            signatures: vec![signature],
            active_signature: Some(0),
            active_parameter: Some(1),
        };
        assert_eq!(
            signatures(&help),
            [Signature {
                parameters: vec!["a: i32".to_owned(), "b: i32".to_owned()],
                current: Some(1),
            }]
        );
    }
}
