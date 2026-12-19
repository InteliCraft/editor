# Editor fork gate: what gpui-base 1.0 can do without a fork

The `editor` crate renders IntelliJ's editor on gpui-base 1.0.0's
`base::input::Editor` element and `EditorState`. This note records which
IntelliJ behaviors the public API supports and which ones the crate builds on
top of it. It also records how the gaps that first looked like they needed a
fork were closed without one. Nothing here is forked or vendored.

## Works with the public API

| IntelliJ behavior | How |
| --- | --- |
| Scheme-driven syntax colors | `InputEditorStyle::highlight_styles` takes any `HighlightStyleResolver`; `SchemeHighlightStyles` maps capture and semantic token names to `DEFAULT_*` keys and resolves them in the active `EditorColorScheme`. Foreground, background, bold, italic, underline, wave, and strikeout are all supported. |
| Tree-sitter highlighting with the editor's own parser handle | gpui-component's input adapter is crate-private, so `syntax::SyntaxTree` wraps the public `SyntaxHighlighter` in its own `InputHighlighter` and installs it with `set_highlighter_factory`. Because the editor holds the tree, it can compute breadcrumbs and matched braces. |
| Refined captures (function declaration vs call, Rust numbers) | `LanguageRegistry::register` re-registers a grammar with patterns put in front of its query. The first capture of a node wins. |
| Grammars that plugins ship as WebAssembly | `LanguageRegistry::register` takes a `GrammarConfig` built at runtime, and `register_parser_factory` supplies the parser for it (gpui-component 1.0 added it for dynamically loaded grammars). The `tree-sitter` crate's `wasm` feature loads the grammar into a `WasmStore`; the factory gives each parser its own store, sharing the compiled module through the `Language` (`wasm_grammar.rs`). That feature links Wasmtime 48 through `wasmtime-c-api-impl`, beside the plugin host's Wasmtime 51: the two coexist in one binary (Wasmtime versions its C symbols), at the cost of a second Wasmtime build. The registry has no unregister, so removing a grammar re-registers the name as plain text and turns its factory off. |
| Gutter line numbers (font −1, colors, caret-row number) | `Editor::with_line_number_renderer` with a custom `EditorLineNumberRenderer`. The API is `#[doc(hidden)]` but public. |
| Gutter column order (numbers, line markers, folding) | `gutter_order([...])`. |
| Breakpoint and line marker icons | Full color, drawn by the editor over the engine's gutter (`gutter.rs`, see below). The engine's icon column stays reserved by a `LineDecorationProvider` that returns no icons. |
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

## Resolved without a fork

Each gap the first version of this note listed was rechecked against the
gpui-base 1.0.0 source. All of them can be built on the public API, from
overlays that read the engine's current-frame layout, so nothing is vendored.
`crates/editor-core` does not exist, and REUSE.toml and NOTICE have no fork
entry.

The overlays are siblings painted after the engine's `Editor` element.
Their prepaint runs after the engine's prepaint, so they read the geometry of
the frame being drawn: `input_bounds()`, `line_number_width()`,
`row_bounds(row)`, and `range_to_bounds(range)`.

| IntelliJ behavior | How it is built | Where |
| --- | --- | --- |
| **2 px caret** | IntelliJ's line caret is `editor.caret.width` wide, 2 by default (`registry.properties`, read through `EditorUtil.getDefaultCaretWidth` into `EditorSettingsState.myLineCursorWidth`). It is as tall as the font metrics (ascent plus descent), centered in the line (`EditorView`, without `fullLineHeightCursor`). It moves one device pixel left when it is wider than 1px (`EditorCaretPainter.paintCaret`). The editor paints this caret itself, at every selection head, clipped to the text area, and blinks it every 500 ms (`BLINKING_RANGE`). Edits and caret moves restart the blink. The engine's own 1px caret gets `CARET_COLOR` with the smallest positive alpha: an alpha of zero would read as "unset" in `InputEditorStyle::resolved` and fall back to the text color. | `caret.rs`, tokens `code_editor().caret_width()` and `caret_blink_period_ms()` |
| **Multi-color gutter icons** | The engine paints gutter icons as masks, so it gets none. `LineMarkerArea` only reserves the column. A canvas places `IjIcon`s, the ij-assets SVGs rasterized in their own colors, at `row_bounds(row)`. `FileEditor::set_line_markers` adds run markers and other icons. | `gutter.rs` |
| **Breakpoints over line numbers** | `gutter_order` puts the numbers in the outermost lane. That lane therefore starts at `input_bounds().origin.x`. Its width is what the editor's own `EditorLineNumberRenderer::measure_line_numbers` returned, which the renderer records (`LineNumberLane`). No private constant is involved. The breakpoint is right-aligned in the lane (`EditorGutterComponentImpl`, `Alignment.LINE_NUMBERS`), and the renderer draws that row's number transparent. Clicks on the numbers still toggle breakpoints. | `gutter.rs`, `style.rs` |
| **Semantic token modifiers** | The engine resolves a token by its legend name alone. `lang_lsp`'s provider therefore expands the server legend: each entry is a type plus a subset of the modifiers that change IntelliJ's colors (`declaration`, `definition`, `static`, `readonly`, `global`, `mutable`, `documentation`, `defaultLibrary`). It rewrites each token's type index to match, so the resolver sees `lsp:function+declaration`. `SchemeHighlightStyles` maps such names with `semantic_token_key_with_modifiers`. | `lang-lsp/src/bridge.rs`, `highlight.rs` |
| **Completion, documentation and intention popups** | The engine keeps the popup state public: `completion_menu_state()`, `code_action_menu_state()`, `hover_popover()`. It routes Up, Down, Enter and Escape to `set_overlay_action_handler` while a menu is open, and exposes `insert_completion`, `perform_code_action`, `show_completions` and `show_hover`. Only gpui-component's renderer is private. `popup/` mirrors the state, and draws IntelliJ's lookup, intention list and documentation popup in a deferred canvas anchored with `range_to_bounds`. | `popup/` |

Popup behavior:

- **Completion.** It opens when typing triggers the provider, and on
  `CodeCompletion` (Ctrl+Space). The items use the editor font and the node
  icon of their kind. Typed characters are matched at word starts
  (`CamelHumpMatcher`) and painted in `CompletionPopup.matchForeground`. The
  tail text (`labelDetails.detail`) and the right-aligned type text
  (`labelDetails.description`, else `detail`) are grayed. The list shows at
  most 11 rows (`maxLookupListHeight`), and its item text lines up with the
  word being completed (`textIndent`). Up and Down move the selection and wrap
  around. Enter inserts the item. Tab replaces the rest of the identifier
  (`EditorChooseLookupItemReplace`). Escape closes the list. The engine binds
  Tab to indenting, so `FileEditor` captures `IndentInline` while the list
  shows. A click inserts an item.
- **Documentation.** `QuickJavaDoc` (Ctrl+Q) shows it at once. When the
  pointer rests on a symbol, it shows after IntelliJ's 500 ms tooltip delay:
  the engine's 150 ms request delay, then the rest. The leading fenced code
  blocks are the definition, in the editor font with the scheme's highlighting.
  The rest is markdown in the UI font, on `DOCUMENTATION_COLOR`, with the
  `DocumentationHtmlUtil` paddings and widths.
- **Intentions.** `ShowIntentionActions` (Alt+Enter) dispatches the engine's
  `ToggleCodeActions`. The list is a `JbPopup` with quick fixes marked by
  `quickfixBulb` and other intentions by `intentionBulb`. Enter applies the
  action's edit. When the caret has rested for 300 ms
  (`AUTOREPARSE_DELAY_DEFAULT`), the editor asks the code action providers.
  If they offer actions, it shows the light bulb at the start of the caret
  line, or on the line above when the indent is too narrow
  (`IntentionHintComponent.getPositionMultiLine`). Clicking the bulb opens the
  list.

The `editor-popups` snapshot scene shows the completion list and the
documentation popup.

## Tree-sitter queries of plugins (API 0.3)

A language's `brackets.scm`, `indents.scm`, `outline.scm`, `folds.scm` and
`injections.scm` (`queries.rs`) were checked against gpui-base 1.0.0 and
gpui-component 1.0.0. None needs a fork: the editor owns the tree
(`SyntaxTree`), so it runs four of the queries itself, and the highlighter
takes the fifth.

| Query | What the engine accepts | How it is wired |
| --- | --- | --- |
| `brackets.scm` | Nothing: the engine has no bracket query. Its `set_language_config` takes literal `BracketPair`s and `AutoClosingPair`s per grammar name. | The matched brace highlight already came from the editor's tree; with a query, the `@open`/`@close` pair at the caret replaces the built-in `()`, `[]`, `{}` walk. A language's declared `brackets` go to `set_language_config`, so they close automatically and are skipped over when typed. |
| `indents.scm` | Nothing: `IndentationRules` are regular expressions over the line, and Enter otherwise copies the line's indent or indents after a `BracketPair` opener. | `FileEditor` captures the engine's `Enter` action before the engine sees it, asks the query on its own tree, and inserts the newline and indent as one edit (`apply_text_edit`, one undo step). With a completion or intention list open, several carets or a selection, the engine's Enter runs unchanged. |
| `outline.scm` | Not an engine concern. | `FileEditor::outline_symbols` nests the `@item`s into `DocumentSymbol`s. Structure shows them when there is no language server, or it gives no symbols; the breadcrumbs use the items enclosing the caret. |
| `folds.scm` | `InputHighlighter::fold_ranges` and `fold_ranges_for_edit` return the candidates; the editor's highlighter wrapper implements them. | With a query, the multi-row `@fold` nodes are the candidates instead of every multi-row named node. |
| `injections.scm` | `GrammarConfig::injections`: gpui-component's `SyntaxHighlighter` parses injection layers from `@injection.content` with `@injection.language` or `#set! injection.language`, and `injection.combined`. | The query is put into the grammar's `GrammarConfig` by registering the grammar again. The injected language must be a grammar in the registry (bundled or a plugin's). |

Limits of the engine, recorded so that nobody looks for them again:

- **Indent is computed on Enter only.** The engine has no hook for the
  indent of a pasted block or of a typed closing token, so `@end` does not
  outdent a line as it is typed, and Reformat is the language server's.
- **Injected text is highlighted, nothing more.** The editor's own tree is
  the outer grammar's: outline, folds, brackets and indents do not see
  inside an injection, and Comment with Line Comment uses the outer
  language's tokens there. The highlighter keeps its injection layers
  private (`injection_parse_data`).
- **Captures of the injected grammar are named as that grammar names
  them.** They resolve through the same `SchemeHighlightStyles`, so there
  is no per-language override inside an injection.
- **The registry cannot unregister.** Taking a grammar's injections or the
  grammar itself away registers the name again (without injections, or as
  plain text). `set_language_config` has no removal either: a removed
  language's bracket pairs stay under its grammar name, which nothing
  uses once the grammar is plain text.
- **Auto-closing follows `auto_close_before`.** A declared pair closes
  only before whitespace, the end of the text or one of `;:.,=}])>` (the
  engine's default set); the manifest cannot change the set.

## Still open

| IntelliJ behavior | Why | What would close it |
| --- | --- | --- |
| Signature help (parameter info, Ctrl+P) | `LanguageService` has no `signature_help` request, and the engine has no provider for it. | Add `signature_help` and `Capability::SignatureHelp` to `lang-api`, then add a popup like the documentation popup. No engine change is needed. |
| The completion list's bottom hint ("advertiser") and the documentation popup's toolbar and location footer | Product copy and actions are not implemented. | Presentation only. |
| `BOXED` text effect and `BOLD_DOTTED_LINE` | `HighlightStyle` has no box or dotted underline. | Add a dotted `UnderlineStyle` in GPUI. For boxes, map to `RangeDecorationStyle::Frame`. |
| Background parsing of very large files | The crate parses synchronously. gpui-component's background parse path uses crate-private `SyntaxHighlighter` methods (`apply_background_tree`, `injection_parse_data`). | Make those methods public upstream, or accept the synchronous parse. |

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

Do not fork. Every listed gap is built on the public API. Vendoring the input
module would mean about 53,000 lines that depend on crate-private parts of
gpui-base: `scroll_bounce`, `overscroll`, `touch_selection`, `state_style`,
`a11y_disabled`, `highlighter`, `global_state`, and the input action
namespace and key bindings. That is too much to carry for a caret width.
Two small upstream patches would still remove the remaining workarounds:

- a `caret_width` field on `InputEditorStyle`, which would drop the editor's
  own caret painter;
- an explicit "no caret" color, so the engine's caret is not hidden through a
  near-zero alpha.
