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

## Managing plugins

Settings › Plugins has two tabs:

- **Marketplace** lists the plugins of the registry,
  [`InteliCraft/plugins`](https://github.com/InteliCraft/plugins), from its
  `index.json`. The search field filters by name and description, and takes
  `/tag:<tag>` and `/sortBy:stars|downloads|name|updated` (stars by default:
  a plugin's GitHub stars are its rating). Pre-releases show only when the
  version selector's "Pre-releases" box is ticked.
- **Installed** lists what is on this machine, with Update for the plugins
  that have one, and the development packages separately.

Installing, updating, disabling and uninstalling never need a restart: the
running version is stopped, its package replaced or removed, and the new one
loaded. The gear menu has Install Plugin from Disk… (a `<id>-<version>.zip`
or a package directory), Manage Plugin Repositories… (the index URL) and
Update All.

A download is accepted only when its size and SHA-256 match the index, and
only from the index's host, `github.com`, `objects.githubusercontent.com` and
`release-assets.githubusercontent.com` (checked on every redirect). Archives
are unpacked into `<plugins dir>/.staging/` and must not hold absolute paths,
`..` or links; the finished package replaces `<plugins dir>/<id>/` in one
rename. Releases without a GitHub build attestation show "Unverified build".

The marketplace checks for updates at startup and every 24 hours, and shows
"Plugin updates available" with an Update link; Settings › Plugins and its
Installed tab carry the count. The index is cached with its ETag in
`<cache dir>/intelicraft/marketplace/`. The proxy comes from `HTTPS_PROXY`,
`HTTP_PROXY`, `ALL_PROXY` and `NO_PROXY` until Settings › HTTP Proxy sets it.

### Saved decisions and permissions

`<config dir>/intelicraft/plugin-state.toml` keeps what the user decided:

```toml
[marketplace]
index-url = "https://example.com/index.json"   # only when not the default

[plugins.hello-toolwindow]
enabled = false

[plugins.lang-rust]
process = "granted"   # or "denied"
```

Plugins start enabled unless marked otherwise. A plugin that asks for
`process` starts without it, and a prompt lists what it asks for: Allow
grants it (the plugin restarts with it), Deny keeps it running without. An
update that asks for more than the version it replaces prompts again; Deny
there disables it when the new request is not `process`. Uninstalling forgets
the plugin's entry; its settings and data directory stay.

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
