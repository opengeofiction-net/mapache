# Building Mapache

For building Mapache from source. To use it, download it instead:
[Getting started](guide/getting-started.md). Mapache is built with Cargo. Everything (fonts, presets,
styles) goes into the binary, so the editor is a single file.

## Run

```sh
cargo run --release -p mapache-app -- path/to/file.osm.pbf     # the editor
cargo run --release -p mapache-cli -- actions                  # list every action
```

Always use `--release` for real data. Mapache opens `.osm`, `.osm.bz2` and
`.osm.pbf`.

## macOS app

```sh
scripts/bundle-macos.sh             # target/dist/Mapache.app
scripts/bundle-macos.sh --install   # …and copy it to /Applications
scripts/bundle-macos.sh --quick     # the release profile, faster to build
scripts/bundle-macos.sh --target x86_64-apple-darwin   # Intel, from Apple silicon
```

The app is signed ad hoc: on another Mac, open it the first time with
right click → Open. Finder then opens `.osm`, `.osm.pbf` and `.osc` files
with Mapache.

## Linux and Windows

```sh
cargo build --release -p mapache-app -p mapache-cli
```

This builds `mapache` and `mapache-cli` (`.exe` on Windows). The builds
handed out use `--profile dist` instead (everything optimized and
stripped: smaller, faster to validate, slower to build), in
`target/dist/`. On Linux,
install the X11/Wayland/xkb development packages first
(`libxkbcommon-dev libwayland-dev libx11-dev libxcursor-dev libxrandr-dev
libxi-dev libgl1-mesa-dev`). Settings live in `%APPDATA%\Mapache` on
Windows and `~/.config/mapache` on Linux.

The repository's Build workflow (Actions → Build → Run workflow) builds the
app for Linux, Windows or macOS, each for x86_64 and arm64; it runs only
when started by hand.

## OAuth client ids

Signing in needs the OAuth 2 client id of an app registration on each
server. The build takes them from `MAPACHE_OSM_CLIENT_ID_LIVE`,
`MAPACHE_OSM_CLIENT_ID_DEV` and `MAPACHE_OSM_CLIENT_ID_OGF`
(OpenGeofiction, at https://opengeofiction.net); a build without one can't
sign in to that server. Set them in the environment or in an untracked
`.cargo/config.toml`:

```toml
[env]
MAPACHE_OSM_CLIENT_ID_LIVE = "…"
MAPACHE_OSM_CLIENT_ID_DEV = "…"
MAPACHE_OSM_CLIENT_ID_OGF = "…"
```

To register your own: on each server, My Settings → OAuth 2 applications →
Register, redirect URI `http://127.0.0.1:8765/callback`, permissions "read
user preferences", "modify the map", "modify notes" and "comment on
changesets", not confidential.

## Contact in the User-Agent

Set `MAPACHE_CONTACT` when building to add a URL or address where whoever
distributes that build can be reached:

```sh
MAPACHE_CONTACT=https://example.org/mapache cargo build --release -p mapache-app
```

The OSM API and Nominatim ask for it, and Wikidata allows more requests
with it.

## Licenses file

`scripts/third-party-licenses.sh` writes `THIRD-PARTY-LICENSES.txt`, which
the macOS bundle and the Linux and Windows builds ship. It needs
cargo-about (`cargo install cargo-about --locked --features cli`) and stops
on a crate whose license isn't accepted in `about.toml`.
