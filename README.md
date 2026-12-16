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
