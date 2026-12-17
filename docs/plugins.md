# Plugins in the application

Intelicraft loads WebAssembly component plugins at startup. A plugin package
is a directory holding a `plugin.toml` manifest and the component it names
(`component = "plugin.wasm"`).

## Where plugins are loaded from

| Source | Meaning |
| --- | --- |
| `<data dir>/intelicraft/plugins/<id>/` | Installed plugins. On Linux the data directory is `~/.local/share`. Every subdirectory with a `plugin.toml` is a package. |
| `--plugins-dev <DIR>` (repeatable) | One package directory outside the plugins directory, for development. |
| `INTELICRAFT_PLUGINS_DEV` | More development package directories, separated like `PATH`. |

Discovery and activation are scheduled right after startup, so the first
window is built before any plugin loads. Each plugin then compiles and runs
on its own thread. Tool windows, status bar widgets and notifications appear
in every project window; language servers a plugin registers are started for
files of their language.

## Installing the sample plugins

```sh
rustup target add wasm32-wasip2   # once
cargo xtask install-plugins       # builds and installs hello-toolwindow and lang-rust
```

`--dest DIR` installs somewhere else; naming packages
(`cargo xtask install-plugins hello-toolwindow`) installs only those.

### By hand

The same, step by step:

```sh
rustup target add wasm32-wasip2
cargo build --release --target wasm32-wasip2 --manifest-path plugins/Cargo.toml

dest=~/.local/share/intelicraft/plugins/hello-toolwindow
mkdir -p "$dest"
cp plugins/hello-toolwindow/plugin.toml "$dest/plugin.toml"
cp plugins/target/wasm32-wasip2/release/hello_toolwindow.wasm "$dest/plugin.wasm"
```

Start `intelicraft <project>`: a "Hello" button appears on the right stripe
and a counter widget in the status bar.

To run a package without installing it, lay out the same two files in any
directory and pass it with `--plugins-dev`:

```sh
cargo run -p intelicraft -- --plugins-dev /path/to/hello-toolwindow <project>
```

## Limits

- A grammar a plugin registers makes its files known as that language, but
  the editor highlights only with the grammars built into gpui-component.
- The plugin host has one project root: the project opened most recently.
