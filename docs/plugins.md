# Plugins in the application

Intelicraft loads plugins at startup. A plugin package is a directory
holding a `plugin.toml` manifest and, for a plugin with code, the
WebAssembly component it names (`component = "plugin.wasm"`). A plugin
without code (API 0.3) only declares languages, themes and color schemes in
its manifest; it loads without Wasmtime.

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
cargo xtask install-plugins       # builds and installs hello-toolwindow, lang-rust, lang-xml and theme-dusk
```

| Sample | Shows |
| --- | --- |
| `hello-toolwindow` | An action in Tools, a notification, a tool window, a status bar widget and a settings page. |
| `lang-rust` | A language server (rust-analyzer). |
| `lang-xml` | XML highlighting from a tree-sitter grammar compiled to WebAssembly, with outline, bracket, fold and indent queries. |
| `theme-dusk` | A plugin without code: one `.theme.json` and one `.icls`. `install-plugins` copies it without building anything. |

`test-probe` and `compat-v01` are fixtures of the plugin-host tests.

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

Start `intelicraft <project>`: a "Hello" button appears on the right stripe,
a counter widget in the status bar, "Hello: Greet" at the end of the main
menu's Tools menu, and Settings › Tools › Hello Tool Window.

A package may hold more than these two files: `lang-xml` ships
`grammar/tree-sitter-xml.wasm` and `grammar/highlights.scm` next to its
component, and `install-plugins` copies the package's directories along.

To run a package without installing it, lay out the same two files in any
directory and pass it with `--plugins-dev`:

```sh
cargo run -p intelicraft -- --plugins-dev /path/to/hello-toolwindow <project>
```

## Writing a plugin

A plugin is a Cargo package with `crate-type = ["cdylib"]`, built for
`wasm32-wasip2` against `crates/plugin-sdk`, and a `plugin.toml`. The
samples in `plugins/` are complete examples.

```rust
use plugin_sdk::{Plugin, PluginContext, actions::Action, menus::Menu, notifications::Notification};

struct Hello;

impl Plugin for Hello {
    fn activate(_context: &PluginContext) -> Result<Self, String> {
        Action::new("hello.greet", "Hello: Greet")
            .menu(Menu::ToolsMenu)
            .register()?;
        Ok(Self)
    }

    fn on_action(&mut self, id: &str) {
        if id == "hello.greet" {
            Notification::info("Hello", "Hello from WebAssembly").show();
        }
    }
}

plugin_sdk::export_plugin!(Hello);
```

### API versions

The WIT package in `/wit`, `intelicraft:plugin`, is the plugin API; its
version is the API version, now **0.2**. A manifest names the version the
plugin was built against (`api = "0.2"`), and the host loads it when the
major version matches and the minor is not newer than its own. New minor
versions only add, and the host keeps running components built against
older ones: it links the frozen 0.1 WIT (`crates/plugin-host/wit/0.1`) next
to 0.2 and picks the bindings by the plugin export a component has.

API 0.2 added the `[settings]` schema, editor events, menu contributions and
`root = "plugin"`. A 0.1 plugin keeps working unchanged; it just cannot use
those. The SDK always builds for the newest API.

### The manifest

```toml
id = "hello-toolwindow"          # lowercase letters, digits, - _ .
name = "Hello Tool Window"
version = "0.2.0"
description = "Sample plugin."
authors = ["Intelicraft contributors"]
license = "MIT OR Apache-2.0"
component = "plugin.wasm"
api = "0.2"

[capabilities]
editor = "read"                  # "none" (default), "read" or "write"
process = false                  # the user must also allow it
network = false                  # never granted

[[capabilities.fs]]
root = "project"                 # "project", "data" or "plugin"
access = "read"                  # "read" or "read-write"
```

The directory roots a plugin can ask for:

| `root` | Directory | Guest path |
| --- | --- | --- |
| `project` | The open project. | `/project` |
| `data` | `<data dir>/intelicraft/plugin-data/<id>/`, the plugin's own, for caches and state. | `/data` |
| `plugin` | The plugin's own package directory, read-only. It is always readable, so asking for it changes nothing; `read-write` is refused. | `/plugin` |

Writable files belong under `data`. The `fs` interface and WASI (`std::fs`)
see the same roots; links that leave a root are refused.

### Settings

`[settings]` declares the settings the user edits. Each field is a table
with a `type` (`bool`, `string`, `enum` or `number`), a `label`, an optional
`description` and a `default`:

```toml
[settings.greeting]
type = "string"
label = "Greeting:"
description = "The first words of the Hello: Greet notification."
default = "Greetings"

[settings.punctuation]
type = "enum"
label = "Ending:"
options = [{ value = "!", label = "Exclamation mark" }, "."]
default = "!"

[settings.shout]
type = "bool"
label = "Shout the greeting"

[settings.step]
type = "number"
label = "Increment by:"
min = 1
max = 10
default = 1
```

Settings › Tools › <plugin name> shows a form with a check box, a text
field, a combo box or a number field per field, in manifest order, with the
description as a comment. A number takes whole numbers when its default,
`min` and `max` are TOML integers. Edits apply on Apply or OK: the values
are stored in the plugin's settings (`<data dir>/intelicraft/plugin-settings/<id>.json`)
and the plugin hears of each change in `on_settings_changed`.

In the plugin, `settings::get` returns the stored value or else the declared
default (`get_string`, `get_bool` and `get_number` parse it). Values the
plugin stores under a declared key must fit the declaration. A malformed
`[settings]` table keeps the plugin from loading, with the reason in
Settings › Plugins.

### Editor events

```rust
use plugin_sdk::events::{self, EditorEvent, EditorEventKind};

events::subscribe(&[EditorEventKind::DocumentSaved, EditorEventKind::ActiveEditorChanged])?;

fn on_event(&mut self, event: EditorEvent) {
    if let EditorEvent::DocumentSaved(document) = event {
        // document.document is the file:// URI, document.text the whole text
    }
}
```

| Event | When | Carries |
| --- | --- | --- |
| `DocumentOpened` | A file finished loading in an editor tab. | URI and text |
| `DocumentChanged` | The text changed and then stayed unchanged for 300 ms. Several edits make one event; a save delivers a pending change first. | URI and text |
| `DocumentSaved` | The file was written. | URI and text |
| `ActiveEditorChanged` | Another editor tab became active. | URI, or none |

Only subscribed plugins receive events. The ones that carry text need
`editor = "read"`: without it, `subscribe` fails with `capability-denied`
for them.

### Menus

An action can go in the main menu's Tools menu (`ToolsMenu`), the editor's
context menu (`EditorPopupMenu`) and the Project view's context menu
(`ProjectViewPopupMenu`):

```rust
Action::new("hello.greet", "Hello: Greet")
    .menu(Menu::ToolsMenu)
    .menu_at(Menu::ProjectViewPopupMenu, MenuAnchor::After("CopyPaths".into()))
    .register()?;
```

The anchor is IntelliJ's: `First` and `Last` put the action before or after
the menu's own items, `Before(id)` and `After(id)` next to an item. An
anchor id the menu does not show counts as `Last`; the editor's context
menu has no item ids, so its `Before` and `After` also count as `Last`. A
plugin can add only its own actions, and they leave the menus with it.

### Grammars

A plugin can ship a tree-sitter grammar compiled to WebAssembly and its
highlight query; the editor then highlights the language's files with it:

```rust
Grammar::new("xml", "grammar/tree-sitter-xml.wasm")
    .highlights("grammar/highlights.scm")
    .file_glob("*.xml")
    .register()?;
```

Paths are relative to the package. Build the grammar with
`tree-sitter build --wasm`, or with clang alone as
`plugins/lang-xml/grammar/build.sh` does. The module's grammar name is
taken to be the language id, else the file name without `tree-sitter-`.
The language is created for the globs unless the editor knows it; a known
language without a grammar, like XML, takes the plugin's. A plugin cannot
replace a grammar built into the editor. Highlight capture names are the
usual tree-sitter ones (`keyword`, `string`, `tag`, `property`…). Files
already open when the grammar loads are highlighted with it, and go back to
plain text when the plugin is disabled or uninstalled.

### Extra tree-sitter queries

A plugin that registers a grammar can add the other queries Intelicraft
reads (API 0.3), for its own language or another one with a grammar:

```rust
Queries::new("xml")
    .outline("grammar/outline.scm")
    .brackets("grammar/brackets.scm")
    .folds("grammar/folds.scm")
    .indents("grammar/indents.scm")
    .register()?;
```

It fails with `not-found` when no grammar of the language is registered,
and with `invalid-argument` for a path outside the package or a set with
no file. The captures follow Zed and nvim-treesitter:

| File | Captures | What it does |
| --- | --- | --- |
| `outline.scm` | `@item` on the symbol's node, `@name` on its label, optional `@context` | The Structure tool window when no language server gives symbols, and the breadcrumbs. |
| `brackets.scm` | `@open`, `@close` in one pattern | The pair highlighted at the caret (`MATCHED_BRACE_ATTRIBUTES`). |
| `folds.scm` | `@fold` | The folding regions, instead of every multi-line node. |
| `indents.scm` | `@indent` (or `@indent.begin`), `@end` (or `@outdent`, `@indent.end`, `@indent.branch`) | Enter inside an `@indent` node opened on the line indents one level; Enter right before its `@end` token puts that token on its own line. |
| `injections.scm` | `@injection.content`, `@injection.language` or `#set! injection.language` | Highlights an embedded language when its grammar is present. |

## Plugins without code

From API 0.3, `component` is optional. A manifest without it declares
what it contributes; enabling the plugin applies the declarations at once
(it is Active without a thread), and disabling, updating or uninstalling
it takes them back. A plugin with a component may declare the same
tables: they are applied before its `activate` runs.

```toml
id = "theme-dusk"
name = "Dusk Theme"
version = "0.1.0"
license = "MIT OR Apache-2.0"
api = "0.3"

[[themes]]
path = "themes/dusk.theme.json"

[[color-schemes]]
path = "themes/Dusk.icls"
```

| Table | Contributes |
| --- | --- |
| `[grammars.<name>]` | A tree-sitter grammar by `repository`, `rev` (a full commit hash) and optional `path`. The publish step builds it into `grammars/<name>.wasm` in the package; a package without that file fails to load with a message naming it. |
| `[[languages]]` | A language: `id`, `name`, `grammar` (a declared grammar or one the editor bundles, such as `json`), `files` globs, `first-line` (a regular expression for files the globs miss), `queries` (a directory holding any of `highlights.scm`, `brackets.scm`, `indents.scm`, `outline.scm`, `injections.scm`, `folds.scm`), `line-comment`, `block-comment` (Comment with Line/Block Comment), `brackets` (closed automatically, and Enter between them indents) and `indent` (one indent level, such as `"  "` or `"\t"`). |
| `[[themes]]` | An IntelliJ `.theme.json`, read as IntelliJ reads one: `parentTheme` (a bundled theme such as `Islands Dark`), `dark`, named `colors` and `ui` keys. `editorScheme` names a scheme, or a scheme file path inside the package. It appears in Settings › Appearance › Theme and in the Home frame's theme switcher; its name must not be a bundled theme's. When the plugin goes, the default theme takes over. |
| `[[color-schemes]]` | An IntelliJ editor color scheme (`.icls` or scheme `.xml`), with `parent_scheme`. It appears in Settings › Editor › Color Scheme. |
| `[[keymaps]]`, `[[actions]]` | IntelliJ keymap files and default shortcuts (the keymap work of milestone 5). |

Every path is relative to the package and must stay inside it, links
included. A language on a bundled grammar gets a grammar of its own id, so
its queries apply to its files only. A language id the editor knows
without a grammar (like `xml`) takes the declaration; the editor's entry
comes back when the plugin goes. A declared language cannot replace a
language the editor highlights with a built-in grammar.

## Publishing to the marketplace

The marketplace is the registry repository
[`InteliCraft/plugins`](https://github.com/InteliCraft/plugins); its README
has the details.

1. **Keep the plugin in its own GitHub repository.** Its stars are its
   rating and its issues are where users report problems.
2. **Release with the publish action.** Add
   `.github/workflows/release.yml`:

   ```yaml
   name: Release
   on:
     release:
       types: [published]
   jobs:
     publish:
       runs-on: ubuntu-latest
       permissions:
         contents: write
         id-token: write
         attestations: write
       steps:
         - uses: actions/checkout@v5
         - uses: InteliCraft/actions/publish@v1
           with:
             package: my-plugin   # the Cargo package
             plugin-dir: .        # where plugin.toml, README.md and icon.svg are
   ```

   Publishing a GitHub release tagged with the manifest's version (`v1.0.0`)
   builds the component for `wasm32-wasip2`, packs `<id>-<version>.zip`,
   attests its provenance and attaches it to the release. See
   [`InteliCraft/actions`](https://github.com/InteliCraft/actions) for every
   input. [`InteliCraft/hello-toolwindow`](https://github.com/InteliCraft/hello-toolwindow)
   is a complete example.
3. **List it once.** Open a pull request on the registry that adds
   `plugins/<id>.toml`:

   ```toml
   id = "my-plugin"         # the id in plugin.toml
   repo = "you/my-plugin"   # the repository with the releases
   tags = ["language"]      # optional
   ```

   The registry's check validates the newest release the way Intelicraft
   does; after the merge, later releases appear in the index within the
   hour.

The zip holds `plugin.toml` and the component (if the plugin has code) at
its root, and optionally
`README.md` (the marketplace page) and `icon.svg`. Intelicraft unpacks
whatever else it holds as well, so a package that ships more files, such
as a grammar, needs them in the zip.

## Limits

- The plugin host has one project root: the project opened most recently.
- The editor's context menu places plugin actions only first or last.
