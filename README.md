# emporio

A software center for Linux, written in Rust on [gpui](https://crates.io/crates/gpui):
Flatpak apps (modelled on [Bazaar](https://github.com/bazaar-org/bazaar)), operating system
updates through `systemd-sysupdate` or `rpm-ostree`, and firmware updates through fwupd, in one queue.

![Explore](design/shots/01-explore.png)

| App page | OS updates | Firmware |
|---|---|---|
| ![App page](design/shots/03-app-gimp.png) | ![OS updates](design/shots/21-os.png) | ![Firmware](design/shots/22-firmware.png) |

- Browse Flathub's app of the day, apps of the week, charts, trending and new releases by
  category; search every configured remote as you type, best matches first.
- App pages with screenshots, releases, safety rating from permissions, add-ons, sizes,
  downloads and age rating.
- Ratings and reviews from the [Open Desktop Ratings Service](https://odrs.gnome.org) that GNOME
  Software uses: the average rating next to the app's facts, the reviews with a histogram,
  voting on and reporting them, and writing your own. Opening an app page asks odrs.gnome.org
  for its reviews with the app's id and version, your language and your distribution's name,
  and nothing that identifies you; ODRS sees your IP address as any server does. Only when
  you send, vote on, report or remove a review, the anonymous user hash GNOME Software uses
  too is sent (a hash of this computer's machine id and your user name, from which neither
  can be recovered), so your votes and your review count once across both. The ratings of all apps
  are downloaded once, with no identity, and kept for a few days. A review is sent only when
  you press Send. Without a connection the rating and the reviews are left out.
- An app offered by several remotes, branches or installations keeps every source: the page
  has a source selector (remote, branch, installation, version, what is installed), Install and
  Update act on the selected one, and remote priorities (`flatpak remote-modify --prio`) are
  respected. Cards say "2 sources" when an app has more than one.
- Any remote gets a full page, not only Flathub: summary, description, screenshots, releases,
  content rating and links come from that remote's own appstream; sizes, permissions and the
  safety rating come from `flatpak remote-info`, so an app that is not installed shows them for
  the source you picked. Flathub's API only adds its verification and download counts.
- Apps installed outside emporio show up as soon as flatpak installs them, including apps
  installed from a `.flatpak` file, which get a full page from their own metadata and a note
  that they won't receive updates (or a way to get them from a repository that has the app).
- Apps that ship with the operating system appear under Installed, in their own section, and
  are found by search. Their pages have the description, screenshots, releases and links, an
  Open button and a note that the system updates them; nothing to install, update or remove.
- Flatseal-style permission editing for each installed app and for all apps, portal
  permissions (camera, background, location, ...), and a warning when an update asks for
  more, with an option to update but keep the old permissions.
- Default apps: each installed app page shows which kinds of links and files it can open (web
  links, email, images, video, PDF, ...), whether it is the default for them and which app is
  otherwise, and makes it the default in one click.
- A "Start at login" switch for each installed app, which also recognises apps that already
  asked to start at login themselves.
- Manage repositories: add one from a `.flatpakrepo` (or Flathub in one click), switch
  remotes off and on, remove them. Opening a `.flatpakrepo` file or link fills in the form,
  and you choose the installation and press Add.
- Install, update and remove through a queue with progress; Activity keeps the session's
  history, with Retry for failed jobs; launch installed apps.
- Follows the system's light or dark preference, live. With the Settings portal of
  [xdg-desktop-portal-gpui](https://github.com/M0Rf30/xdg-desktop-portal-gpui) it also takes
  the desktop's palette (`io.github.m0rf30.Palette`), accent colour, text scale and fonts; `EMPORIO_THEME=light|dark`
  keeps the built-in colours instead.
- Settings (`Ctrl+,`): light or dark style, text size, language and running in the
  background, saved in `~/.config/emporio/settings.json`, plus an About section.
- Keyboard first: back and forward through the pages you opened (`Alt+←`/`Alt+→`, or the
  mouse's side buttons), `Alt+↑`/`Alt+↓` for the previous and next sidebar page,
  `Ctrl+1`…`Ctrl+9` for the first nine, `Alt+Home` for the first page, `/` or `Ctrl+F` to
  search and `Enter` to open the best match, `Esc` to close a dialog or menu and else go back,
  `Ctrl++`/`Ctrl+−`/`Ctrl+0` for the text size. `F1` or `Ctrl+?` lists every shortcut.
- Bazaar-compatible distributor configuration: curated pages, blocklists, EOL overrides.
- The apps your distribution recommends (its Flatpak preinstall list): the Installed page offers
  the ones this computer lacks, with one button to install them all.
- Background mode with a GNOME Shell search provider, `.flatpakref` and `.flatpak` bundle
  handling, and update notifications.
- Flathub sign-in and bookmarks.
- Operating system updates on image-based systems that use `systemd-sysupdate` (systemd 257
  or newer): a page for the OS with the running and installed versions, every version on
  disk or on offer, optional features, system extensions and when the next automatic check
  runs. Updates download and install through the same queue as apps, then a banner offers
  the restart. Installing an older version and freeing up space ask for an administrator.
- The same page for systems that `rpm-ostree` updates (Fedora Atomic desktops such as
  Silverblue and Kinoite, Universal Blue, Fedora CoreOS), following an ostree branch or a
  container image: the running, staged and previous deployments, the newest version, and the
  upgrade with its progress. rpm-ostree always upgrades to the newest version and cleans up by
  itself, so picking a version and freeing up space are not offered. Where checking for updates
  needs an administrator, emporio only checks when you ask it to.
- System and configuration extensions on the same page: every `systemd-sysext` and
  `systemd-confext` image with its version, whether it is merged and whether it comes from
  the OS updates or was added by hand. The ones added by hand switch on and off (after an
  administrator's confirmation), and Refresh merges them again.
- Firmware updates through fwupd, a GNOME Firmware equivalent: every device with its
  versions, the releases on offer with their notes, host security (HSI) and the update
  history, the firmware repositories (LVFS and others), and installing a `.cab` file. Updates
  run in the same queue as apps, with the confirmations and messages fwupd asks for.

## Waybar

`emporio --status` prints one JSON line with the number of pending updates, apps and OS
together with firmware, for a Waybar `custom` module:

```jsonc
"custom/updates": {
  "exec": "emporio --status",          // flatpak: "flatpak run io.github.m0rf30.emporio --status"
  "return-type": "json",
  "interval": 3600,
  "format": "{icon} {}",
  "format-icons": { "updates": "↑", "system": "⇪", "firmware": "⌁", "restart": "⟳", "none": "✓" },
  "on-click": "emporio"
}
```

`class` and `alt` are `updates`, `system` (an OS update is waiting), `firmware` (only device
firmware is waiting), `restart` (an installed OS update needs a restart) or `none`; the
tooltip lists what is pending.

## Install

```sh
flatpak install --user https://m0rf30.github.io/flatpak/io.github.m0rf30.emporio.flatpakref
```

or add the [M0Rf30 repository](https://github.com/M0Rf30/flatpak) once:

```sh
flatpak remote-add --user --if-not-exists m0rf30 https://m0rf30.github.io/flatpak/m0rf30.flatpakrepo
flatpak install --user m0rf30 io.github.m0rf30.emporio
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
```

Needs a Wayland or X11 session (gpui renders through Vulkan). The Flatpak manifest in
`packaging/` repackages the **latest published release**, not your working tree, so it is not
a way to test local changes; it is for building that release's Flatpak:

```sh
flatpak-builder --user --install --force-clean build packaging/io.github.m0rf30.emporio.yml
```

See [DESIGN.md](DESIGN.md) for the architecture and the distributor configuration.

## License

MIT OR Apache-2.0.
