# Intelicraft

A native, JVM-free IDE whose interface matches the IntelliJ Community "New UI"
(Islands Dark and Islands Light), built in Rust on [GPUI Kit](https://gpui-kit.com).

- **Look:** imported as data from IntelliJ Community's Apache-2.0 themes, color
  schemes, icons and keymaps (`cargo xtask import-ij`), not redrawn by hand.
- **Languages:** tree-sitter and LSP, behind a language-service API ready for
  native engines.
- **Plugins:** WebAssembly components (Wasmtime, Component Model, WIT). IntelliJ
  JVM plugins are not supported.

[**intelicraft.dev**](https://intelicraft.dev) ·
[Plugins](https://intelicraft.dev/plugins) ·
[Publishing a plugin](https://intelicraft.dev/docs/publishing)

Intelicraft is an independent project, not affiliated with or endorsed by
JetBrains.

<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/showcase-terminal-light.png">
  <img alt="Intelicraft on its own repository: a Rust plugin open in the editor and the terminal below, Islands Dark" src="docs/showcase-terminal-dark.png">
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
| Editor | 14 | 4 | 0 | 4 | 73% |
| Code insight | 14 | 2 | 0 | 3 | 79% |
| Navigation | 13 | 0 | 0 | 2 | 87% |
| Refactoring | 7 | 0 | 0 | 3 | 70% |
| Project | 3 | 1 | 0 | 1 | 70% |
| Version control | 12 | 3 | 0 | 2 | 79% |
| Run and debug | 12 | 0 | 0 | 2 | 86% |
| Languages | 12 | 0 | 0 | 3 | 80% |
| Settings | 11 | 4 | 0 | 2 | 76% |
| Plugins | 21 | 0 | 0 | 0 | 100% |
| Marketplace | 11 | 0 | 0 | 1 | 92% |
| Distribution | 4 | 1 | 0 | 3 | 56% |
| **All** | 148 | 18 | 0 | 28 | 81% |
<!-- progress:end -->

The map and table come from [`docs/progress.toml`](docs/progress.toml), a
hand-kept list of features and their status. After editing it, run:

```sh
cargo xtask progress
```

CI runs `cargo xtask progress --check` and fails when the map is stale.

**Latest:** milestone 6 put the marketplace on its own server,
[plugins.intelicraft.dev](https://plugins.intelicraft.dev): a signed index
the editor verifies, install counts, star ratings given on
[intelicraft.dev](https://intelicraft.dev/plugins), and releases listed by
their own CI the moment they are published, with no schedule. Milestone 5
before it made plugins richer: grammars built in CI, plugins without code,
host downloads, per-command permissions and an editable Settings › Keymap.

## Documentation

- [Architecture](docs/architecture.md)
- [Editing and recovery](docs/editing.md)
- [Packaging](docs/packaging.md): the AppImage, the Flatpak and releases
- [Writing plugins](docs/plugins.md), and publishing them to the marketplace
- [Marketplace API](docs/marketplace-api.md): the contract between the
  editor, [the server](https://github.com/InteliCraft/marketplace),
  [the website](https://github.com/InteliCraft/website) and plugin CI
- [Debugger](docs/debugger.md)
- [Terminal](docs/terminal.md)
- [Editor fork gate](docs/editor-fork-gate.md): what the editor does on
  gpui-base as published, and what would need a fork

## Related repositories

| Repository | What it is |
| --- | --- |
| [website](https://github.com/InteliCraft/website) | [intelicraft.dev](https://intelicraft.dev): the landing page, plugin pages and GitHub sign-in for ratings |
| [marketplace](https://github.com/InteliCraft/marketplace) | [plugins.intelicraft.dev](https://plugins.intelicraft.dev): the signed index, counted downloads, publishing from CI and ratings |
| [plugins](https://github.com/InteliCraft/plugins) | The registry of which plugins exist |
| [actions](https://github.com/InteliCraft/actions) | `InteliCraft/actions/publish`, which builds, attests and lists a plugin release |
| [official-plugins](https://github.com/InteliCraft/official-plugins) | Official language and theme plugins |
| [hello-toolwindow](https://github.com/InteliCraft/hello-toolwindow) | A sample plugin |

## Install

On Linux, as a Flatpak, updated with `flatpak update`:

```sh
flatpak install --user https://flatpak.intelicraft.dev/dev.intelicraft.Intelicraft.flatpakref
```

Or as an AppImage from the [latest release](https://github.com/InteliCraft/editor/releases/latest):
on first start it moves into `~/Applications`, adds itself to the app menu
and from then on updates itself. See
[Packaging](docs/packaging.md) for how both are made, and why the Flatpak
runs your tools on the host.

## Building

```sh
cargo run
```

The sample plugins in `plugins/` build for WebAssembly; install them into
your plugins directory with:

```sh
rustup target add wasm32-wasip2
cargo xtask install-plugins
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
