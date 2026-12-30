# Packaging

Intelicraft ships for Linux as an **AppImage** and a **Flatpak**, both made
from one binary built with the `dist` profile on Ubuntu 22.04 (glibc 2.35).
The app id is `dev.intelicraft.Intelicraft`, also the Wayland app id, so the
desktop shows the right icon and name for the window.

## Releasing

1. Set `version` in the workspace `Cargo.toml` and add a `<release>` to
   `packaging/linux/dev.intelicraft.Intelicraft.metainfo.xml`.
2. Push a tag `v<version>`, or `v<version>-rc.N` for a release candidate.

`.github/workflows/release.yml` then:

| Job | Does |
| --- | --- |
| `build` | `cargo build --profile dist -p intelicraft`, `cargo xtask appimage` |
| `flatpak` | `flatpak-builder` with `packaging/flatpak/dev.intelicraft.Intelicraft.yml`, a bundle on branch `stable` (`beta` for an rc) |
| `publish` | attests the AppImage and the bundle, creates the GitHub release (a pre-release for an rc) |
| `flatpak-repo`, `pages` | adds the bundle to the Flatpak repository and deploys it to GitHub Pages |

Running the workflow by hand builds without releasing; the packages are in
the run's artifacts.

## AppImage

`cargo xtask appimage [--binary PATH] [--out DIR] [--version V]` packs
`Intelicraft-<version>-x86_64.AppImage` and its `.zsync`
(`xtask/src/appimage.rs`).

- **Libraries:** the binary links only glibc, libxkbcommon and libxcb.
  Vulkan, Wayland and fonts are loaded at run time. The AppImage carries
  libxkbcommon, libxkbcommon-x11 and libxcb-xkb; libxcb, libXau and libXdmcp
  come from the system per the AppImage excludelist. Never bundle Vulkan,
  Mesa or Wayland: they must match the system's drivers.
- **rpath, not `LD_LIBRARY_PATH`:** the AppImage's copy of the binary gets
  `$ORIGIN/../lib` with patchelf. `LD_LIBRARY_PATH` would leak into every
  shell, build and language server the IDE starts.
- **Runtime:** the static type-2 runtime, so systems without libfuse2 run it.
  `appimagetool` 1.9.1 and the runtime are pinned by sha256.
- **Updates:** the update information
  `gh-releases-zsync|InteliCraft|editor|latest|…` lets AppImageUpdate,
  Gear Lever or AppImageLauncher fetch the newest release as a zsync delta.

## Flatpak

Users install from our repository on GitHub Pages:

```sh
flatpak install --user https://flatpak.intelicraft.dev/dev.intelicraft.Intelicraft.flatpakref
```

### Tools run on the host

An IDE inside the sandbox would see neither the user's shell nor their
toolchains, language servers or git. So inside a Flatpak (`/.flatpak-info`
exists) the `process` crate (`crates/process/src/host.rs`) starts every child
on the host:

- piped children (language servers, git, run configurations, debug
  adapters, plugin processes, the tool installer) through
  `flatpak-spawn --host --watch-bus`, with the environment passed as
  `--env`/`--unset-env`;
- the terminal through the bundled
  [host-spawn](https://github.com/1player/host-spawn), which gives the host
  shell a real controlling terminal (job control, resizing).

The manifest grants `--talk-name=org.freedesktop.Flatpak` for that, and
`--filesystem=host` so that paths mean the same on both sides: home, `/opt`,
`/mnt` and the app's own `~/.var/app/dev.intelicraft.Intelicraft/` are
shared, so a language server a plugin downloads there runs on the host.
Nothing under `/app` may be handed to a host process.

Host system directories (`/usr`, `/etc`, `/bin`, `/lib`) are under
`/run/host` inside the sandbox; `process::which` and
`process::is_host_file` look there. **Known limit:** a host path such as
`/usr/include/stdio.h` from a host language server does not open at that
path inside the sandbox yet.

### The login shell's environment

Started from the desktop menu, or inside a Flatpak, the IDE does not see the
`PATH` that shell rc files build (`~/.cargo/bin`, nvm, pyenv). At startup the
`process` crate runs the login shell once (`$SHELL -l -i`, 5 s timeout) and
gives children its toolchain variables (`crates/process/src/shell_env.rs`).
Started from a terminal, the terminal's environment is used as it is.
`INTELICRAFT_NO_LOGIN_ENV=1` turns the capture off.

### The repository

GitHub Pages of this repository serves `https://flatpak.intelicraft.dev`:
an OSTree repository in `repo/`, `intelicraft.flatpakrepo`, the
`.flatpakref` files for `stable` and `beta`, and an index page.
`packaging/flatpak/update-repo.sh` rebuilds it on every release:

1. mirror the live repository's refs, three commits deep;
2. import the new bundle and sign it;
3. regenerate the summary and the static deltas, and prune older commits.

The live site is the only copy, so no git history piles up. Pages caches
everything for 10 minutes, so a release can take that long to reach
`flatpak update`.

**Signing:** the commits and summary are signed with the GPG key
`D153A29129D560334E57974B94BE3E5B56141B1F`, whose public half is
`packaging/flatpak/intelicraft.gpg`. The private key exists only as the
`FLATPAK_GPG_PRIVATE_KEY` secret of the `flatpak-pages` environment, which
only `v*` tags may use; there is no other copy. To replace it: make a new
key, set the secret, commit the new public key, and publish. Users then
update the remote's key once:

```sh
flatpak remote-modify --user --gpg-import=intelicraft.gpg intelicraft
```
