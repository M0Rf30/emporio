# emporio

A Flatpak app store in Rust on gpui, modelled on [Bazaar](https://github.com/bazaar-org/bazaar)
(GTK4/libadwaita, C, libflatpak).

## Goals

- Browse, search, install, update and remove Flatpak apps from every configured remote.
- Fast: the catalog loads from the local appstream cache and search runs in-process as you type.
- No GLib/libflatpak/libostree in the process: Rust code only, plus gpui's own system libraries.
- One place for every kind of update on the machine: apps (Flatpak), the operating system
  (`systemd-sysupdate` or `rpm-ostree`) and device firmware (fwupd).

## Backend: how "pure Rust" talks to Flatpak

Only libflatpak (C) exposes the full transaction API that Bazaar uses. emporio splits the work:

| Need | Source | Why |
|---|---|---|
| Installations, remotes | `~/.local/share/flatpak`, `/var/lib/flatpak`: `repo/config` keyfile | Plain files; no daemon |
| Installed refs | `{app,runtime}/<id>/<arch>/<branch>/active` + `metadata` keyfile + `deploy` (origin at offset 0) | Plain files |
| Catalog | `appstream/<remote>/<arch>/active/appstream.xml.gz` + cached `icons/` | flatpak keeps it up to date; works offline |
| Explore (popular, trending, new, updated) | `https://flathub.org/api/v2` | Same data Bazaar shows |
| Install / update / uninstall | `flatpak` CLI, `LC_ALL=C`, piped stdout | Without a tty, the CLI prints one line per operation (`Installing 2/3…`) and per progress tick (`… 42%  1.2 MB/s`), which can be parsed. System scope authorizes through polkit as usual |
| Pending updates | `flatpak remote-ls --updates` | Needs remote summaries; the CLI already fetches and verifies them. For OCI remotes it compares the image digest with the locally rebuilt commit, so a row whose deployed commit records that digest (`xa.alt-id`) is dropped |

When emporio itself runs as a Flatpak, every CLI call goes through `flatpak-spawn --host`, and
the host installations are read directly from the granted paths (`~/.local/share/flatpak`, the
real home even though `XDG_DATA_HOME` points into `~/.var/app`; `/var/lib/flatpak`, or
`/run/host/var/lib/flatpak` with `--filesystem=host`). See *Flatpak packaging* below.

Not done in Rust: OSTree pulls and GPG verification. Reimplementing them would duplicate
flatpak's security-critical code for no user-visible gain.

## Architecture

```mermaid
flowchart LR
  ui[emporio-gpui] -->|background executor| core[emporio-core]
  core --> disk[(installations: repo/config, deploys, appstream)]
  core --> api[Flathub API]
  core --> cli[flatpak CLI]
  core --> cache[(image cache)]
```

- `emporio-core`: blocking APIs, no UI types: `install`, `appstream::Catalog`, `flathub`,
  `transaction`, `images`, `keyfile`, `flatpakref`, `provider` (search provider results),
  `config` (distributor configuration), `account` (Flathub login and bookmarks), `sysupdate`
  (OS updates) and `fwupd` (firmware), both over the system bus, and `rpmostree` (OS updates
  through the `rpm-ostree` command).
- `emporio-gpui`: one window with a grouped sidebar (Discover: Explore, Curated when configured,
  Bookmarks when signed in; This computer: Installed, Updates, Activity, and OS and Firmware when
  `systemd-sysupdated` (with a host target) or fwupd is on the system bus, OS also when
  `rpm-ostree` manages the system; Manage: Permissions,
  Repositories; and the Flathub account entry) that becomes an icon rail below 1040 px and a
  bottom tab bar below 640 px, a top bar with the search field, app pages and a transaction
  queue that runs one `flatpak` process at a time. `daemon` owns the D-Bus side (below); the store lives at application
  level, so it keeps working with no window.

**Preinstall list.** `core::preinstall` reads the distributor's `*.preinstall` files as
`flatpak preinstall` does (`/usr/share/flatpak/preinstall.d`, then `/etc/flatpak/preinstall.d`,
under `/run/host` in the sandbox; a group named again overrides key by key, `Install=false` drops
it). What the system installation lacks is the list minus the installed refs minus the refs
flatpak recorded as preinstalled (`xa.preinstalled` in `repo/config`): removing a preinstalled app
opts out of it. Apps a system remote offers are listed on a card at the top of the Installed page,
"Recommended by your system", and "Install all" queues `flatpak preinstall -y --system`
(`Op::Preinstall`), which also lets flatpak remove what the list dropped since the last run and
installs runtimes, which the card does not list. The card disappears once nothing is missing.

## Background service

```
emporio [--no-window] [--search QUERY] [PATH|URI]...
emporio --status | --help | --version
```

The first instance takes `io.github.m0rf30.emporio` on the session bus (zbus, on its own
executor thread). Any later invocation sends its arguments to it and exits: no arguments
calls `Activate()` (window shown or raised), each `PATH|URI` calls `OpenRef(uri)`, `--search`
calls `Search(query)`. Relative paths are made absolute first, since the owner runs elsewhere.
`OpenRef` takes what `flatpakref::normalize` accepts: a path or `file://` URI, an `https://`
URL, `flatpak+https://` (becomes `https://`) or `appstream:<id>`. Without a session bus the
app runs as a plain single window.

`--status` does not open a window or take the bus name: it asks flatpak, sysupdated or
rpm-ostree, and fwupd what is pending (no Flatpak or firmware metadata is downloaded) and prints one JSON line for a Waybar `custom`
module, then exits.

`--no-window` starts without a window, as `bazaar-daemon` does. Closing the last window quits
unless the process was started with `--no-window` or `run-in-background: true` is set in the main
config. `Ctrl+Q` always quits.

| Object | Interface | Calls |
|---|---|---|
| `/io/github/m0rf30/emporio` | `io.github.m0rf30.emporio` | `Activate()`, `OpenRef(s)`, `Search(s)` |
| `/io/github/m0rf30/emporio/SearchProvider` | `org.gnome.Shell.SearchProvider2` | `GetInitialResultSet`, `GetSubsearchResultSet`, `GetResultMetas`, `ActivateResult` (opens the app page), `LaunchSearch` (opens the window on the search) |

**Search provider.** Uses the same `Catalog::search` and blocklist `Policy` as the search
field, up to 20 results; a request that arrives before the first catalog load waits for it.
`GetResultMetas` returns `id`, `name`, `description` and `gicon`: the icon's absolute path
(remote icons are fetched into the image cache first), or the `icon` key with a serialized
`GBytesIcon` (`('bytes', <ay>)`) when running in a Flatpak sandbox, where the shell cannot read our
files. Apps without an icon get `application-x-executable`.

**`.flatpakref`.** `core::flatpakref` parses the `[Flatpak Ref]` group (`Name`, `Branch`,
`Url`, `SuggestRemoteName`, `Title`, `Comment`, `Description`, `Homepage`, `Icon`, `RuntimeRepo`,
`IsRuntime`, `GPGKey`; names and branches are validated since they end up in URLs). A URL is
downloaded (1 MiB cap) to `$XDG_CACHE_HOME/emporio/flatpakref/`. The window then opens the app page
of `Name`, from the catalog, else Flathub, else built from the file itself (third-party repos). While
that page is open and the app is not installed, Install runs
`flatpak install -y --user --from <file>` (`Op::InstallRef`); flatpak adds the remotes the file names.
The file counts only on its own page (`Page::File`): anywhere else the app is the catalog's again,
and Back or Forward to that page brings the file back. Unless its `Url` is Flathub's, the page
shows neither Flathub's permissions nor its verified badge.

**`.flatpak` bundles.** `core::bundle` reads a bundle's header without loading the file: a bundle
is one GVariant of OSTree's static-delta superblock type, whose first member is a dictionary
holding `ref`, `metadata`, `appdata` (gzipped appstream), `icon-64`/`icon-128` and
`runtime-repo`, followed by the commit's content. The dictionary is read by seeking
(the content is skipped), and the ref parts are validated. Files are recognized by a `.flatpak`
extension or by starting with the key `flatpak`. They open like a flatpakref (command line,
`OpenRef`, the Installed page's "Install from file…", dropping a `.flatpakref` or `.flatpak` file
on the window): the app page shows the bundle's appstream data and permissions, and Install runs
`flatpak install -y --user --bundle <file>` (`Op::InstallBundle`). The origin remote flatpak
creates for a bundle has no URL, so such an app never updates: the app page and the Installed
row say so, and when the catalog lists the app in an enabled remote of the same installation,
"Get updates from <remote>" runs `flatpak install -y --reinstall <remote> <id>//<branch>`
(`Op::Reinstall`).

**Apps in several sources.** One id can be offered by several remotes, on several branches and
in both installations. `Catalog` keeps every offering (`Catalog::sources(id)`, each with its own
metadata and the installation it was read from, `App::scope`) and one default per id, which is what
search, Explore and the cards show, so there is still one card per app. The default is chosen by
the installed copy's origin first (the store resolves that, the catalog does not know what is
installed), then the remote priority (`xa.prio` in the installation's `repo/config`, higher wins,
default 1, as flatpak), then the user installation before the system one, then config order. The
app page shows a source selector when an id has more than one offering (remote, branch,
installation, version, installed or not); picking one makes the page, its sizes, permissions,
safety and add-ons, and the Install tag follow that source. Other installed copies are listed under
the tag ("Also installed: system · flathub-beta (beta)"). State is by ref, not by id: `RefKey`
(installation, id, branch) keys `Store::installed_app`, `update_for`, `job_for`, `tag_state`
and `Op::touches`, so a job on the user copy does not mark the system copy, and an update is queued
as `flatpak update <id>//<branch>` in its own installation. Only cards stand for an id as a whole
(`RefKey::any`): installed if any copy is. The store watches each installation's `repo/config` as
well as `.changed`, so `flatpak remote-modify --prio`, `--disable` and `remote-add` made on the
command line reload the catalog. Cards of an app with several offerings carry a muted "2 sources" hint
(`widgets::sources_hint`, `Store::sources_hint`; Fluent plural `sources-count`): after the name
on rows, tiles and carousel cards, on the category line of shelf cards, below the developer on
the hero. It is `flex_none` and non-wrapping, so on a narrow card the name is what truncates.

**Details of a source.** The page shows what the selected source says, whatever its remote:
summary, description, screenshots, releases, developer, license, URLs, categories, icon and
`<content_rating>` are those of that source's own appstream entry (the same `Catalog::load`
parse; `content_rating::age_rating` maps the OARS attributes to the minimum age with the CSM table
and the 3+ floor Flathub applies, so the age cell works without Flathub). Permissions, sizes and
safety come from `AppInfo` (`details.rs`), which is read, in order, from the installed deploy
(metadata plus overrides) of that very ref; for the stable branch of `flathub`, from Flathub's
summary API; and otherwise, or when the API fails, from `remote_info::fetch`, which runs
`flatpak remote-info --<scope> <remote> <ref>` (Download Size, Installed Size, plus the extra-data
size, as `remote-ls` reports) and `--show-metadata` (the `[Context]` and extensions, parsed by the
same `permissions::from_metadata` as an installed app and rated by `safety::classify`). That is
two calls, about three seconds on a real remote, so it runs on the background executor, and
results are cached by (installation, remote, id, branch) with the 30 s retry after a failure,
as Flathub's. A remote that cannot be queried (an OCI registry answering 401, a remote that is
down) leaves the page's appstream data in place and shows the error where the safety section
would be. Flathub's API remains an enrichment there (verified, install counts), never a
requirement; fields a remote's appstream leaves out are simply not shown.

**Installed apps outside the catalog.** `install::local_app` describes them from their deploy:
the composed `files/share/app-info/xmls/<id>.xml.gz`, else `files/share/metainfo/<id>.metainfo.xml`
(or `.appdata.xml`), with name, summary and icon falling back to the exported `.desktop` file
and hicolor icons. They are searchable and have a full app page. The store watches each
installation's `.changed` file (touched by every flatpak deploy and removal) and `repo/config`, and 500 ms after the
last change re-reads the remotes, installed refs and pending updates, so installs made with the
`flatpak` command show up without restarting.

**Update checks.** The process runs `flatpak remote-ls --updates` every `update-check-interval`
minutes (config, default 360, 0 = off; changes apply live) and feeds the Updates badge. When a
check finds refs that were not pending at the previous one, it sends one
`org.freedesktop.Notifications.Notify`, replacing the previous one of the same kind (app, OS
and firmware updates each keep their own). The first check after startup only notifies in a
`--no-window` start.

**Files to install** (`data/`, names follow the desktop id; paths for a `/usr` prefix):

| File | Destination |
|---|---|
| `io.github.m0rf30.emporio.desktop` | `/usr/share/applications/` (handles `application/vnd.flatpak.ref`, `application/vnd.flatpak`, firmware `application/vnd.ms-cab-compressed`, `x-scheme-handler/flatpak+https`, `appstream`) |
| `io.github.m0rf30.emporio.service` | `/usr/share/dbus-1/services/` (activates `emporio --no-window` for the first shell search; fix `Exec=` to the binary path) |
| `io.github.m0rf30.emporio.search-provider.ini` | `/usr/share/gnome-shell/search-providers/` |
| `io.github.m0rf30.emporio.autostart.desktop` | `/etc/xdg/autostart/` (optional: start in the background at login, for update checks) |

To make it the handler: `xdg-mime default io.github.m0rf30.emporio.desktop application/vnd.flatpak.ref x-scheme-handler/flatpak+https`.

## Safety and add-ons

The app page shows a Safety section and an Add-ons section, both loaded in the background.

- **Permissions** (`permissions`): installed apps read `active/metadata` (`[Context]`,
  `[Session Bus Policy]`, `[System Bus Policy]`, `[Extension ...]`) and merge the overrides in
  Flatpak's order: system `global`, system `<id>`, user `global`, user `<id>` (`!` negations and
  `!host:reset` included). Apps not installed use the Flathub summary API
  (`/api/v2/summary/<id>`), which also gives the download and installed sizes. Other remotes
  show no permissions until the app is installed.
- **Safety** (`safety`): the permissions become findings with a severity (low, medium, high).
  The rating is the worst one: nothing or low is Safe, medium is Potentially unsafe, high is
  Unsafe (full host/home access, talking to `org.freedesktop.Flatpak`, the full session or
  system bus). The section lists the findings and expands to their details and every
  permission, noting when overrides changed them.
- **Ids**: an app's id is the name of its ref (`app/<id>/…` in the component's bundle), which may
  end in `.desktop` (`org.telegram.desktop`). Only a component without such a bundle has that
  suffix dropped from its `<id>`.
- **Add-ons** (`addons`): appstream `addon` components with `<extends>` are kept in the
  catalog, one per id: the branch is chosen from the app's extension points, else the one
  built for the app's runtime. They install as `runtime/<id>/<arch>/<branch>` and are removed
  like any ref, through the queue, in the app's installation.
- **Sizes**: installed apps show the size on disk of `active/files`, summed in the background
  (`size`, hard links counted once).

## Permissions page

What Flatseal does, inside the store. "Edit permissions" on the Safety section of an installed
app (or "Permissions" in the Installed list) opens the editor of that app; the sidebar's
Permissions entry edits the overrides of every app.

- **Overrides** (`overrides::Editor`): the user's file `overrides/<id>` (or `overrides/global`)
  in the user installation, the one `flatpak override --user` writes, is read as a layer on top
  of everything below it: the app's metadata, the system `global` and `<id>` files and the user's
  `global` (for the global page, only the system `global`). The page lists share, sockets,
  devices and features as switches (the names flatpak documents, plus any the layers mention),
  filesystems with Off / Read-only / Read & write / Create, persistent folders, environment
  variables (set, or unset with `unset-environment`), and session and system bus names with
  None / See / Talk / Own. Typed entries are checked first (paths as flatpak accepts them,
  D-Bus names with an optional `.*`, `NAME=value`).
- A change is written at once, applied to the file as it is on disk at that moment, so what
  `flatpak override` or another tool wrote meanwhile is kept. A setting equal to the layers below is dropped from the file, so
  the file only holds real changes; when nothing is left it is deleted. Keys and groups emporio
  does not edit are kept. "Reset" deletes the file, like `flatpak override --reset`. Each row
  shows a "changed" mark when the user's file mentions it, and the app page shows the Safety
  rating of the result. System overrides are read, never written (they need root).
- **Portals** (`portal`, `portal_store`): the answers xdg-desktop-portal stores per app in
  `org.freedesktop.impl.portal.PermissionStore` (run in the background, notifications, camera,
  microphone, speakers, location, screenshots) as Ask / Allow / Deny. Ask deletes the entry, so
  the portal asks again.
- **Updates that ask for more** (`overrides::update_grants`): for each pending app update the
  Updates page runs `flatpak remote-info --show-metadata` and compares the new metadata with the
  installed one, overrides applied to both. New shares, sockets, devices, features, paths (or
  write access to a read-only one; a path inside one already granted is not new,
  except the folders flatpak hides: its user installation and `~/.var/app`) and higher bus policies are listed under the update, with
  "Update, keep restricted": it writes overrides that take exactly those away, then queues the
  update.

## Default apps

The app page of an installed app has a "Default app for" section (`mime`, `mime_ui`): the
types in `MimeType=` of its exported desktop files (`<installation>/exports/share/applications/<id>*.desktop`)
are grouped into web browser (`http`, `https`, `text/html`, `application/xhtml+xml`; only for an
app that opens web links), email (`mailto`), PDF, documents, images, video, audio, text, archives
and other types. For each group the row says whether the app is the default for all of its types
in the group, for some, or none, and which other apps are (by their `Name=`). "Make default" sets
all the types of the group the app opens.

- **Who is the default** follows the XDG MIME Applications spec: `$XDG_CONFIG_HOME`, `$XDG_CONFIG_DIRS`,
  then `$XDG_DATA_HOME/applications` and `$XDG_DATA_DIRS/applications`, each with
  `<desktop>-mimeapps.list` (for every name in `$XDG_CURRENT_DESKTOP`) before `mimeapps.list`; the
  first listed desktop id whose file exists wins.
- **Writing** edits only `$XDG_CONFIG_HOME/mimeapps.list`, line by line: the app goes first in
  `[Default Applications]` for each type (the entries it had stay behind it as fallbacks), it is
  dropped from `[Removed Associations]` for that type, and comments, other groups and other keys
  are kept as they are. A `<desktop>-mimeapps.list` of the user that already names a default for
  the type is updated too, or it would still win. Setting it back is making another app the
  default.
- **In the sandbox** system files are read under `/run/host`. `--filesystem=xdg-config/mimeapps.list`
  is a single-file bind mount: the file is rewritten by truncating it (a rename would fail on the
  mount), the grant exists only if the file did when emporio started, and `:create` would make a
  directory of that name. A user file the sandbox cannot see (the file did not exist yet, or a
  `<desktop>-mimeapps.list`) is read and written on the host with `flatpak-spawn --host`.
  `--filesystem=xdg-data/applications:ro` shows the names of apps in `~/.local/share/applications`.

## Repositories page

The sidebar's Repositories entry lists the remotes of the user and system installations. Each
change is a queued `flatpak` command, so the system installation goes through polkit as usual,
and the remotes and catalog (with fresh appstream) are read again when it ends:

- switch a remote on or off: `remote-modify --enable|--disable`;
- remove one: `remote-delete`, after `uninstall` of the apps and runtimes installed from it
  (the button says how many go with it). Never `--force`, which would leave them installed
  without updates; a failed or cancelled uninstall keeps the remote, and a `*-origin` remote
  that flatpak deleted with its last ref is not deleted again;
- add one from a `.flatpakrepo` URL or file: `remote-add --if-not-exists`, named after the file
  unless a name is given; a name the installation already uses is refused, since that command
  would succeed and change nothing. "Add Flathub" appears while no remote points at Flathub.

## Flathub account and bookmarks

`emporio_core::account` talks to the Flathub API (`/auth/*`, `/favorites/*`), the same
endpoints Bazaar uses; Flathub calls bookmarks "favorites", so they are the ones of the user's
flathub.org account.

**Sign-in.** Flathub only knows OAuth redirect URIs of the form
`https://flathub.org/login/{provider}` (GitHub, GitLab, GNOME GitLab, KDE GitLab; the list
comes from `GET /auth/login`), so a loopback listener or a custom URI scheme cannot receive the
code, and a pure-Rust app has no web view to intercept it as Bazaar does. The flow is:

1. `GET /auth/login/{provider}` returns the provider's authorize URL and a `session` cookie
   that remembers the flow; emporio opens the URL in the browser.
2. After authorizing, the browser lands on `https://flathub.org/login/{provider}?code=…&state=…`.
   The browser has no matching flow cookie, so Flathub answers its own request with an error
   before the code is used. This page always says "Login failed"; the account page warns about
   it before the browser opens.
3. The user copies that address and comes back. When the window gets the focus, an address in
   the clipboard with this flow's `state` finishes the sign-in; it can also be pasted (an empty
   field reads the clipboard). emporio checks the host is `flathub.org`, then POSTs
   `{code, state}` to `/auth/login/{provider}` with the flow cookie, which returns the signed-in
   `session` cookie, and reads `/auth/userinfo` (display name, login, avatar).

A flow is good for 15 minutes and one code. "Open the browser again" therefore starts a new one,
and a refusal by Flathub leads back to the list of providers; only when Flathub could not be
reached does the paste step stay, to try the same address again.

The e-mail login of Flathub is not offered: its endpoints reject any request whose `Origin` is
not flathub.org.

**Session.** The `session` cookie is a signed Starlette cookie, valid 24 hours. Flathub only
sends a new one when a request changes the session, which reading the user or the bookmarks does
not, so a session ends 24 hours after the sign-in; a cookie that does come is stored again. The
running app verifies the session every 6 hours. Once it is over, or after `401 not_logged_in`,
the session is dropped and a notice asks to sign in again. It is stored in
the Secret Service keyring (`oo7`, pure Rust; attributes `application=io.github.m0rf30.emporio`,
`service=flathub-session`; inside a Flatpak oo7 uses the Secret portal). Without a keyring it
falls back to `$XDG_DATA_HOME/emporio/flathub-session.json`, written 0600 and atomically.
Sign out calls `POST /auth/logout` and deletes the stored session.

**UI.** The sidebar's last entry shows the avatar and name, or "Sign in to Flathub". The
account page lists the providers, then the paste step (open the browser again, cancel), then,
once signed in, the user, a summary, "Open bookmarks" and "Sign out". Signed in users get a
Bookmarks page (app cards from the catalog, or fetched from Flathub when the catalog does not
have them; the distributor's visibility filter applies) that reloads on every visit, and a
Bookmark toggle in the heading of the page of every Flathub app. The toggle changes at once and
is undone with a notice if Flathub refuses; a `401` signs the user out.

## Distributor configuration

Distributors steer the store with the same files as [Bazaar](https://github.com/bazaar-org/bazaar/blob/main/docs/overview.md),
so existing configs work unchanged (the file is `emporio/config.yaml` instead of
`bazaar/config.yaml`).

**Main config.** The first of: `$EMPORIO_CONFIG` (used even if missing), `$XDG_CONFIG_HOME/emporio/config.yaml`,
`/etc/emporio/config.yaml`, `/run/host/etc/emporio/config.yaml` (Flatpak with `host-etc`), then
vendor defaults for image-based systems: `/usr/share/emporio/config.yaml`,
`/run/host/usr/share/emporio/config.yaml` (Flatpak with `host-os`).
Relative paths inside it, and inside the curated files, are relative to the file's directory.

| Key | Effect |
| --- | --- |
| `yaml-blocklist-paths`, `txt-blocklist-paths` | blocklists, see below |
| `curated-config-paths` | files for the Curated page; the sidebar entry exists when this is non-empty |
| `start-on-curated` | open on Curated instead of Explore |
| `override-eol-markings` | app ids whose end-of-life warning is not shown on their page |
| `hide-auto-update-options` | parsed, not used yet: there is no preferences dialog |
| `run-in-background` | keep running after the last window closes (default `false`) |
| `update-check-interval` | minutes between update checks in the running process (default `360`, `0` disables) |

**Blocklists** hide apps from Explore, search, categories (and their counts) and Flathub hits.
Installed apps and their updates are never hidden. Semantics follow Bazaar's C code:
TXT lists (one id per line, `#` comments, first 2048 ids) are checked first. YAML rules
(`blocklists:` with `priority`, `conditions`, `allow`, `allow-regex`, `block`, `block-regex`)
all apply when their conditions hold: `match-envvar` (`var`, `regex`), `match-locale` (`regex`,
tried against the locale's variants) and `post-process: invert`. Plain ids are literal, `*-regex`
entries match the whole id, an invalid regex is skipped, a condition regex only has to match
the start of the value. Per id the lowest priority number among matching `block` rules is compared
with the lowest among `allow` rules: blocked only if strictly lower. A missing priority is 0.
At startup a blocklist that cannot be read is logged and the others still apply; a reload with
such a file keeps what was in force.

**Curated page** (`curated.yaml`, any number of files; rows are shown in order). Rows:
`banner` (`height` 150-400, default 250; `image` with `uri` or `light-uri`/`dark-uri`, `fit`,
`halign`, `alt`; `light-color`/`dark-color` as a CSS color or `linear-gradient(...)`), `section`
(`title`, `subtitle` as markdown, `appids`, `list-type: compact|rich`, `overflow-count` with a
"Show more" chip, `enable-bulk-install`), `featured-carousel` (`appids`, `disable-auto-rotate`;
it turns every 6 s) and `articles` (`aspect-ratio`, `uri` of a feed, `list` as fallback;
each article has `title`, `subtitle`, `image`, `uri` of a markdown document). Texts can be a
string or a map of language to string. `appids` lists use `list:`. Articles are rendered in the
app (headings, lists, tables, code, quotes, images, links; `![](appstream://id,...)` shows app
tiles). Blocked or unavailable apps are skipped. A broken curated file is skipped with a
note on the page; the other files still render. `examples/config/` has a full set.

**Live reload.** The config, blocklists, curated files and the local articles, feeds and images
they reference are watched (`notify`, 150 ms debounce, parent directories so atomic saves
are seen, plus the target of a file that is a symlink). Any change reloads everything: the Curated page, the visible catalog and the
open articles refresh without restarting; the sidebar entry appears or disappears.

**Not implemented.** `hooks` (shell hooks and their dialogs) and search biases are ignored;
`bazaar-hook://` tiles in articles are shown but do nothing when clicked.

## OS updates

The OS page exists when `org.freedesktop.sysupdate1` (systemd-sysupdated, systemd 257 or newer)
is on the system bus and has a host target, as on image-based systems. `sysupdate` reads the
targets, their versions and optional features, and works out whether an update is waiting; a
download and install, freeing up space, and switching a feature run as jobs in the same queue as
`flatpak` (`Op::SystemUpdate`, `SystemVacuum`, `SystemFeature`) and report progress as events.
After an install the window offers the restart through `org.freedesktop.login1` (`login`, which
needs no sysupdate); restarting and shutting down are unavailable while a job is writing firmware
or installing. A job that another program started is adopted into the queue (`Op::SystemFollow`)
so the state is read again when it ends; sysupdated does not say which target it is for, so it
stands for the OS only when the host is the only target, and how it ends never decides a job of
ours. When the automatic update runs is read from the sysupdate timer on
`org.freedesktop.systemd1`, the earlier of its calendar and monotonic triggers. Installing
an older version and freeing up space authorize through polkit. The page shows the running and
installed versions, every version on disk or on offer, features, system extensions and the
timer. The name of the OS (sidebar, banners) comes from `os-release`.

Without a sysupdate host target, `rpmostree` takes over when `/run/ostree-booted` exists and the
host has `rpm-ostree`. It fills the same `Overview`, so the page, the Updates row, the banner,
notifications and `--status` do not differ; sysupdate's other targets are still listed.

- It runs the `rpm-ostree` command (through `flatpak-spawn --host` in a sandbox) and not the
  daemon's D-Bus API: the daemon reports a transaction on a private socket in `/run`, which a
  Flatpak cannot reach.
- `upgrade --check` looks for an update and `status --json` lists the deployments. A check
  compares with the booted deployment only, so an update that is already staged is recognized by
  its deployment, commit or version, and only the restart is offered.
- The daemon asks polkit with the prompt allowed, for a check as well. A background check
  therefore asks `pkcheck` first and is skipped when it would prompt; the page then says "Not
  checked", and Refresh runs the check with the prompt.
- `Op::RpmOstreeUpgrade` runs `rpm-ostree upgrade` with a terminal as its stdout, as it prints
  no download progress otherwise. It is cancelled with an interrupt: the transaction belongs to
  the daemon and would survive the command being killed.
- An upgrade that another program started is not shown. Update joins it, as rpm-ostree attaches
  to an identical transaction; any other transaction makes it fail with rpm-ostree's own message.
- Going back to the previous deployment, and layering packages, are left to `rpm-ostree`.

## Firmware

The Firmware page exists when `org.freedesktop.fwupd` is on the system bus (fwupd 2.x); it is
what GNOME Firmware offers. `fwupd` parses the daemon's `a{sv}` dictionaries into typed models
(devices, releases, remotes, history, host security) and declares the client's feature flags so
the daemon reports device problems and sends requests. Reading blocks on D-Bus, so the store
reads on the background executor and again when the daemon signals a change (debounced).
Installing, verifying, activating, unlocking, enabling a remote and refreshing the metadata run
in the queue (`Op::Firmware*`), one at a time; the request fwupd makes during an update ("do
not power off", "replug the device") opens a dialog; one for after the update stays until it is
dismissed. Firmware that is applied only by a cold start offers to shut down, not to restart.

A release that goes back, repeats, carries a message, comes from a community remote, or touches
what encrypts the disk asks first. "Update all" queues the plain updates at once, skips devices
with a problem, and asks once, with the list, for the others. The page has the devices as a
tree, the releases on offer with their notes, the security report (HSI) with what changed since
the last boot, the update history, the firmware remotes (an agreement must be accepted before
enabling), and installing a `.cab` file (also reachable by opening one with emporio).

## Roadmap

1. **Now**: catalog, search, explore, app page, install/update/remove queue with progress, launch.
2. ~~Background daemon~~ (done): single instance and `--no-window` over zbus, keeps running
   after the window closes (`run-in-background`), periodic update checks with notifications,
   `org.gnome.Shell.SearchProvider2`, `.flatpakref` / `flatpak+https` handling.
3. ~~Flathub login and bookmarks~~ (done): see "Flathub account and bookmarks" below.
   ~~Addons and permissions on the app page~~ (done): see "Safety and add-ons" below.
4. ~~Packaging as a Flatpak~~ (done): `packaging/` manifest, see below.
5. ~~Permission overrides, portal permissions, new permissions of updates~~ (done): see
   "Permissions page" above.

## Flatpak packaging

`packaging/io.github.m0rf30.emporio.yml` repackages the released Linux tarballs on
`org.freedesktop.Platform//25.08`; there is no source build. The manifest names the latest
release: its two URLs and sha256 values are updated after each release. The release workflow
swaps the tarballs for the ones it has just built, so it needs no edit.

```
flatpak-builder --user --install --force-clean build-dir packaging/io.github.m0rf30.emporio.yml
```

Permissions: Wayland and fallback X11 (gpui uses either), IPC, DRI, network, `talk-name=org.freedesktop.Flatpak` (every
`flatpak` call runs as `flatpak-spawn --host`), `talk-name=org.freedesktop.Notifications`,
`own-name=io.github.m0rf30.emporio`, no extra permission for the keyring (the Secret portal), read-only `xdg-data/flatpak`, `/var/lib/flatpak` and
`host-etc` and `host-os` (distributor config in `/run/host/etc/emporio/` or
`/run/host/usr/share/emporio/`), writable
`xdg-data/flatpak/overrides` and `talk-name=org.freedesktop.impl.portal.PermissionStore` (the
Permissions page), `xdg-config/mimeapps.list` (the Default apps section) and read-only `xdg-data/applications`, and `system-talk-name` for `org.freedesktop.sysupdate1` (OS updates),
`org.freedesktop.fwupd` (firmware), `org.freedesktop.login1` (restart) and
`org.freedesktop.systemd1` (the update timer). Sandbox detection is
`/.flatpak-info`. Transactions run with `--watch-bus` (a cancel or quit stops the host process);
launching an app does not, so it outlives the store. The `.desktop`, D-Bus service (`Exec=`
rewritten to `/app/bin/emporio --no-window`), search provider ini, metainfo and SVG icon are
installed under `/app/share`. The autostart entry is not: a Flatpak has no `/etc/xdg/autostart`,
and the D-Bus service starts the background instance on the first shell search. `just install`
does not install it either; copy it to `/etc/xdg/autostart/` to opt in.
