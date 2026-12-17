# Intelicraft architecture and contributor rules

Intelicraft re-implements the IntelliJ IDEA Community **New UI** (Islands Dark and
Islands Light) in Rust on **gpui-kit 1.0.0**. It does not use the JVM or load
IntelliJ plugins. Plugins are WebAssembly components. This document lists the
crates and the rules every change, human or agent, must follow.

## Crates (dependencies point downward)

```
app (lib + bin: intelicraft)    composes features: sessions, file tabs, LSP, plugins, search file index
├─ workspace     main frame: header, Islands layout, stripes, tool windows, editor tabs, status bar
├─ project       VFS, project model, Project tool window
├─ editor        IjEditor on gpui-base EditorState: scheme styling, gutter, breadcrumbs
├─ search        Search Everywhere / Find Action
├─ settings      Settings dialog
├─ welcome       Home frame (IntelliJ IDEA Home)
├─ code-views    Structure and Problems tool windows
├─ terminal      Terminal tool window and ConsoleView on libghostty-vt (needs `cargo xtask setup-zig`)
├─ vcs           Git: gix reads, git CLI writes, Commit and Git tool windows, branch popup, diff tab
├─ run           run configurations, Run tool window, test results, gutter run markers
├─ process       child processes and ptys (shared by lang-lsp, terminal, vcs, run)
├─ plugin-host   Wasmtime component host (WIT in /wit)
├─ lang-lsp      LSP client → editor providers
├─ lang-api      LanguageService / SymbolIndex traits (PSI-ready seam)
├─ ij-ui         IntelliJ-look reusable components (no product logic)
├─ plugin-ui     renders plugin tool windows, status widgets, balloons
├─ actions       ActionRegistry, RunAction{id}, IntelliJ keymap import
├─ ij-theme      IntelliJ theme/scheme loader and tokens
└─ ij-assets     IjAssets AssetSource, IconKey constants, IjIcon, fonts
snapshot (bin)   headless renderer: scenes → PNG (tests/visual)
xtask            import-ij, visual-diff
```

Feature crates never depend on each other's views. They communicate through
`actions` (string action ids), `lang-api` traits, and GPUI events.

## Pixel and color rule (the most important one)

The gpui-kit coding guides forbid raw `px(..)`, hex, `rgb`, and `hsla` in
application code. Every IntelliJ metric and color lives in **`ij-theme`**.

- Read tokens with `use ij_theme::ActiveIjTheme as _;`, then
  `cx.ij_tokens().main_toolbar()`, `.tool_window()`, `.editor_tabs()`,
  `.island()`, `.status_bar()`, `.list()`, `.tree()`, `.popup()`, `.button()`,
  `.action_button()`, `.tooltip()`, `.separator()`, `.scrollbar()`,
  `.notification()`, `.editor()`, and so on. Check `crates/ij-theme/src/tokens.rs`
  for the real reader names.
- Token metrics are **unscaled JBUI integers**. Convert them with
  `ij_theme::ij_px(v, cx)` or `ij_px_f`. The only conversion for corner arcs is
  `ij_theme::ij_radius(arc, cx)`: IntelliJ `*arc` values are diameters, so the
  radius is half. `*_corner_radius` tokens are already radii, so use `ij_px`
  for them.
- If a value you need is missing, add a token to `ij-theme`, resolved from the
  theme JSON with an upstream default and a comment citing the upstream source.
  Never hard-code the value at the call site.
- In Islands Light, the gpui-kit `background` is the dialog grey. Paint tool
  windows from `tool_window().background()`, the editor from the editor
  scheme, and the frame from `main_window()`.

## Icons and fonts

- Use `ij_assets::ij_icon(ij_assets::icons::<folder>::<NAME>)` and
  `IjIcon::new(key).size(IconSize::Toolbar)` (20px) for multi-color IntelliJ
  icons. These are compile-time constants generated from `assets/ij/icons/expui`.
- Fonts: `ij_assets::UI_FONT_FAMILY` ("Inter") and `EDITOR_FONT_FAMILY`
  ("JetBrains Mono"). The theme already sets both.

## Upstream reference

The pinned IntelliJ Community checkout is fetched lazily. Read any upstream file
with:

```sh
git -C .cache/intellij-community show HEAD:<path>
```

Useful paths:

- `platform/util/ui/src/com/intellij/util/ui/JBUI.java`
- `platform/platform-impl/src/com/intellij/openapi/wm/impl/` (headers, stripes, status bar)
- `platform/platform-impl/src/com/intellij/openapi/application/impl/islands/`
- `platform/platform-impl/src/com/intellij/toolWindow/`
- `platform/jewel/`: JetBrains' own standalone New UI in Compose. It is the
  closest reference for how components should look and behave.

Never copy JetBrains names, logos, splash art, or EULA text. The product is
"Intelicraft".

## gpui-kit rules

Read `.claude/skills/gpui-kit/SKILL.md` and
`.claude/skills/gpui-kit/references/coding-guides.md` (the sections relevant
to your change). Never invent an API. Check the real signature in
`~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/{gpui-kit-1.0.0,gpui-component-1.0.0,gpui-base-1.0.0,gpui-0.3.0}`.

- Stable, domain-derived `ElementId`s. Never use list indexes.
- No `pub` fields across crate seams.
- Spell out `Context`.

## Visual verification

`cargo run -p snapshot -- <scene> <out.png>` renders a scene headlessly with
real fonts and the active theme. It works on Linux without a display. The gpui
`driver` cannot take screenshots on Linux, so use `snapshot` instead. Look at
the PNG before you report a visual change as finished.

## Process rules for agents

- Do not spawn sub-agents or forks.
- Never write shell polling loops (`while pgrep …; sleep`). Run long commands in
  the foreground, or in the background and wait for their completion
  notification.
- Touch only the crates you were assigned, plus `Cargo.lock`. To add a crate,
  only create its directory: the workspace already globs `crates/*`.
- Do not commit. The lead reviews and commits.
- Check only your own crates: `cargo test -p <crate>`,
  `cargo clippy -p <crate> --all-targets -- -D warnings`, and
  `cargo fmt -p <crate>`.
- New dependencies need a permissive licence (MIT, Apache-2.0, BSD, ISC, Zlib,
  MPL-2.0). New crates use `version/edition/license/publish.workspace = true`.
