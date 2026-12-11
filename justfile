# Name of the application's binary.
name := 'emporio'
# The unique ID of the application.
appid := 'io.github.m0rf30.emporio'

# Path to root file system, which defaults to `/`.
rootdir := ''
# The prefix for the `/usr` directory.
prefix := '/usr'
# The location of the cargo target directory.
cargo-target-dir := env('CARGO_TARGET_DIR', 'target')
# Binary to install. Defaults to an `emporio` binary next to the justfile (as shipped
# in release tarballs), falling back to the cargo release build. Override with
# `just bin-src=/path/to/emporio install`.
bin-src := if path_exists(justfile_directory() / name) == 'true' { justfile_directory() / name } else { cargo-target-dir / 'release' / name }

# Install destinations
base-dir := absolute_path(clean(rootdir / prefix))
bin-dst := base-dir / 'bin' / name
share-dst := base-dir / 'share'
desktop-dst := share-dst / 'applications' / appid + '.desktop'
metainfo-dst := share-dst / 'metainfo' / appid + '.metainfo.xml'
icon-dst := share-dst / 'icons' / 'hicolor' / 'scalable' / 'apps' / appid + '.svg'
search-provider-dst := share-dst / 'gnome-shell' / 'search-providers' / appid + '.search-provider.ini'
dbus-service-dst := share-dst / 'dbus-1' / 'services' / appid + '.service'
# Where the D-Bus service starts the binary from: the installed path without `rootdir`.
bin-exec := absolute_path(clean('/' / prefix)) / 'bin' / name

# Default recipe which runs `just build-release`
default: build-release

# Compiles with debug profile
build-debug *args:
    cargo build {{args}}

# Compiles with release profile
build-release *args: (build-debug '--release' args)

# Runs a clippy check
check *args:
    cargo clippy --workspace --all-targets {{args}} -- -D warnings

# Run the application for testing purposes
run *args:
    env RUST_BACKTRACE=full cargo run --release -p emporio-gpui -- {{args}}

# Installs the binary, desktop entry, metainfo, icon, search provider and D-Bus service
install:
    install -Dm0755 {{bin-src}} {{bin-dst}}
    install -Dm0644 data/{{appid}}.desktop {{desktop-dst}}
    install -Dm0644 data/{{appid}}.metainfo.xml {{metainfo-dst}}
    install -Dm0644 data/icons/hicolor/scalable/apps/{{appid}}.svg {{icon-dst}}
    install -Dm0644 data/{{appid}}.search-provider.ini {{search-provider-dst}}
    install -Dm0644 data/{{appid}}.service {{dbus-service-dst}}
    sed -i 's|^Exec=.*|Exec={{bin-exec}} --no-window|' {{dbus-service-dst}}

# Uninstalls installed files
uninstall:
    rm -f {{bin-dst}} {{desktop-dst}} {{metainfo-dst}} {{icon-dst}} {{search-provider-dst}} {{dbus-service-dst}}
