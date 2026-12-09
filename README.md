# emporio

A Flatpak app store for Linux, written in Rust on [gpui-ce](https://crates.io/crates/gpui-ce),
modelled on [Bazaar](https://github.com/bazaar-org/bazaar).

![Explore](design/shots/01-explore.png)

- Browse Flathub collections and categories, search every configured remote as you type.
- App pages with screenshots, releases, safety rating from permissions, add-ons and sizes.
- Flatseal-style permission editing for each installed app and for all apps, portal
  permissions (camera, background, location, ...), and a warning when an update asks for
  more, with an option to update but keep the old permissions.
- Manage repositories: add one from a `.flatpakrepo` (or Flathub in one click), switch
  remotes off and on, remove them.
- Install, update and remove through a queue with progress; launch installed apps.
- Bazaar-compatible distributor configuration: curated pages, blocklists, EOL overrides.
- Background mode with a GNOME Shell search provider, `.flatpakref` and `.flatpak` bundle
  handling, and update notifications.
- Flathub sign-in and bookmarks.

## Install

```sh
flatpak install --user https://m0rf30.github.io/flatpak/io.github.m0rf30.Emporio.flatpakref
```

or add the [M0Rf30 repository](https://github.com/M0Rf30/flatpak) once:

```sh
flatpak remote-add --user --if-not-exists m0rf30 https://m0rf30.github.io/flatpak/m0rf30.flatpakrepo
flatpak install --user m0rf30 io.github.m0rf30.Emporio
```

Each [release](https://github.com/M0Rf30/emporio/releases) also carries single-file
`.flatpak` bundles and Linux binary archives for x86_64 and aarch64. To install a binary
archive (needs the `flatpak` command on the host):

```sh
tar xzf emporio-<version>-x86_64-unknown-linux-gnu.tar.gz
cd emporio-<version>-x86_64-unknown-linux-gnu
sudo just install
```

## Build

```sh
cargo run --release -p emporio-gpui        # needs the flatpak CLI on the host
flatpak-builder --user --install --force-clean build packaging/io.github.m0rf30.Emporio.yml
```

See [DESIGN.md](DESIGN.md) for the architecture and the distributor configuration.

## License

MIT OR Apache-2.0.
