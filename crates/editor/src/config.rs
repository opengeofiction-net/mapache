//! Settings and the signed-in account, shared by the app and the CLI and
//! kept in the user's config folder
//! (macOS: ~/Library/Application Support/Mapache). The account file holds
//! only an OAuth token, never a password, and is readable by the user
//! alone.

use std::path::{Path, PathBuf};

use crate::Account;
use serde::{Deserialize, Serialize};

#[derive(Default, Serialize, Deserialize)]
pub struct Settings {
    /// The server data comes from and goes to (downloads, uploads, notes):
    /// "dev" (default), "live" or "ogf" (OpenGeofiction).
    #[serde(default)]
    pub server: String,
    /// Map style: "dark", "light" or a MapCSS file path.
    #[serde(default)]
    pub map_style: String,
    #[serde(default)]
    pub filters: Vec<SavedFilter>,
    /// Interface theme: "dark" (default) or "light".
    #[serde(default)]
    pub ui_theme: String,
    /// The interface's accent (selection, what is on), `#rrggbb`; empty:
    /// the default (the logo's yellow).
    #[serde(default)]
    pub accent_color: String,
    /// Links' color, `#rrggbb`; empty: the theme's own.
    #[serde(default)]
    pub link_color: String,
    /// Mapillary client token, for its street photos (optional).
    #[serde(default)]
    pub mapillary_token: String,
    /// Shortcut overrides: action id → "Cmd+Shift+K", or "" to unbind.
    #[serde(default)]
    pub keymap: std::collections::BTreeMap<String, String>,
    /// Whose default shortcuts the overrides go over: "josm", else
    /// Mapache's.
    #[serde(default)]
    pub keymap_preset: String,
    /// A left drag that starts on empty map: "pan" moves the map, else it
    /// selects with a box (Shift + drag always does, Alt + drag lassos).
    #[serde(default)]
    pub empty_drag: String,
    /// Two fingers moving on a trackpad: "pan" moves the map, else they
    /// zoom (pinching zooms either way, and so does Cmd/Ctrl + scroll).
    #[serde(default)]
    pub trackpad_scroll: String,
    /// Don't answer JOSM remote control requests on port 8111.
    #[serde(default)]
    pub remote_control_off: bool,
    /// Don't let AI agents connect (`mapache-cli mcp`, ADR 0014).
    #[serde(default)]
    pub agents_off: bool,
    /// What AI agents may do besides the open data (Automation → AI
    /// agents): open and save files, use the network.
    #[serde(default)]
    pub agents_files: bool,
    #[serde(default)]
    pub agents_network: bool,
    /// Let agents in without asking, with that access.
    #[serde(default)]
    pub agents_no_ask: bool,
    /// Clients let in without asking (by the name they give), with that
    /// access.
    #[serde(default)]
    pub agents_trusted: Vec<String>,
    /// How far (m) the 3D view reaches around where it looks (0: its
    /// usual 1 km).
    #[serde(default)]
    pub view3d_reach: u32,
    /// The 3D view in a window of its own (not inside the main one).
    #[serde(default)]
    pub view3d_window: bool,
    /// Where that window was: left, top, width, height (points).
    #[serde(default)]
    pub view3d_window_rect: Option<[f32; 4]>,
    /// Don't ask taginfo and the OSM wiki while tagging (suggestions from
    /// all of OSM, outdated tags).
    #[serde(default)]
    pub tag_hints_off: bool,
    /// The Overpass instance asked first (its endpoint); empty: the
    /// default, `mapache_io::overpass::PUBLIC`'s first.
    #[serde(default)]
    pub overpass: String,
    /// Don't follow a busy Overpass instance with the other public ones.
    #[serde(default)]
    pub overpass_no_fallback: bool,
    /// Panel sections opened or folded by the user (section id → open).
    #[serde(default)]
    pub open_sections: std::collections::BTreeMap<String, bool>,
    /// Choices made in panels, kept for next time (a form's values, by
    /// the form's id).
    #[serde(default)]
    pub panel_prefs: std::collections::BTreeMap<String, serde_json::Value>,
    /// Don't shade the map outside the downloaded areas.
    #[serde(default)]
    pub hide_download_bounds: bool,
    /// Don't draw which way selected ways go.
    #[serde(default)]
    pub hide_way_direction: bool,
    /// Don't mark one-way streets with arrows.
    #[serde(default)]
    pub hide_oneway_arrows: bool,
    /// Don't mark ways that aren't uploaded yet.
    #[serde(default)]
    pub hide_new_highlight: bool,
    /// Sidewalks module: color sidewalks and crossings by their surface.
    #[serde(default)]
    pub color_sidewalks: bool,
    /// Ontology module: the pack and profile whose accessibility ratings
    /// colour the map (`pack:profile`), if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accessibility_layer: Option<String>,
    /// Lanes module: don't draw roads with their lanes on the map.
    #[serde(default)]
    pub hide_lanes: bool,
    /// Lanes module: don't draw marked crossings on roads drawn with lanes.
    #[serde(default)]
    pub hide_zebras: bool,
    /// Lanes module: the side traffic drives on, "left" or "right"
    /// everywhere; empty: by place (left in the UK, Japan, India…).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub driving_side: String,
    /// Sidewalks module: road widths (m) by kind for roads without
    /// width=* or lanes=* (see mapache_mod_sidewalks DEFAULT_WIDTHS).
    #[serde(default)]
    pub sidewalk_road_widths: std::collections::BTreeMap<String, f64>,
    /// Starred presets (ids) and the ones used lately, newest first.
    #[serde(default)]
    pub favorite_presets: Vec<String>,
    #[serde(default)]
    pub recent_presets: Vec<String>,
    /// Interface language: "en", "es", or "" for the system's.
    #[serde(default)]
    pub language: String,
    /// Area downloads also fetch the missing members of the relations in
    /// them (Download Area bar → Whole relations).
    #[serde(default)]
    pub download_whole_relations: bool,
    /// Modules turned off (by id, e.g. "pt"); the rest are on.
    #[serde(default)]
    pub disabled_modules: Vec<String>,
    /// Modules that start off (opt-in) the user turned on.
    #[serde(default)]
    pub enabled_modules: Vec<String>,
    /// Validator checks, rule files and rules turned off, and checks off
    /// by default turned on (`on:<code>`); see
    /// mapache_validator::set_enabled.
    #[serde(default)]
    pub disabled_checks: Vec<String>,
    /// Warnings and notes ignored (see Editor::ignored).
    #[serde(default)]
    pub ignored_issues: Vec<String>,
    /// The user's own rules (written to a rule file, see MyRule).
    #[serde(default)]
    pub my_rules: Vec<MyRule>,
    /// Point icons on the map: off, groups hidden, and the user's rules
    /// (points matching `when` get `icon`).
    #[serde(default)]
    pub poi_icons_off: bool,
    #[serde(default)]
    pub poi_hidden_groups: Vec<String>,
    #[serde(default)]
    pub icon_rules: Vec<IconRule>,
    /// JOSM styles drawn on top of the map style, in order.
    #[serde(default)]
    pub style_layers: Vec<StyleLayer>,
    /// Options the user changed in map styles opened from a file, by the
    /// file's path (`setting::` in MapCSS).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub style_options: std::collections::BTreeMap<String, std::collections::BTreeMap<String, bool>>,
    /// Background imagery shown when the app opens: a built-in source id,
    /// "" for none; unset means OpenStreetMap Carto.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_imagery: Option<String>,
    /// No empty data layer to draw on when the app opens (or a session
    /// starts) with nothing else.
    #[serde(default)]
    pub start_layer_off: bool,
    /// No start window when the app opens (it still asks to recover
    /// unsaved edits, on its own).
    #[serde(default)]
    pub start_window_off: bool,
    /// Files and sessions opened or saved, the latest first.
    #[serde(default)]
    pub recent_files: Vec<Recent>,
    /// Downloads asked for (areas, queries), the latest first.
    #[serde(default)]
    pub recent_downloads: Vec<RecentDownload>,
    /// What was open when the app last closed, to pick it up again.
    #[serde(default)]
    pub last_work: Option<LastWork>,
    /// The start window's next tip.
    #[serde(default)]
    pub tip_next: usize,
    /// The version the app last opened as: another one says what's new.
    #[serde(default)]
    pub seen_version: String,
    /// Keys for imagery that needs one, by provider ("bing", "mapbox",
    /// "thunderforest").
    #[serde(default)]
    pub imagery_keys: std::collections::BTreeMap<String, String>,
    /// Imagery the user added by its address.
    #[serde(default)]
    pub custom_imagery: Vec<CustomImagery>,
}

/// An imagery source the user added by its address: slippy-map tiles
/// (`{zoom}`, `{x}`, `{y}`, `{-y}`, `{quadkey}`, `{switch:a,b}`) or a WMS
/// in Web Mercator (`{bbox}`, `{width}`, `{height}`, `{proj}`).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CustomImagery {
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub wms: bool,
    #[serde(default = "default_max_zoom")]
    pub max_zoom: u8,
    /// HTTP headers its server needs (a `Referer`…), as JOSM's
    /// custom-http-header.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub headers: std::collections::BTreeMap<String, String>,
}

fn default_max_zoom() -> u8 {
    22
}

/// Background imagery of a new session unless settings say otherwise.
pub const DEFAULT_IMAGERY: &str = "osm-carto";
/// The same on OpenGeofiction: its own map (Earth's would be no use).
pub const OGF_DEFAULT_IMAGERY: &str = "ogf-carto";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedFilter {
    pub query: String,
    pub mode: String,
    #[serde(default)]
    pub invert: bool,
    #[serde(default = "yes")]
    pub enabled: bool,
}

fn yes() -> bool {
    true
}

impl Settings {
    /// Put the saved style and filters into a view.
    pub fn apply_view(&self, view: &mut crate::View) {
        use mapache_core::filter::{Filter, FilterMode};
        if !self.map_style.is_empty() {
            view.style = self.map_style.clone();
        }
        view.filters.filters = self
            .filters
            .iter()
            .filter_map(|f| {
                let mut x = Filter::new(&f.query, FilterMode::parse(&f.mode).unwrap_or(FilterMode::Hide), f.invert).ok()?;
                x.enabled = f.enabled;
                Some(x)
            })
            .collect();
        view.version += 1;
    }

    /// Remember a view's style and filters.
    pub fn capture_view(&mut self, view: &crate::View) {
        self.map_style = view.style.clone();
        self.filters = view
            .filters
            .filters
            .iter()
            .map(|f| SavedFilter { query: f.text.clone(), mode: f.mode.name().into(), invert: f.invert, enabled: f.enabled })
            .collect();
    }
}

/// The config folder's `cache/`: what can be fetched again (tiles,
/// catalogs, the brand index, taginfo answers).
pub fn cache_dir() -> Option<PathBuf> {
    dir().map(|d| d.join("cache"))
}

/// The config folder (settings, account, autosaves).
pub fn dir() -> Option<PathBuf> {
    // Tests and scripted runs point this elsewhere.
    if let Some(d) = std::env::var_os("MAPACHE_CONFIG_DIR") {
        return Some(PathBuf::from(d));
    }
    if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support/Mapache"))
    } else if cfg!(windows) {
        std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("Mapache"))
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
            .map(|c| c.join("mapache"))
    }
}

fn read<T: for<'de> Deserialize<'de>>(name: &str, private: bool) -> Option<T> {
    read_file(&dir()?.join(name), private)
}

/// A config file read as JSON; `None` when it isn't there or doesn't read
/// (then it is copied to `<name>.bad` first, as the next save replaces
/// it). A `private` file readable by others is made the user's alone.
pub fn read_file<T: for<'de> Deserialize<'de>>(path: &Path, private: bool) -> Option<T> {
    let s = std::fs::read_to_string(path).ok()?;
    if private {
        make_private(path);
    }
    match serde_json::from_str(&s) {
        Ok(v) => Some(v),
        Err(e) => {
            keep_bad(path, &e.to_string());
            None
        }
    }
}

/// Keep a copy of a config file that didn't read as `<name>.bad`, so what
/// was in it isn't lost when the file is written again.
fn keep_bad(path: &Path, why: &str) {
    let mut bad = path.as_os_str().to_owned();
    bad.push(".bad");
    let bad = PathBuf::from(bad);
    match std::fs::copy(path, &bad) {
        Ok(_) => eprintln!("{}: {why} (a copy is kept in {})", path.display(), bad.display()),
        Err(e) => eprintln!("{}: {why} (no copy kept: {e})", path.display()),
    }
}

/// Make a file readable and writable by its owner only (unix).
fn make_private(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(m) = std::fs::metadata(path) {
            if m.permissions().mode() & 0o077 != 0 {
                let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
            }
        }
    }
    let _ = path;
}

fn write<T: Serialize>(name: &str, v: &T, private: bool) -> Result<(), String> {
    let d = dir().ok_or("no config folder")?;
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    let s = serde_json::to_string_pretty(v).map_err(|e| e.to_string())?;
    write_file(&d.join(name), &s, private)
}

/// Write a config file whole or not at all ([`mapache_io::atomic`]); a
/// `private` one readable by its owner only (unix) from the moment it
/// exists.
pub fn write_file(path: &Path, text: &str, private: bool) -> Result<(), String> {
    use mapache_io::atomic::{write_bytes, Keep};
    write_bytes(path, if private { Keep::Private } else { Keep::Durable }, text.as_bytes())
}

/// `value` as a JSON config file (indented), its folder made first:
/// [`write_file`]; read back with [`read_file`].
pub fn write_json<T: Serialize + ?Sized>(path: &Path, value: &T, private: bool) -> Result<(), String> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    write_file(path, &serde_json::to_string_pretty(value).map_err(|e| e.to_string())?, private)
}

/// Settings from a file. A field that doesn't read (a wrong type) is left
/// at its default and the others are kept; the file is then copied to
/// `settings.json.bad`.
fn load_settings(path: &Path) -> Settings {
    let Ok(text) = std::fs::read_to_string(path) else { return Settings::default() };
    make_private(path);
    let value: serde_json::Value = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(e) => {
            keep_bad(path, &e.to_string());
            return Settings::default();
        }
    };
    match lenient::<Settings>(value) {
        Ok((s, bad)) => {
            if !bad.is_empty() {
                keep_bad(path, &format!("left at their defaults, as they don't read: {}", bad.join(", ")));
            }
            s
        }
        Err(e) => {
            keep_bad(path, &e);
            Settings::default()
        }
    }
}

/// `T` from a JSON object whose fields each have a default: the fields
/// that don't read are left out (and named in the answer) instead of
/// failing the whole.
fn lenient<T: Default + Serialize + for<'de> Deserialize<'de>>(value: serde_json::Value) -> Result<(T, Vec<String>), String> {
    let whole = match serde_json::from_value::<T>(value.clone()) {
        Ok(t) => return Ok((t, Vec::new())),
        Err(e) => e.to_string(),
    };
    let (serde_json::Value::Object(fields), Ok(serde_json::Value::Object(base))) = (value, serde_json::to_value(T::default())) else { return Err(whole) };
    let (mut good, mut bad) = (serde_json::Map::new(), Vec::new());
    for (k, v) in fields {
        let mut one = base.clone();
        one.insert(k.clone(), v.clone());
        if serde_json::from_value::<T>(serde_json::Value::Object(one)).is_ok() {
            good.insert(k, v);
        } else {
            bad.push(k);
        }
    }
    serde_json::from_value(serde_json::Value::Object(good)).map(|t| (t, bad)).map_err(|e| e.to_string())
}

/// A file or a session opened or saved, and when (seconds since 1970).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Recent {
    pub path: PathBuf,
    pub at: u64,
}

/// A download asked for: the action and its parameters (to ask it again),
/// what it was, and when.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct RecentDownload {
    pub action: String,
    pub params: serde_json::Value,
    pub label: String,
    pub at: u64,
}

/// What was open when the app closed: files (data, reference layers, a
/// session), downloads to fetch again (fresh data, not the edits: those
/// are saved, uploaded or autosaved), the imagery (as a session keeps
/// it) and the view (lat, lon, meters per point).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct LastWork {
    #[serde(default)]
    pub files: Vec<PathBuf>,
    #[serde(default)]
    pub downloads: Vec<RecentDownload>,
    #[serde(default)]
    pub imagery: Vec<serde_json::Value>,
    #[serde(default)]
    pub view: Option<(f64, f64, f64)>,
}

impl LastWork {
    /// Nothing to pick up again.
    pub fn is_empty(&self) -> bool {
        self.files.is_empty() && self.downloads.is_empty()
    }
}

/// How many recent files and downloads are kept.
pub const RECENT_FILES: usize = 12;
pub const RECENT_DOWNLOADS: usize = 8;

/// `path` first in the recent files (once), at most [`RECENT_FILES`].
pub fn remember_file(list: &mut Vec<Recent>, path: &Path, at: u64) {
    list.retain(|r| r.path != path);
    list.insert(0, Recent { path: path.to_path_buf(), at });
    list.truncate(RECENT_FILES);
}

/// `d` first in the recent downloads (once: the same action and
/// parameters), at most [`RECENT_DOWNLOADS`].
pub fn remember_download(list: &mut Vec<RecentDownload>, d: RecentDownload) {
    list.retain(|r| !(r.action == d.action && r.params == d.params));
    list.insert(0, d);
    list.truncate(RECENT_DOWNLOADS);
}

impl Settings {
    pub fn load() -> Self {
        dir().map(|d| load_settings(&d.join("settings.json"))).unwrap_or_default()
    }
    pub fn save(&self) -> Result<(), String> {
        // Imagery keys and the Mapillary token are in it.
        write("settings.json", self, true)
    }
    /// The imagery source id to show at start, if any: unless chosen,
    /// the default map of the server in use.
    pub fn start_imagery(&self) -> Option<&str> {
        match self.start_imagery.as_deref() {
            None if self.server == "ogf" => Some(OGF_DEFAULT_IMAGERY),
            None => Some(DEFAULT_IMAGERY),
            Some("") => None,
            Some(id) => Some(id),
        }
    }
    /// Where downloads come from: the same server uploads go to.
    pub fn download_server(&self) -> mapache_io::osm_auth::Server {
        self.server()
    }
    /// The OAuth client id registered on `server`.
    /// Where uploads go.
    pub fn server(&self) -> mapache_io::osm_auth::Server {
        // Only "live" and "ogf" leave the development server (invariant U1).
        match self.server.as_str() {
            "live" => mapache_io::osm_auth::Server::live(),
            "ogf" => mapache_io::osm_auth::Server::ogf(),
            _ => mapache_io::osm_auth::Server::dev(),
        }
    }
}

/// Upload parts whose fate isn't known (`mapache_io::upload::Unsure`),
/// kept across sessions: uploads to their server are refused until each
/// is checked (`osm.upload_check`). Read from disk each time, so the app
/// and the CLI see each other's.
pub fn unsure_uploads() -> Vec<mapache_io::upload::Unsure> {
    read("upload-unsure.json", false).unwrap_or_default()
}

/// Keep an unsure part (replacing one for the same changeset).
pub fn keep_unsure(u: mapache_io::upload::Unsure) -> Result<(), String> {
    let mut all = unsure_uploads();
    all.retain(|x| !(x.server == u.server && x.changeset == u.changeset));
    all.push(u);
    write("upload-unsure.json", &all, false)
}

/// Forget an unsure part (checked): the one sent to `changeset` on the
/// server at `web`.
pub fn forget_unsure(web: &str, changeset: u64) -> Result<(), String> {
    let mut all = unsure_uploads();
    all.retain(|x| !(x.server == web && x.changeset == changeset));
    write("upload-unsure.json", &all, false)
}

/// The accounts signed in, on every server (development,
/// openstreetmap.org), several on one if the user has them, in the order
/// they were added; on each server one is the default (ADR 0024). Kept in accounts.json;
/// account.json, the single account of before, is read when there is no
/// accounts.json.
pub fn load_accounts() -> Vec<Account> {
    read::<Vec<Account>>("accounts.json", true).unwrap_or_else(|| read::<Account>("account.json", true).into_iter().collect())
}

/// The default account for the configured server, if signed in there.
pub fn load_account() -> Option<Account> {
    let web = Settings::load().server().web;
    crate::default_account(&load_accounts(), &web).cloned()
}

/// Keep `a`: in place of the same account (signed in again: a new token;
/// still the default if it was), else last. Returns whether it is new.
pub fn save_account(a: &Account) -> Result<bool, String> {
    let mut all = load_accounts();
    let new = match all.iter_mut().find(|x| x.same_as(a)) {
        Some(x) => {
            let default = x.default;
            *x = a.clone();
            x.default = default;
            false
        }
        None => {
            all.push(a.clone());
            true
        }
    };
    write_accounts(&all)?;
    Ok(new)
}

/// Forget `a` (sign out of it); if it was the default, the first of its
/// server's left becomes it.
pub fn remove_account(a: &Account) -> Result<(), String> {
    let mut all = load_accounts();
    all.retain(|x| !x.same_as(a));
    write_accounts(&all)
}

/// Make `a` its server's default (the order stays as they were added).
pub fn make_default_account(a: &Account) -> Result<(), String> {
    let mut all = load_accounts();
    if !all.iter().any(|x| x.same_as(a)) {
        return Err(format!("{} isn't signed in", a.user));
    }
    for x in all.iter_mut().filter(|x| x.server == a.server) {
        x.default = x.same_as(a);
    }
    write_accounts(&all)
}

fn write_accounts(all: &[Account]) -> Result<(), String> {
    write("accounts.json", &all, true)?;
    // The single account of before is in accounts.json now.
    match dir().map(|d| std::fs::remove_file(d.join("account.json"))) {
        Some(Err(e)) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
        _ => Ok(()),
    }
}

// ---------- validator rule files ----------

/// JOSM's tag-checker rule files (GPL, part of JOSM; downloaded on
/// request into the config folder, not shipped with Mapache).
pub const JOSM_RULES: &[&str] = &[
    "addresses", "combinations", "deprecated", "geometry", "highway", "multiple", "numeric", "relation", "religion", "territories", "unnecessary", "wikipedia",
];
const JOSM_RULES_URL: &str = "https://raw.githubusercontent.com/JOSM/josm/master/resources/data/validator/";

pub fn rules_dir() -> Option<PathBuf> {
    dir().map(|d| d.join("validator"))
}

/// An installed map style drawn over the base one (in `styles/<id>/`).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct StyleLayer {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub url: String,
    pub enabled: bool,
    /// The style's options the user changed (`setting::` in MapCSS).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub options: std::collections::BTreeMap<String, bool>,
}

/// The OSM wiki's tag documentation for use offline (see
/// mapache_io::wiki_pack), when downloaded.
pub fn wiki_pack_path() -> Option<PathBuf> {
    dir().map(|d| d.join("wiki-pack.json"))
}

/// The offline wiki, if downloaded and built by this version.
pub fn load_wiki_pack() -> Option<mapache_io::wiki_pack::Pack> {
    let p = mapache_io::wiki_pack::Pack::load(&wiki_pack_path()?).ok()?;
    (p.version >= mapache_io::wiki_pack::VERSION).then_some(p)
}

/// Check tags against where the offline wiki says they go (None: no
/// check).
pub fn use_wiki_pack(pack: Option<std::sync::Arc<mapache_io::wiki_pack::Pack>>) {
    mapache_validator::set_wiki_geometry(pack.map(|p| -> mapache_validator::TagGeometry { std::sync::Arc::new(move |k: &str, v: Option<&str>| p.geometry(k, v)) }));
}

/// Where installed styles live (a folder each).
pub fn styles_dir() -> Option<PathBuf> {
    dir().map(|d| d.join("styles"))
}

/// Points matching `when` (search syntax) show `icon` ("" for none).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct IconRule {
    pub when: String,
    pub icon: String,
}

/// A rule of the user's, made without writing MapCSS: objects matching
/// `when` (search syntax) on `on` must (or must not) have something.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MyRule {
    /// Which objects: a query like `highway` or `amenity=bench -name`.
    pub when: String,
    /// "" (any), "node", "way", "area" or "relation".
    #[serde(default)]
    pub on: String,
    /// "have" (key required), "not_have" (key not allowed), "one_of"
    /// (value among `arg`, separated by ;), "match" (value matches the
    /// regex `arg`), "not_with" (not together with the key `arg`).
    pub must: String,
    pub key: String,
    #[serde(default)]
    pub arg: String,
    /// "warning" (default), "error" or "info".
    #[serde(default)]
    pub severity: String,
    /// Shown in the issue; empty: one is made up.
    #[serde(default)]
    pub message: String,
    /// "key=value" to add as the fix (for "have").
    #[serde(default)]
    pub fix: String,
    #[serde(default = "yes")]
    pub enabled: bool,
}

impl MyRule {
    pub fn new() -> MyRule {
        MyRule { when: String::new(), on: String::new(), must: "have".into(), key: String::new(), arg: String::new(), severity: "warning".into(), message: String::new(), fix: String::new(), enabled: true }
    }

    /// The message when none is given ("highway without surface").
    pub fn default_message(&self) -> String {
        let (w, k, a) = (self.when.trim(), self.key.trim(), self.arg.trim());
        match self.must.as_str() {
            "not_have" => format!("{w} with {k}"),
            "one_of" => format!("{k} should be one of {}", a.replace(';', ", ")),
            "match" => format!("{k} doesn't match {a}"),
            "not_with" => format!("{k} together with {a}"),
            _ => format!("{w} without {k}"),
        }
    }

    pub fn summary(&self) -> String {
        let m = if self.message.trim().is_empty() { self.default_message() } else { self.message.trim().to_string() };
        format!("{} → {m}", self.when.trim())
    }

    /// The rule in MapCSS (JOSM's tag checker format).
    pub fn to_mapcss(&self) -> Result<String, String> {
        let q = mapache_core::query::Query::parse(self.when.trim())?;
        let key = self.key.trim();
        if key.is_empty() {
            return Err("missing the key".into());
        }
        let esc = mapache_core::text::escape_quotes;
        let re = |s: &str| s.replace('/', "\\/");
        let k = esc(key);
        let cond = match self.must.as_str() {
            "have" => format!("[!\"{k}\"]"),
            "not_have" => format!("[\"{k}\"]"),
            "one_of" => {
                let values: Vec<String> = self.arg.split(';').map(str::trim).filter(|v| !v.is_empty()).map(|v| regex::escape(v)).collect();
                if values.is_empty() {
                    return Err("missing the values".into());
                }
                format!("[\"{k}\"][\"{k}\"!~/^({})$/]", re(&values.join("|")))
            }
            "match" => {
                regex::Regex::new(self.arg.trim()).map_err(|e| format!("bad pattern: {e}"))?;
                format!("[\"{k}\"][\"{k}\"!~/{}/]", re(self.arg.trim()))
            }
            "not_with" => format!("[\"{k}\"][\"{}\"]", esc(self.arg.trim())),
            other => return Err(format!("unknown rule kind {other}")),
        };
        let on = Some(self.on.as_str()).filter(|s| !s.is_empty());
        let selectors: Vec<String> = q.to_mapcss(on).into_iter().map(|s| format!("{s}{cond}")).collect();
        let throw = match self.severity.as_str() {
            "error" => "throwError",
            "info" => "throwOther",
            _ => "throwWarning",
        };
        let message = if self.message.trim().is_empty() { self.default_message() } else { self.message.trim().to_string() };
        let mut body = format!("  {throw}: tr(\"{}\");\n  group: tr(\"My rules\");\n", esc(&message));
        if self.must == "have" {
            if let Some((fk, fv)) = self.fix.split_once('=').filter(|(k, _)| !k.trim().is_empty()) {
                body.push_str(&format!("  fixAdd: \"{}={}\";\n", esc(fk.trim()), esc(fv.trim())));
            }
        }
        Ok(format!("{} {{\n{body}}}\n", selectors.join(",\n")))
    }
}

/// The file the user's rules are written to (one rule set, "My rules").
pub const MY_RULES: &str = "mapache-my-rules";

/// Write the enabled rules to the rule folder (the validator reads them
/// with the other rule files). Rules that don't make sense are left out
/// and listed in the answer.
pub fn write_my_rules(rules: &[MyRule]) -> Result<Vec<String>, String> {
    let d = rules_dir().ok_or("no config folder")?;
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    let mut text = String::from("/* Mapache: the user's own rules (Settings → Validation). Written by the app; edits here are lost. */\nmeta { title: \"My rules\"; }\n\n");
    let mut bad = Vec::new();
    for r in rules.iter().filter(|r| r.enabled) {
        match r.to_mapcss() {
            Ok(m) => {
                text.push_str(&m);
                text.push('\n');
            }
            Err(e) => bad.push(format!("{}: {e}", r.summary())),
        }
    }
    mapache_io::atomic::write_bytes(&d.join(format!("{MY_RULES}.mapcss")), mapache_io::atomic::Keep::Durable, text.as_bytes())?;
    Ok(bad)
}

/// The user's hand-written MapCSS rules (Settings → Validation).
pub const MY_MAPCSS: &str = "mapache-custom";

/// A rule file's text ("" when there is none).
pub fn read_rule_file(name: &str) -> String {
    rules_dir().and_then(|d| std::fs::read_to_string(d.join(format!("{name}.mapcss"))).ok()).unwrap_or_default()
}

pub fn write_rule_file(name: &str, text: &str) -> Result<(), String> {
    let d = rules_dir().ok_or("no config folder")?;
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    mapache_io::atomic::write_bytes(&d.join(format!("{name}.mapcss")), mapache_io::atomic::Keep::Durable, text.as_bytes())
}

pub fn remove_rule_file(name: &str) -> Result<(), String> {
    let d = rules_dir().ok_or("no config folder")?;
    std::fs::remove_file(d.join(format!("{name}.mapcss"))).map_err(|e| e.to_string())
}

/// Download a rule file (MapCSS) into the rule folder. Blocks. Returns
/// its name.
pub fn download_rule_file(url: &str) -> Result<String, String> {
    let url = url.trim();
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return Err("the address must start with http:// or https://".into());
    }
    let body = mapache_io::http::get_text(url, "download failed")?;
    let set = mapache_validator::mapcss::RuleSet::parse("url", &body);
    if set.is_empty() {
        return Err(format!("no usable rules there ({} not supported)", set.skipped));
    }
    let name = format!("url-{}", mapache_io::url::file_slug(url, &[".mapcss", ".validator"], "rules"));
    write_rule_file(&name, &body)?;
    Ok(name)
}

/// Load every .mapcss rule file of the config folder into the validator.
/// Returns (files, rules, skipped).
pub fn load_rule_files() -> (usize, usize, usize) {
    let Some(d) = rules_dir() else { return (0, 0, 0) };
    let mut sets = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&d) {
        let mut paths: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "mapcss")).collect();
        paths.sort();
        for p in paths {
            if let Ok(src) = std::fs::read_to_string(&p) {
                let name = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                sets.push(std::sync::Arc::new(mapache_validator::mapcss::RuleSet::parse(&name, &src)));
            }
        }
    }
    let totals = (sets.len(), sets.iter().map(|s| s.len()).sum(), sets.iter().map(|s| s.skipped).sum());
    mapache_validator::set_rule_sets(sets);
    totals
}

/// Download JOSM's rule files into the config folder. Blocks.
pub fn download_josm_rules() -> Result<usize, String> {
    let d = rules_dir().ok_or("no config folder")?;
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    let mut n = 0;
    for name in JOSM_RULES {
        let body = mapache_io::http::get_text(&format!("{JOSM_RULES_URL}{name}.mapcss"), &format!("{name}.mapcss"))?;
        mapache_io::atomic::write_bytes(&d.join(format!("josm-{name}.mapcss")), mapache_io::atomic::Keep::Durable, body.as_bytes())?;
        n += 1;
    }
    Ok(n)
}

#[cfg(test)]
mod my_rule_tests {
    use super::MyRule;
    use mapache_core::{DataSet, LatLon, Meta, Prim};

    fn rule(when: &str, must: &str, key: &str, arg: &str) -> MyRule {
        MyRule { when: when.into(), must: must.into(), key: key.into(), arg: arg.into(), ..MyRule::new() }
    }

    /// Which of the objects the rule flags (by OSM id).
    fn flags(r: &MyRule, objects: &[&[(&str, &str)]]) -> Vec<i64> {
        let mut ds = DataSet::new();
        let ps: Vec<Prim> = objects
            .iter()
            .enumerate()
            .map(|(i, tags)| {
                let t = ds.make_tags(tags.iter().copied());
                Prim::Node(ds.load_node(Meta { id: i as i64 + 1, ..Default::default() }, t, LatLon::from_degrees(0.0, 0.0)))
            })
            .collect();
        ds.finish_load();
        let src = r.to_mapcss().unwrap();
        let set = mapache_validator::mapcss::RuleSet::parse("t", &src);
        assert_eq!((set.len(), set.skipped), (1, 0), "{src}");
        ps.into_iter().filter(|&p| !set.check(&ds, p).is_empty()).map(|p| ds.osm_id(p).id).collect()
    }

    #[test]
    fn rules_become_mapcss_that_works() {
        let objs: &[&[(&str, &str)]] = &[&[("highway", "residential")], &[("highway", "residential"), ("surface", "asphalt")], &[("amenity", "bench")]];
        assert_eq!(flags(&rule("highway", "have", "surface", ""), objs), [1]);
        assert_eq!(flags(&rule("highway", "not_have", "surface", ""), objs), [2]);
        assert_eq!(flags(&rule("highway", "one_of", "surface", "paved; gravel"), objs), [2]);
        assert_eq!(flags(&rule("highway", "match", "surface", "^a"), objs), Vec::<i64>::new());
        assert_eq!(flags(&rule("highway | amenity", "not_with", "highway", "surface"), objs), [2]);
        let mut fix = rule("amenity=bench", "have", "backrest", "");
        fix.fix = "backrest=yes".into();
        fix.severity = "error".into();
        let m = fix.to_mapcss().unwrap();
        assert!(m.contains("throwError: tr(\"amenity=bench without backrest\")") && m.contains("fixAdd: \"backrest=yes\""), "{m}");
        assert!(rule("highway", "match", "surface", "(").to_mapcss().is_err());
        assert!(rule("", "have", "surface", "").to_mapcss().is_err());
    }
}

#[cfg(test)]
mod file_tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mapache-config-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_wrongly_typed_setting_keeps_the_rest_and_the_file() {
        let d = temp("lenient");
        let path = d.join("settings.json");
        let text = r#"{"mapillary_token": "abc", "hide_lanes": "yes", "imagery_keys": {"bing": "k"}, "favorite_presets": 3}"#;
        std::fs::write(&path, text).unwrap();
        let s = load_settings(&path);
        assert_eq!(s.mapillary_token, "abc");
        assert_eq!(s.imagery_keys.get("bing").map(String::as_str), Some("k"));
        assert!(!s.hide_lanes && s.favorite_presets.is_empty());
        assert_eq!(std::fs::read_to_string(d.join("settings.json.bad")).unwrap(), text);

        // Not JSON at all: defaults, and the file is kept aside too.
        std::fs::write(&path, "{oops").unwrap();
        assert!(load_settings(&path).mapillary_token.is_empty());
        assert_eq!(std::fs::read_to_string(d.join("settings.json.bad")).unwrap(), "{oops");
        assert!(read_file::<Vec<String>>(&path, false).is_none());

        // A good file leaves no copy.
        let _ = std::fs::remove_file(d.join("settings.json.bad"));
        std::fs::write(&path, r#"{"hide_lanes": true}"#).unwrap();
        assert!(load_settings(&path).hide_lanes);
        assert!(!d.join("settings.json.bad").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn recent_files_once_latest_first_and_so_many() {
        let mut list = Vec::new();
        for i in 0..20 {
            remember_file(&mut list, Path::new(&format!("/d/{i}.osm")), i);
        }
        assert_eq!(list.len(), RECENT_FILES);
        assert_eq!(list[0].path, Path::new("/d/19.osm"));
        remember_file(&mut list, Path::new("/d/15.osm"), 99);
        assert_eq!((list[0].path.as_path(), list[0].at), (Path::new("/d/15.osm"), 99));
        assert_eq!(list.iter().filter(|r| r.path == Path::new("/d/15.osm")).count(), 1);
        assert_eq!(list.len(), RECENT_FILES);
    }

    #[test]
    fn recent_downloads_once_by_what_they_ask() {
        let d = |bbox: &str, at| RecentDownload { action: "osm.download".into(), params: serde_json::json!({ "bbox": bbox }), label: bbox.into(), at };
        let mut list = Vec::new();
        remember_download(&mut list, d("a", 1));
        remember_download(&mut list, d("b", 2));
        remember_download(&mut list, d("a", 3));
        assert_eq!(list.iter().map(|r| (r.label.as_str(), r.at)).collect::<Vec<_>>(), [("a", 3), ("b", 2)]);
        for i in 0..20 {
            remember_download(&mut list, d(&i.to_string(), i));
        }
        assert_eq!(list.len(), RECENT_DOWNLOADS);
    }

    #[test]
    fn mouse_and_trackpad_settings_are_kept() {
        let d = temp("mouse");
        let path = d.join("settings.json");
        // Not set: a drag on empty selects, two fingers zoom.
        std::fs::write(&path, "{}").unwrap();
        let s = load_settings(&path);
        assert_eq!((s.empty_drag.as_str(), s.trackpad_scroll.as_str()), ("", ""));
        let s = Settings { empty_drag: "pan".into(), trackpad_scroll: "pan".into(), ..s };
        std::fs::write(&path, serde_json::to_string(&s).unwrap()).unwrap();
        let back = load_settings(&path);
        assert_eq!((back.empty_drag.as_str(), back.trackpad_scroll.as_str()), ("pan", "pan"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn files_are_replaced_whole() {
        let d = temp("write");
        let path = d.join("off.json");
        write_file(&path, "[\"a\"]", false).unwrap();
        write_file(&path, "[\"b\"]", false).unwrap();
        assert_eq!(read_file::<Vec<String>>(&path, false).unwrap(), ["b"]);
        let left: Vec<_> = std::fs::read_dir(&d).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(left, ["off.json"]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[cfg(unix)]
    #[test]
    fn private_files_are_the_owners_alone() {
        use std::os::unix::fs::PermissionsExt;
        let d = temp("private");
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        // Written: a file readable by all is replaced by a private one.
        let path = d.join("settings.json");
        std::fs::write(&path, "{}").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        write_file(&path, "{}", true).unwrap();
        assert_eq!(mode(&path), 0o600);
        // Read: an accounts file of before, readable by all, is fixed.
        let accounts = d.join("accounts.json");
        std::fs::write(&accounts, "[]").unwrap();
        std::fs::set_permissions(&accounts, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(read_file::<Vec<Account>>(&accounts, true).unwrap().is_empty());
        assert_eq!(mode(&accounts), 0o600);
        let _ = std::fs::remove_dir_all(&d);
    }
}
