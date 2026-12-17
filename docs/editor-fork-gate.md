# Editor fork gate: what gpui-base 1.0 can do without a fork

The `editor` crate renders IntelliJ's editor on gpui-base 1.0.0's
`base::input::Editor` element and `EditorState`. This note records which
IntelliJ behaviors the public API supports, which ones the crate builds on
top of it, and which ones need changes inside gpui-base. Nothing here is
forked or vendored.

## Works with the public API

| IntelliJ behavior | How |
| --- | --- |
| Scheme-driven syntax colors | `InputEditorStyle::highlight_styles` takes any `HighlightStyleResolver`; `SchemeHighlightStyles` maps capture and semantic token names to `DEFAULT_*` keys and resolves them in the active `EditorColorScheme`. Foreground, background, bold, italic, underline, wave, and strikeout are all supported. |
| Tree-sitter highlighting with the editor's own parser handle | gpui-component's input adapter is crate-private, so `syntax::SyntaxTree` wraps the public `SyntaxHighlighter` in its own `InputHighlighter` and installs it with `set_highlighter_factory`. Because the editor holds the tree, it can compute breadcrumbs and matched braces. |
| Refined captures (function declaration vs call, Rust numbers) | `LanguageRegistry::register` re-registers a grammar with patterns put in front of its query. The first capture of a node wins. |
| Gutter line numbers (font −1, colors, caret-row number) | `Editor::with_line_number_renderer` with a custom `EditorLineNumberRenderer`. The API is `#[doc(hidden)]` but public. |
| Gutter column order (numbers, line markers, folding) | `gutter_order([...])`. |
| Breakpoint icons | `create_line_decorations_collection` with a `LineDecorationProvider` that has gutter icons. They are painted as one-color masks. |
| **Toggle a breakpoint by clicking the gutter** | Implemented. The wrapper `div` registers `capture_any_mouse_down`. `EditorState::hit_test(position)` returns `InputHitArea::Gutter { column }` and the row. A click on `LineNumbers` or `Icons` toggles the breakpoint and stops propagation, so the caret does not move. Fold-icon clicks still reach the engine. |
| Breakpoints that follow edits | Breakpoints are anchored to offsets, and the `InputEditsEvent` subscription moves them. |
| Fold markers on hover | The engine shows fold icons on hover, on the caret row, and on folded rows. `fold_icon_renderer` draws IntelliJ's `gutter/fold.svg` and `unfold.svg`. |
| Caret row, selection, caret color, indent guides | `InputEditorStyle`. The engine paints guides at fixed opacities of 0.85 and 0.6. `style::unblend` compensates so `INDENT_GUIDE` and `SELECTED_INDENT_GUIDE` come out exact. |
| Diagnostics: wavy underlines per severity | The engine's `DiagnosticSet` and `DiagnosticColors`. When a scheme draws a background instead, as Light's `WARNING_ATTRIBUTES` does, the crate adds it through a `TextDecorationCollection`. |
| Error stripe | `create_overview_ruler_decorations_collection` with `ERROR_STRIPE_COLOR` on the full lane. |
| Inspection widget | An absolutely positioned overlay in the top-right corner of the editor. |
| Matched brace highlight | `TextDecorationCollection` with `MATCHED_BRACE_ATTRIBUTES`. The pair comes from the tree-sitter tree, recomputed when the caret moves. |
| Right margin at column 120 | An overlay `canvas` that reads `text_bounds()` and `line_number_width()` while painting, as the engine documents for page guides. |
| Soft wrap off, whitespace off, tab size 4 | Builder options. |

## Needs a fork (or an upstream change)

| IntelliJ behavior | Why the public API cannot do it | Recommended change |
| --- | --- | --- |
| **2 px caret** (`EditorSettingsExternalizable` line-cursor width) | `blink_cursor::CURSOR_WIDTH` is a private `const` of 1 px. | Add `caret_width: Pixels` to `InputEditorStyle`. This is a small, upstreamable patch. |
| **Breakpoints over line numbers** (New UI default, `UISettingsState.showBreakpointsOverLineNumbers = true`) | Gutter icons always get their own column. A line-number renderer cannot draw an icon, and the line-number lane's x position is private (`element::gutter_column`). | Expose the gutter column geometry (`gutter_column_bounds(column)`) on `EditorState`, or let `LineDecoration` choose `GutterColumn::LineNumbers` as the icon's column. An overlay could compute the lane from `line_number_width()` minus the known widths, but those widths (`FOLD_ICON_HITBOX_WIDTH`, `GUTTER_ICON_SIZE`) are private constants, so it would break silently. |
| Multi-color gutter icons (run markers, implementations) | `LineDecoration::with_gutter_icon` paints an SVG as a one-color mask. | Allow an element (`AnyElement`) or an image source per gutter icon. |
| Semantic token **modifiers** (declaration, static, readonly) | `decode_semantic_tokens` drops modifiers, and the resolver only sees the type name. `highlight::semantic_token_key_with_modifiers` is ready for them. | Pass `type.modifier1.modifier2` names, or `(type, modifiers)`, to the resolver. |
| `BOXED` text effect (search results, some inspections) and `BOLD_DOTTED_LINE` | `HighlightStyle` has no box or dotted underline. A boxed range could use a `RangeDecoration` frame instead. | Add a dotted `UnderlineStyle` in GPUI. For boxes, map to `RangeDecorationStyle::Frame`. |
| Completion, hover, and code-action popups | The popups are rendered by gpui-component's crate-private `Input::render_overlays`. The base `Editor` alone shows none. | Build IntelliJ-style overlays in `ij-ui` from `EditorState`'s public overlay state, or make `render_overlays` public upstream. |
| Background parsing of very large files | The crate parses synchronously. gpui-component's background parse path uses crate-private `SyntaxHighlighter` methods (`apply_background_tree`, `injection_parse_data`). | Make those methods public upstream, or accept the synchronous parse. An incremental reparse costs microseconds. Only the first parse of a very large file blocks. |

## Sticky scroll (sticky lines)

Sticky scroll can be built without a fork, as an overlay:

- The scopes come from the editor's own tree. `SyntaxTree::breadcrumbs`
  already walks the scopes at any offset.
- The geometry is public: `scroll_offset()`, `line_height()`,
  `visible_row_range()`, `row_bounds(row)`, `text_bounds()`, and
  `line_number_width()`.
- The overlay paints the header lines of the scopes that start above the
  viewport. It shapes them with `StyledText`, using styles from
  `SyntaxHighlighter::styles(range, resolver)`, together with their line
  numbers. A click calls `set_cursor_position`.

The remaining gaps are visual, not structural:

- The overlay text must use the same `TextStyle` as the editor. It does, through the shared resolver and font.
- The overlay covers the text, so the engine's mouse handling under it must be blocked, with `occlude()`.

No fork is needed. Recommendation: implement sticky scroll in this crate as
`sticky_lines.rs` once the workspace hosts the editor.

## Recommendation

Do not fork yet. Everything the scene needs works today, except the 2 px
caret and breakpoints over line numbers. Both are one small upstream patch
each: a `caret_width` style field and a public gutter-column geometry
accessor. Propose those upstream. Fork only if they are rejected and the
caret width becomes a visible-diff blocker in `tests/visual`.
