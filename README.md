# Intelicraft

A native, JVM-free IDE whose interface matches the IntelliJ Community "New UI"
(Islands Dark and Islands Light), built in Rust on [GPUI Kit](https://gpui-kit.com).

- **Look:** imported as data from IntelliJ Community's Apache-2.0 themes, color
  schemes, icons and keymaps (`cargo xtask import-ij`), not redrawn by hand.
- **Languages:** tree-sitter and LSP, behind a language-service API ready for
  native engines.
- **Plugins:** WebAssembly components (Wasmtime, Component Model, WIT). IntelliJ
  JVM plugins are not supported.

Intelicraft is an independent project, not affiliated with or endorsed by
JetBrains.

<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/showcase-light.png">
  <img alt="Intelicraft with a Rust project open, Islands Dark" src="docs/showcase-dark.png">
</picture>

## Status

Every tile is a unit of work. Solid tiles are built: green works as in
IntelliJ, amber is partly there, orange is in the UI but does nothing yet.
Outlined tiles are planned, coloured by milestone. Hover over a tile to see
what it stands for.

<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/progress-light.svg">
  <img alt="Progress map: what Intelicraft implements and what is planned" src="docs/progress-dark.svg">
</picture>

<!-- progress:start -->
| Area | Done | Partial | Stub | Planned | Progress |
| --- | ---: | ---: | ---: | ---: | ---: |
| Look and shell | 14 | 3 | 0 | 2 | 82% |
| Editor | 12 | 0 | 0 | 10 | 55% |
| Code insight | 14 | 0 | 0 | 3 | 82% |
| Navigation | 13 | 0 | 0 | 2 | 87% |
| Refactoring | 7 | 0 | 0 | 3 | 70% |
| Project | 3 | 1 | 0 | 1 | 70% |
| Version control | 12 | 0 | 0 | 5 | 71% |
| Run and debug | 12 | 0 | 0 | 2 | 86% |
| Languages | 9 | 0 | 0 | 6 | 60% |
| Settings | 11 | 0 | 4 | 2 | 65% |
| Plugins | 19 | 0 | 0 | 0 | 100% |
| Marketplace | 4 | 0 | 0 | 5 | 44% |
| Distribution | 2 | 0 | 0 | 6 | 25% |
| **All** | 132 | 4 | 4 | 47 | 72% |
<!-- progress:end -->

The map and table come from [`docs/progress.toml`](docs/progress.toml), a
hand-kept list of features and their status. After editing it, run:

```sh
cargo xtask progress
```

CI runs `cargo xtask progress --check` and fails when the map is stale.

**Latest:** milestone 5 made plugins richer: grammars built in CI from a
repository and commit, themes, colour schemes, languages and keymaps as
plugins without code, downloads made by the host (language servers),
per-command process permissions, and an editable Settings › Keymap.

**Next:** milestone 6 adds a marketplace server for ratings and download
counts.

## Documentation

- [Architecture](docs/architecture.md)
- [Writing plugins](docs/plugins.md)
- [Debugger](docs/debugger.md)
- [Terminal](docs/terminal.md)

## Building

```sh
cargo run
```

Refresh the imported IntelliJ data (pinned commit in `xtask/src/main.rs`):

```sh
cargo xtask import-ij
```

## License

Intelicraft's own code is licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option. Imported IntelliJ Community data under `assets/ij/` stays
Apache-2.0, and the bundled fonts are OFL-1.1. See [NOTICE](NOTICE) and
`REUSE.toml` for per-file licensing.

Unless you explicitly state otherwise, any contribution intentionally submitted
for inclusion in the work by you, as defined in the Apache-2.0 license, shall be
dual licensed as above, without any additional terms or conditions.
