//! Mapache desktop app. A thin client of `mapache-editor`: it draws the
//! session state and turns every gesture, button and key into an action.

// A release build on Windows opens no console window behind the app.
#![cfg_attr(all(target_os = "windows", not(debug_assertions)), windows_subsystem = "windows")]

mod autosave;
mod brands_ui;
mod building_ui;
mod cache;
mod leave_ui;
mod start_ui;
mod tips;
mod changesets_ui;
mod continuity;
mod debug;
mod icons;
mod styles_ui;
mod poi;
mod wiki_ui;
mod wikidata;
mod history_ui;
mod history_list;
mod hours_ui;
mod i18n;
mod imagery;
mod loader;
#[cfg(target_os = "macos")]
mod macos_open;
mod map;
mod menus;
mod agents_ui;
mod scripts_ui;
mod traces_ui;
#[cfg(test)]
mod reference_doc;
mod keymap;
mod licenses_ui;
mod notes_ui;
mod object_menu;
mod ontology_ui;
mod analysis_ui;
mod outliner;
mod pictures;
mod photos;
mod query_ui;
mod remote;
mod agent;

/// What an agent asks for that runs as a background task (as when the
/// user does it), answered when it ends.
const AGENT_TASKS: &[&str] = &["file.open", "reference.open", "osm.download", "osm.update", "osm.download_referrers", "osm.download_object", "osm.update_areas", "relation.download_members", "osm.download_query", "osm.download_along", "osm.download_polygon", "osm.conflicts", "validator.get_josm_rules", "ontology.install"];
mod review;
mod session;
mod settings_ui;
mod tag_hints;
mod junction_ui;
mod lanes_ui;
mod lanes_marks;
mod lanes_mesh;
mod profile_ui;
mod replace_ui;
mod sidewalk_diagram;
mod crossings_ui;
mod palette;
mod props;
mod theme;
mod terrain;
mod throttle;
mod view3d;
mod shapes_ui;
mod view3d_gpu;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, Key, KeyboardShortcut, Modifiers, RichText, Vec2};
use mapache_core::{BBox, Command, LatLon, Prim};
use mapache_editor::{ActionCall, Editor, Event, Grants};
use serde_json::{json, Value};

use map::MapView;
use palette::{Palette, Pick};
use props::Props;
use crate::i18n::{tr, trf, trn, trnf};

/// Mapache is in beta: About Mapache says so beside the version (the
/// User-Agent and the changesets' `created_by` keep the bare version).
/// False when it leaves the beta.
const BETA: bool = true;

/// The version as About Mapache shows it: "2026.11.29 (beta)".
fn version_label() -> String {
    let v = env!("MAPACHE_VERSION");
    if BETA { trf("{v} (beta)", &[("v", &v)]) } else { v.to_string() }
}

fn main() -> eframe::Result {
    // Old macOS versions pass a "-psn_…" process id when launched from Finder.
    let files: Vec<PathBuf> = std::env::args().skip(1).filter(|a| !a.starts_with("-psn_")).map(PathBuf::from).collect();
    #[cfg(target_os = "macos")]
    {
        macos_open::name_the_app();
        macos_open::install();
    }
    // The window's size and place, panel widths, where dialogs were left and
    // which sections were folded come back next time (eframe keeps them in
    // the config folder). Scripted screenshots start from the defaults.
    let shot = std::env::var_os("MAPACHE_SCREENSHOT").is_some();
    let state = mapache_editor::config::dir().map(|d| d.join(if shot { "window-shot.ron" } else { "window.ron" }));
    if let (true, Some(f)) = (shot, &state) {
        let _ = std::fs::remove_file(f);
    }
    eframe::run_native(
        "Mapache",
        eframe::NativeOptions {
            // The first title is also the name the macOS menu bar shows when
            // run outside the app bundle; the window's own title follows
            // (update_title).
            viewport: egui::ViewportBuilder::default().with_inner_size([1400.0, 900.0]).with_title("Mapache").with_icon(icons::window_icon()),
            renderer: eframe::Renderer::Wgpu,
            persist_window: !shot,
            persistence_path: state,
            ..Default::default()
        },
        Box::new(move |cc| {
            cc.egui_ctx.set_theme(egui::Theme::Dark);
            theme::apply(&cc.egui_ctx);
            if std::env::var_os("MAPACHE_SCREENSHOT").is_some() {
                // Scripted shots: no fade-ins, windows are captured as they end up.
                cc.egui_ctx.all_styles_mut(|s| s.animation_time = 0.0);
            }
            Ok(Box::new(App::new(files, cc.egui_ctx.clone())))
        }),
    )
}

/// A background job (see `loader`).
enum Job {
    Open(PathBuf),
    Reference(PathBuf, loader::RefMeta),
    /// A download action's network part (`Editor::plan_download`).
    Download(mapache_editor::download::Download),
    SignIn(mapache_io::osm_auth::Server, String, String),
    /// Changes to send (`Editor::plan_upload`).
    Upload(mapache_editor::upload::Upload),
    Conflicts(String, Vec<(mapache_core::OsmType, i64, u32)>),
    History(mapache_core::OsmId),
    /// OSM data at a URL (remote control).
    Import(String),
    /// A read-only layer at a URL (remote control, `upload_policy=never`).
    ImportReference(String, loader::RefMeta),
    JosmRules,
    /// A rule file from a web address.
    RulesUrl(String),
    /// A JOSM style: url, folder id, title.
    InstallStyle(String, String, String),
    /// Reopen an autosave as the layer it was.
    Recover(autosave::Found),
}

/// Reference layer formats (everything else opens as OSM data).
const REFERENCE_EXTS: &[&str] = &["geojson", "json", "kml", "kmz", "shp", "gpx"];

impl Job {
    /// Open a file as OSM data or as a reference layer, by extension.
    fn for_path(p: PathBuf) -> Job {
        let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        if REFERENCE_EXTS.contains(&ext.as_str()) {
            Job::Reference(p, Default::default())
        } else {
            Job::Open(p)
        }
    }
}

/// A Mapache session file (.mapache)?
fn is_session(p: &std::path::Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("mapache"))
}

struct App {
    /// MAPACHE_TIMING: scale and frame time in the status bar.
    timing: bool,
    /// The map style before switching to wireframe (View menu toggle).
    before_wireframe: Option<String>,
    /// The changeset manager window.
    changesets: changesets_ui::ChangesetsWindow,
    /// Whether the active layer has changes to upload (for Review &
    /// Upload and the like), kept per layer and data generation.
    to_upload: throttle::Throttled<(u64, u64), bool>,
    /// The tools that apply to the selection (ids), for the layer, data
    /// generation, selection and tools they were checked with: the column
    /// and the radial menu ask every frame, a check can take a while.
    applicable: std::cell::RefCell<Option<(ApplicableKey, Vec<&'static str>)>>,
    /// Buildings in 3D (buildings module).
    view3d: view3d::View3d,
    /// The precision shapes window (shapes module), and whether to open
    /// again what was just put back on the map.
    shapes_win: shapes_ui::ShapesWindow,
    shapes_reopen: bool,
    /// Between the top bar and the status bar (last drawn): where a
    /// maximized window goes.
    room_top: f32,
    room_bottom: f32,
    editor: Editor,
    map: MapView,
    props: Props,
    palette: Palette,
    /// What the app listens for (derived from `keys`).
    keymap: Vec<(KeyboardShortcut, String)>,
    keys: keymap::Keymap,
    settings_win: settings_ui::SettingsWindow,
    /// Tool under the cursor last frame (contextual bar, radial, palette).
    hovered_tool: Option<String>,
    preview: Option<((String, Vec<Prim>, u64), Result<Command, String>)>,
    /// The panel's or map mode's call the preview was made for (to draw
    /// again when it changes after the panels).
    preview_asked: Option<String>,
    /// A widget had the keyboard last frame (Escape there leaves the
    /// field; it doesn't clear the selection too).
    had_focus: bool,
    /// The widget with the keyboard, and whether anything was typed in it
    /// since it got it: ⌘Z in a field nothing was typed in (one left
    /// focused after a tag was added) undoes on the map, not in the field.
    focus_seen: Option<egui::Id>,
    typed_in_field: bool,
    /// While a module's map mode is on: how many commands were done when it
    /// started (Backspace undoes back to there, no further).
    map_mode_base: Option<usize>,
    /// Settings changed while a value is being dragged: written to disk
    /// once the button is let go.
    settings_unsaved: bool,
    status: (String, Instant),
    /// Objects in the active layer (by layer uid and data generation).
    counts: throttle::Throttled<Option<(u64, u64)>, (usize, usize, usize)>,
    /// Side panels, each shown or hidden on its own (⌘B, ⌥⌘B).
    show_left: bool,
    show_right: bool,
    outliner: outliner::Outliner,
    review: review::ReviewPanel,
    settings: mapache_editor::config::Settings,
    /// The empty layer made at start (`add_start_layer`), while it is
    /// still empty: it goes when another layer comes.
    start_layer: Option<u64>,
    /// A new session began: the start layer is made once the editor is
    /// empty.
    start_layer_due: bool,
    zoom_pending: bool,
    /// A session just set the view: loads finishing after it (its
    /// reference layers) don't move it. Cleared by the next open.
    keep_view: bool,
    /// Area to frame once the map has a size (zooming needs the canvas).
    zoom_target: Option<BBox>,
    /// Frame the whole world once the map has a size (the start view).
    show_world: bool,
    debug: debug::Debug,
    menus: Vec<menus::Menu>,
    #[cfg(target_os = "macos")]
    native_menu: menus::native::NativeMenu,
    show_about: bool,
    licenses: licenses_ui::Licenses,
    /// The AI agents window (Automation menu).
    agents_window: agents_ui::AgentsWindow,
    /// Save Steps as Macro… and Run Macro… (Automation menu).
    script_save: scripts_ui::SaveWindow,
    script_run: scripts_ui::RunWindow,
    /// Your GPS traces (Layers → Reference → +).
    traces: traces_ui::TracesWindow,
    /// Calls whose network part runs on a thread (`Editor::prefetch`):
    /// run with what it gives once it ends.
    fetching: Vec<(String, loader::Pending<Result<Value, String>>)>,
    /// Metres on each side when downloading along a line.
    along_width: f64,
    imagery: imagery::Imagery,
    loading: Option<loader::Loading>,
    /// The layer (uid) the job loading was asked for on, if any: its
    /// result goes there, not to whichever layer is active by then.
    loading_for: Option<u64>,
    /// Background jobs waiting for the current one to finish, each with
    /// the layer it was asked for on.
    open_queue: Vec<(Job, Option<u64>)>,
    /// Editor view version the map's look reflects.
    view_version: u64,
    /// Parsed styles by name or path.
    styles: rustc_hash::FxHashMap<String, std::sync::Arc<mapache_render::mapcss::Style>>,
    /// Installed style layers: rules used and skipped.
    style_stats: rustc_hash::FxHashMap<String, (usize, usize)>,
    /// The options each installed style offers.
    style_options: rustc_hash::FxHashMap<String, Vec<mapache_render::mapcss::StyleSetting>>,
    autosave: autosave::Autosave,
    history_win: history_ui::HistoryWindow,
    photos: photos::Photos,
    /// Server picked in the download bar ("live", "dev" or "ogf"); None:
    /// the configured one.
    download_from: Option<&'static str>,
    /// JOSM-compatible remote control (port 8111), if it could listen.
    remote: Option<remote::Remote>,
    /// AI agents' connections (`mapache-cli mcp`), unless turned off.
    agents: Option<agent::Agents>,
    /// Another Mapache window serves agents: when this one last looked
    /// (it takes over once that one closes).
    agents_elsewhere: Option<Instant>,
    /// Why remote control isn't listening (port taken), for Settings.
    remote_error: Option<String>,
    /// What to do once a remote control download is in: select these
    /// objects (and frame them), add these tags to them.
    remote_after: Option<(Vec<mapache_core::OsmId>, Vec<(String, String)>, bool)>,
    /// Remote requests waiting for the user to allow them (see
    /// `remote::Command::needs_consent`), oldest first.
    remote_pending: Vec<remote::Command>,
    /// Imagery asked for by id (remote control), waiting for the catalog.
    remote_imagery: Vec<String>,
    /// The brand index loading (brands module): started once the module
    /// is on; its version, or why not.
    brands: Option<loader::Pending<Result<String, String>>>,
    brands_started: bool,
    /// An ontology being installed in the background: its result.
    onto_install: Option<loader::Pending<Result<Value, String>>>,
    /// Wikidata items of edited objects being looked up for the
    /// validator (`mapache_editor::wikidata_facts`).
    wikidata_facts: Option<std::sync::mpsc::Receiver<()>>,
    /// "Download with a query" window.
    query_win: query_ui::QueryWindow,
    replace_win: replace_ui::ReplaceWindow,
    /// Wiki cards for keys and tags.
    wiki: wiki_ui::Wiki,
    /// JOSM's style catalog.
    style_catalog: styles_ui::StyleCatalog,
    /// Parameters last used per tool (id → JSON params).
    tool_params: rustc_hash::FxHashMap<String, Value>,
    /// The last tool run with parameters, for the Adjust panel.
    last_tool: Option<LastTool>,
    /// Where the contextual tools are this frame (the Adjust panel goes
    /// beside them).
    tool_bar_rect: Option<egui::Rect>,
    /// Where each of the column's tools is (by id), as of the last frame:
    /// the Adjust panel lines up with its tool.
    tool_rects: Vec<(String, egui::Rect)>,
    /// The session file open or last saved (the window's title names it).
    session_path: Option<PathBuf>,
    /// The window's title as last set (sent again only when it changes).
    title: String,
    /// The accounts signed in, on every server, in the order added (one
    /// of each the default); the editor knows them all (`editor.accounts`).
    accounts: Vec<mapache_editor::Account>,
    notes: notes_ui::Notes,
    /// Quitting with unsaved changes: asking / confirmed.
    quit_asking: bool,
    quit_confirmed: bool,
    /// Quit asked during an upload: close once it has finished.
    quit_after_upload: bool,
    /// A new session was asked for with unsaved edits: asking.
    reset_asking: bool,
    /// The start window (and the tip it shows).
    start: start_ui::StartWindow,
    /// This version, opened for the first time (the start window says
    /// what's new).
    new_version: Option<String>,
    /// The downloads asked for since the session started, for picking the
    /// work up again next time.
    session_downloads: Vec<mapache_editor::config::RecentDownload>,
    /// Autosaves from a crashed session, offered at start.
    recover: Vec<(autosave::Found, bool)>,
    /// Autosaves being reopened, by file.
    recovering: Vec<autosave::Found>,
    /// Last data change, to validate once editing pauses.
    data_changed_at: Instant,
    ctx: egui::Context,
}

/// The optional modules this build has.
/// Every command id in the menus.
fn menu_ids(menus: &[menus::Menu]) -> Vec<String> {
    menus.iter().flat_map(|m| &m.entries).filter_map(|e| if let menus::Entry::Item { id, .. } = e { Some(id.clone()) } else { None }).chain(["app.settings".to_string()]).collect()
}

/// A tool as the column and the radial menu show it: id, name, key, icon.
type ToolEntry = (String, String, Option<String>, &'static str);
/// What the tools that apply were checked against: the layer, its data
/// generation, the selection and how many tools there were.
type ApplicableKey = (u64, u64, Vec<mapache_core::Prim>, usize);

impl App {
    /// Point icons follow the settings (on, groups, the user's rules).
    fn apply_poi_settings(&mut self) {
        let s = &self.settings;
        self.map.poi.on = !s.poi_icons_off;
        self.map.poi.hidden = s.poi_hidden_groups.clone();
        self.map.poi.rules = s.icon_rules.iter().filter_map(|r| mapache_core::query::Query::parse(&r.when).ok().map(|q| (q, r.icon.clone()))).collect();
        self.map.poi.version += 1;
        self.outliner.poi_on = self.map.poi.on;
        self.outliner.poi_hidden = self.map.poi.hidden.clone();
    }

    /// Save the settings; a failure says so in the status bar.
    fn save_settings(&mut self) {
        if let Err(e) = self.settings.save() {
            self.set_status(trf("⚠ settings not saved: {e}", &[("e", &e)]));
        }
    }

    /// Checks or rules changed: save, and validate again.
    fn after_rules_change(&mut self) {
        self.save_settings();
        self.editor.invalidate_issues();
        self.data_changed_at = Instant::now();
    }

    /// After a keymap change: rebind keys and menus, and save.
    fn apply_keys(&mut self) {
        self.menus = menus::spec(&self.editor, &self.keys);
        #[cfg(target_os = "macos")]
        {
            self.native_menu = menus::native::NativeMenu::install(&self.menus, self.ctx.clone());
        }
        self.keymap = self.keys.key_bindings(&menu_ids(&self.menus));
        self.settings.keymap = self.keys.overrides().clone();
        self.save_settings();
    }

    fn new(files: Vec<PathBuf>, ctx: egui::Context) -> Self {
        let opened_with_files = !files.is_empty();
        let mut editor = Editor::new();
        let settings = mapache_editor::config::Settings::load();
        // Every module, each as the user left it (opt-in ones off until
        // turned on), with the settings they read.
        mapache_modules::register(&mut editor, &settings, mapache_modules::chosen(&settings));
        // Interface language: the setting, else the system's (with the
        // user's preset packs, read in it).
        i18n::set(i18n::resolve(&settings.language));
        editor.set_language(i18n::current());
        editor.load_user_presets();
        let keys = keymap::Keymap::new(&editor, settings.keymap.clone(), &settings.keymap_preset);
        let menus = menus::spec(&editor, &keys);
        // On macOS the system menu bar owns the Cmd shortcuts.
        #[cfg(target_os = "macos")]
        let native_menu = menus::native::NativeMenu::install(&menus, ctx.clone());
        theme::set_light(&ctx, settings.ui_theme == "light");
        // The highlight is black for now (a color chosen before is kept in
        // the settings, unused).
        theme::set_colors(&ctx, None, theme::parse_hex(&settings.link_color));
        let keymap = keys.key_bindings(&menu_ids(&menus));

        let mut app = App {
            timing: std::env::var_os("MAPACHE_TIMING").is_some(),
            before_wireframe: None,
            changesets: Default::default(),
            to_upload: Default::default(),
            applicable: Default::default(),
            view3d: Default::default(),
            shapes_win: Default::default(),
            shapes_reopen: false,
            room_top: 0.0,
            room_bottom: 0.0,
            editor,
            map: MapView::default(),
            props: Props::default(),
            palette: Palette::default(),
            keymap,
            keys,
            settings_win: settings_ui::SettingsWindow::default(),
            hovered_tool: None,
            preview: None,
            preview_asked: None,
            had_focus: false,
            focus_seen: None,
            typed_in_field: false,
            map_mode_base: None,
            settings_unsaved: false,
            status: (tr("Ready").into(), Instant::now()),
            counts: Default::default(),
            show_left: true,
            show_right: true,
            outliner: outliner::Outliner::default(),
            review: review::ReviewPanel::default(),
            settings,
            start_layer: None,
            start_layer_due: false,
            zoom_pending: false,
            keep_view: false,
            zoom_target: None,
            show_world: true,
            debug: debug::Debug::from_env(),
            menus,
            #[cfg(target_os = "macos")]
            native_menu,
            show_about: false,
            licenses: Default::default(),
            agents_window: Default::default(),
            script_save: Default::default(),
            script_run: Default::default(),
            traces: Default::default(),
            fetching: Vec::new(),
            along_width: 100.0,
            imagery: imagery::Imagery::new(ctx.clone()),
            loading: None,
            open_queue: files.iter().filter(|p| !is_session(p)).cloned().map(|p| (Job::for_path(p), None)).collect(),
            loading_for: None,
            data_changed_at: Instant::now(),
            autosave: autosave::Autosave::default(),
            history_win: history_ui::HistoryWindow::default(),
            photos: photos::Photos::default(),
            download_from: None,
            remote: None,
            agents: None,
            agents_elsewhere: None,
            remote_error: None,
            remote_after: None,
            remote_pending: Vec::new(),
            remote_imagery: Vec::new(),
            brands: None,
            brands_started: false,
            onto_install: None,
            wikidata_facts: None,
            tool_params: Default::default(),
            query_win: Default::default(),
            replace_win: Default::default(),
            wiki: Default::default(),
            style_catalog: Default::default(),
            last_tool: None,
            tool_bar_rect: None,
            tool_rects: Vec::new(),
            accounts: Vec::new(),
            session_path: None,
            title: String::new(),
            notes: notes_ui::Notes::default(),
            quit_asking: false,
            quit_confirmed: false,
            quit_after_upload: false,
            reset_asking: false,
            start: start_ui::StartWindow::new(false, 0),
            new_version: None,
            session_downloads: Vec::new(),
            recover: Vec::new(),
            recovering: Vec::new(),
            view_version: u64::MAX,
            styles: rustc_hash::FxHashMap::default(),
            style_stats: rustc_hash::FxHashMap::default(),
            style_options: rustc_hash::FxHashMap::default(),
            ctx: ctx.clone(),
        };
        #[cfg(target_os = "macos")]
        macos_open::set_context(&ctx);
        app.update_title();
        app.accounts = mapache_editor::config::load_accounts();
        app.sync_account();
        app.photos.mapillary_token = app.settings.mapillary_token.clone();
        // The user's checks: what is off, their own rules (written out, so
        // the rule file always matches the settings).
        app.editor.ignored = app.settings.ignored_issues.iter().cloned().collect();
        if !app.settings.my_rules.is_empty() {
            let _ = mapache_editor::config::write_my_rules(&app.settings.my_rules);
        }
        mapache_editor::config::load_rule_files();
        if !app.autosave.disabled && (app.debug.screenshot.is_none() || std::env::var_os("MAPACHE_SHOW_RECOVERY").is_some()) {
            app.recover = autosave::recoverable().into_iter().map(|f| (f, true)).collect();
        }
        app.settings.apply_view(&mut app.editor.view);
        app.map.show_bounds = !app.settings.hide_download_bounds;
        app.map.show_direction = !app.settings.hide_way_direction;
        app.map.show_oneway = !app.settings.hide_oneway_arrows;
        app.map.color_sidewalks = app.settings.color_sidewalks;
        app.outliner.rating = app.settings.accessibility_layer.as_deref().and_then(|v| v.split_once(':')).map(|(a, b)| (a.to_string(), b.to_string()));
        app.map.show_lanes = !app.settings.hide_lanes;
        app.map.show_zebras = !app.settings.hide_zebras;
        app.map.drag_pans = app.settings.empty_drag == "pan";
        app.map.pad_pans = app.settings.trackpad_scroll == "pan";
        // The start window: unless turned off, or the app opened with
        // files, or for a scripted run (MAPACHE_TAB=start shows it there).
        let scripted = std::env::var_os("MAPACHE_SCREENSHOT").is_some() || std::env::var_os("MAPACHE_ACTIONS").is_some();
        let start = std::env::var("MAPACHE_TAB").is_ok_and(|t| t == "start") || (!app.settings.start_window_off && !opened_with_files && !scripted);
        app.start = start_ui::StartWindow::new(start, app.settings.tip_next);
        let version = env!("MAPACHE_VERSION").to_string();
        if app.settings.seen_version != version {
            app.new_version = (!app.settings.seen_version.is_empty()).then(|| version.clone());
        }
        if start || app.settings.seen_version != version {
            // The next tip next time; this version seen.
            app.settings.tip_next = app.settings.tip_next.wrapping_add(usize::from(start));
            app.settings.seen_version = version;
            if !scripted {
                app.save_settings();
            }
        }
        app.apply_poi_settings();
        app.props.favorites = app.settings.favorite_presets.clone();
        app.props.recent = app.settings.recent_presets.clone();
        app.props.hints.on = !app.settings.tag_hints_off;
        tag_hints::load_offline();
        mapache_editor::wikidata_facts::install();
        theme::load_folds(app.settings.open_sections.clone());
        theme::load_prefs(app.settings.panel_prefs.clone());
        // Remote control: not in scripted screenshot runs (they'd fight over
        // the port) unless asked.
        if app.debug.screenshot.is_none() || std::env::var_os("MAPACHE_REMOTE").is_some() {
            match remote::Remote::start(ctx.clone()) {
                Ok(r) => {
                    r.set_enabled(!app.settings.remote_control_off);
                    app.remote = Some(r);
                }
                Err(e) => app.remote_error = Some(e),
            }
        }
        // AI agents: the bridge for `mapache-cli mcp` (a random port; the
        // token in the config folder).
        if app.settings.view3d_reach > 0 {
            app.view3d.reach = app.settings.view3d_reach.clamp(500, 3000);
        }
        app.view3d.separate = app.settings.view3d_window;
        app.view3d.window_rect = app.settings.view3d_window_rect;
        // Always listening: turned off, agents hear so and why.
        app.start_agents(&ctx);
        // Background imagery to start with (OpenStreetMap Carto unless the
        // settings choose another or none).
        app.imagery.keys = app.settings.imagery_keys.clone();
        app.imagery.custom = app.settings.custom_imagery.clone();
        if let Some(src) = app.settings.start_imagery().and_then(|id| imagery::builtin().into_iter().find(|s| s.id == id)) {
            app.imagery.add(src);
        }
        app.add_start_layer();
        app.sync_look();
        // Sessions named on the command line (Finder's come as events).
        for p in files.into_iter().filter(|p| is_session(p)) {
            app.open_session(p);
        }
        app.start_next_load();
        app
    }

    /// An installed JOSM style (parsed once), with its images.
    fn style_layer(&mut self, id: &str) -> Option<std::sync::Arc<mapache_render::mapcss::Style>> {
        let key = format!("layer:{id}");
        if let Some(s) = self.styles.get(&key) {
            return Some(s.clone());
        }
        let dir = mapache_editor::config::styles_dir()?.join(id);
        let main = mapache_io::styles::main_file(&dir)?;
        let src = std::fs::read_to_string(dir.join(&main)).ok()?;
        match mapache_render::mapcss::Style::parse(&src) {
            Ok(s) => {
                let images = mapache_io::styles::images(&dir, &main).into_iter().collect();
                let options = self.settings.style_layers.iter().find(|l| l.id == id).map(|l| l.options.clone()).unwrap_or_default();
                let s = std::sync::Arc::new(s.with_images(images).with_settings(&options));
                self.style_stats.insert(id.to_string(), (s.rule_count(), s.skipped));
                self.style_options.insert(id.to_string(), s.settings.clone());
                self.styles.insert(key, s.clone());
                Some(s)
            }
            Err(e) => {
                self.set_status(format!("⚠ {id}: {e}"));
                None
            }
        }
    }

    /// Restyle the map (the style layers changed).
    fn restyle(&mut self) {
        self.styles.retain(|k, _| !k.contains('|'));
        self.view_version = self.view_version.wrapping_add(1_000_000);
        self.sync_look();
    }

    /// Styles with zoom ranges follow the zoom level.
    fn sync_zoom(&mut self) {
        let z = self.map.look.style.uses_zoom.then(|| mapache_render::mapcss::zoom_of(self.map.scale));
        if z != self.map.look.zoom {
            let mut look = self.map.look.clone();
            look.zoom = z;
            self.map.look = look;
        }
    }

    /// Bring the map's style and filters in line with the editor's view,
    /// and remember them.
    fn sync_look(&mut self) {
        if self.view_version == self.editor.view.version {
            return;
        }
        self.view_version = self.editor.view.version;
        let name = self.editor.view.style.clone();
        let style = match self.styles.get(&name) {
            Some(s) => Ok(s.clone()),
            None => {
                let parsed = match name.as_str() {
                    "dark" => Ok(mapache_render::mapcss::Style::dark()),
                    "light" => Ok(mapache_render::mapcss::Style::light()),
                    "wireframe" => Ok(mapache_render::mapcss::Style::wireframe()),
                    path => std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}")).and_then(|src| mapache_render::mapcss::Style::parse(&src).map_err(|e| format!("{path}: {e}"))).map(|s| {
                        // Images next to the file, and the user's options.
                        let file = std::path::Path::new(path);
                        let images = match (file.parent(), file.file_name()) {
                            (Some(dir), Some(name)) => mapache_io::styles::images(dir, std::path::Path::new(name)).into_iter().collect(),
                            _ => Default::default(),
                        };
                        let options = self.settings.style_options.get(path).cloned().unwrap_or_default();
                        let s = s.with_images(images).with_settings(&options);
                        self.style_options.insert(format!("main:{path}"), s.settings.clone());
                        s
                    }),
                };
                parsed.map(|s| {
                    let s = std::sync::Arc::new(s);
                    self.styles.insert(name.clone(), s.clone());
                    s
                })
            }
        };
        let style = match style {
            Ok(s) => s,
            Err(e) => {
                self.warn(e);
                self.map.look.style.clone()
            }
        };
        // JOSM styles on top, in order (not over the wireframe: it is
        // the bare geometry).
        self.map.wireframe = name == "wireframe";
        let layers: Vec<String> = if self.map.wireframe { Vec::new() } else { self.settings.style_layers.iter().filter(|l| l.enabled).map(|l| l.id.clone()).collect() };
        let style = if layers.is_empty() {
            style
        } else {
            let key = format!("{name}|{}", layers.join("|"));
            match self.styles.get(&key) {
                Some(s) => s.clone(),
                None => {
                    let loaded: Vec<std::sync::Arc<mapache_render::mapcss::Style>> = layers.iter().filter_map(|id| self.style_layer(id)).collect();
                    let refs: Vec<&mapache_render::mapcss::Style> = loaded.iter().map(|s| s.as_ref()).collect();
                    let s = std::sync::Arc::new(style.stack(&refs));
                    self.styles.insert(key, s.clone());
                    s
                }
            }
        };
        let zoom = style.uses_zoom.then(|| mapache_render::mapcss::zoom_of(self.map.scale));
        self.map.look = mapache_render::Look { style, filters: std::sync::Arc::new(self.editor.view.filters.clone()), zoom, highlight_new: !self.settings.hide_new_highlight };
        self.settings.capture_view(&self.editor.view);
        self.save_settings();
        self.ctx.request_repaint();
    }

    fn uploading(&self) -> bool {
        self.loading.as_ref().is_some_and(|l| l.is_upload())
    }

    /// The editor knows every account; a pick in the Review panel of one
    /// no longer signed in there goes.
    fn sync_account(&mut self) {
        self.editor.accounts = self.accounts.clone();
        for chosen in [&mut self.review.upload_as, &mut self.notes.as_user] {
            if chosen.as_deref().is_some_and(|u| self.editor.account(Some(u)).is_err()) {
                *chosen = None;
            }
        }
    }

    fn sign_in(&mut self, server: mapache_io::osm_auth::Server) {
        self.sign_in_for(server, mapache_io::osm_auth::SCOPES.to_string());
    }

    /// Sign in through the browser with `scopes`, through Mapache's own
    /// app registration on the server.
    fn sign_in_for(&mut self, server: mapache_io::osm_auth::Server, scopes: String) {
        match mapache_io::osm_auth::client_id(&server) {
            None => self.set_status(trf("⚠ This build can't sign in to the {server}: it was built without an app registration there", &[("server", &tr(&server.name))])),
            Some(id) => {
                self.queue_job(Job::SignIn(server, id.to_string(), scopes));
                self.set_status(tr("Allow Mapache in the browser").into());
            }
        }
    }

    fn sign_out(&mut self, a: &mapache_editor::Account) {
        self.accounts.retain(|x| !x.same_as(a));
        self.sync_account();
        match mapache_editor::config::remove_account(a) {
            Ok(()) => self.set_status(trf("Signed out of {user}", &[("user", &a.user)])),
            Err(e) => self.warn(e),
        }
    }

    /// The account `user` on the server at `web`, if signed in there.
    fn account_named(&self, web: &str, user: &str) -> Option<mapache_editor::Account> {
        self.accounts.iter().find(|a| a.server == web && a.user == user).cloned()
    }

    /// The configured server's default account, if signed in there.
    fn account(&self) -> Option<mapache_editor::Account> {
        self.editor.account(None).ok()
    }

    /// The account uploads go as: the one picked in the Review panel, else
    /// the default.
    fn upload_account(&self) -> Option<mapache_editor::Account> {
        self.editor.account(self.review.upload_as.as_deref()).ok()
    }

    /// Compare local edits with the server, in the background.
    fn check_conflicts(&mut self) {
        self.check_conflicts_of(self.editor.layer().map(|l| l.uid));
    }

    /// Compare the edits of layer `target` with the server.
    fn check_conflicts_of(&mut self, target: Option<u64>) {
        let Some(uid) = target else { return };
        if let Some((api, objs)) = self.editor.with_layer(uid, |ed| ed.conflict_query()).flatten() {
            if objs.is_empty() {
                self.set_status(tr("Nothing to check: no edits to existing objects").into());
            } else {
                self.queue_job_for(Job::Conflicts(api, objs), target);
            }
        }
    }

    /// Apply what a background job brought to the layer it was asked
    /// for (whichever is active now); when that layer is closed, nothing
    /// is applied, and the status says so.
    fn on_target<R>(&mut self, target: Option<u64>, f: impl FnOnce(&mut Editor) -> R) -> Option<R> {
        let r = target.and_then(|uid| self.editor.with_layer(uid, f));
        if r.is_none() {
            self.set_status(tr("⚠ The layer this was for is closed: what came back is left out").into());
        }
        r
    }

    fn start_upload(&mut self) {
        // One job at a time: an update or a download still on its way
        // would change the data being uploaded.
        if self.loading.is_some() || !self.open_queue.is_empty() {
            self.set_status(tr("⚠ Wait for the download or task in progress to finish before uploading").into());
            return;
        }
        // The review's choices as `osm.upload`'s params: the editor checks
        // and prepares them as for a script.
        if self.upload_account().is_none() {
            self.set_status(tr("⚠ Sign in first").into());
            return;
        }
        let mut p = json!({
            "comment": self.review.comment(),
            "source": self.review.source(),
            "review": self.review.review_requested(),
            "tags": self.review.extra_tags().iter().map(|(k, v)| (k.clone(), json!(v))).collect::<serde_json::Map<String, Value>>(),
            "keep_open": self.review.keep_open(),
        });
        if let Some(id) = self.review.upload_into {
            p["changeset"] = json!(id);
        }
        if let Some(u) = &self.review.upload_as {
            p["account"] = json!(u);
        }
        if self.review.only_selection {
            let ids: Vec<String> = self.selected_ids();
            p["ids"] = json!(ids);
        }
        match self.editor.plan_upload(&p) {
            Ok(u) => self.queue_job(Job::Upload(u)),
            Err(e) => self.set_status(trf("⚠ Can't upload: {why}", &[("why", &i18n::tr_msg(&e))])),
        }
    }

    fn run(&mut self, mut call: ActionCall) {
        if self.uploading() {
            self.set_status(tr("⚠ Wait for the upload to finish").into());
            return;
        }
        // Long actions run in the background (same parameters as the editor
        // actions, so scripts and the UI stay interchangeable).
        match call.action.as_str() {
            // Unsaved edits: ask first. Then the app forgets what belonged
            // to the session too, and the editor empties.
            "session.reset" => {
                // Ask first whenever something is open (not only unsaved
                // edits); scripts pass "force".
                let open = !self.editor.layers().is_empty() || !self.editor.references().is_empty() || !self.photos.layers.is_empty() || self.notes.enabled;
                if !call.params["force"].as_bool().unwrap_or(false) && open {
                    self.reset_asking = true;
                    return;
                }
                self.reset_app_session();
                call.params = json!({ "force": true });
            }
            // Downloads: planned by the editor (params checked, what the
            // selection gives made explicit), fetched on the loader
            // thread, applied and journaled when they come back.
            id if mapache_editor::download::DOWNLOADS.contains(&id) => {
                let mut params = call.params.clone();
                let area = matches!(id, "osm.download" | "osm.download_polygon" | "osm.download_along");
                // The Download Area bar's pick of a server, for this one.
                if area && params.get("server").is_none() {
                    if let Some(s) = self.download_from {
                        params["server"] = json!(s);
                    }
                }
                if id == "osm.download_along" && params.get("width").is_none() {
                    params["width"] = json!(self.along_width);
                }
                self.remember_download(id, &params);
                match self.editor.plan_download(id, &params) {
                    Some(Ok(d)) => self.queue_job(Job::Download(d)),
                    Some(Err(e)) => self.warn(e),
                    None => {}
                }
                return;
            }
            "file.open" | "reference.open" => {
                if let Some(p) = call.params.get("path").and_then(Value::as_str) {
                    let p = PathBuf::from(p);
                    self.queue_job(if call.action == "reference.open" { Job::Reference(p, loader::RefMeta::from_params(&call.params)) } else { Job::Open(p) });
                }
                return;
            }
            // The user's geotagged photos: {"path"} of a folder (else one
            // is asked for).
            "photos.add_folder" => {
                let dir = call.params.get("path").and_then(Value::as_str).map(PathBuf::from).or_else(|| rfd::FileDialog::new().set_title(tr("Folder with geotagged photos")).pick_folder());
                if let Some(d) = dir {
                    self.add_photo_folder(&d);
                }
                return;
            }
            // Sessions are the app's (imagery, view): {"path"}.
            "session.save" | "session.open" => {
                match call.params.get("path").and_then(Value::as_str).map(PathBuf::from) {
                    Some(p) if call.action == "session.save" => self.save_session(p),
                    Some(p) => self.open_session(p),
                    None => self.set_status(tr("⚠ Give the session file's \"path\"").into()),
                }
                return;
            }
            // Frame some places: {"points": [[lat, lon], …]}, with at least
            // "meters" (default 80) around them so close ones keep context.
            "view.fit" => {
                let mut b = mapache_core::BBox::EMPTY;
                for p in call.params["points"].as_array().into_iter().flatten() {
                    if let Some(q) = p[0].as_f64().zip(p[1].as_f64()).and_then(|(lat, lon)| mapache_core::LatLon::checked(lat, lon)) {
                        b.extend(q);
                    }
                }
                if !b.is_empty() {
                    let meters = call.params["meters"].as_f64().unwrap_or(80.0).max(1.0);
                    self.map.zoom_to(b);
                    let side = self.map.rect.width().min(self.map.rect.height()).max(1.0) as f64;
                    self.map.scale = self.map.scale.max(meters / side);
                    // This framing wins over one still pending from a load.
                    self.view_set();
                }
                return;
            }
            // A script from a file: run at once when named (a script, an
            // agent), else picked and shown first (what it does and
            // reaches), to run or not.
            "app.run_script" => {
                let named = call.params.get("path").and_then(Value::as_str).map(PathBuf::from);
                let path = named.clone().or_else(|| rfd::FileDialog::new().add_filter("JSON", &["json"]).pick_file());
                if let Some(p) = path {
                    let name = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "script".into());
                    match std::fs::read_to_string(&p).map_err(|e| e.to_string()).and_then(|s| serde_json::from_str::<Vec<ActionCall>>(&s).map_err(|e| e.to_string())) {
                        Ok(calls) if named.is_some() => self.run_script(&name, calls),
                        Ok(calls) => {
                            let mut access: Vec<String> = calls.iter().flat_map(|c| self.editor.access_of(&c.action, &c.params)).collect();
                            access.sort();
                            access.dedup();
                            self.script_run.show(name, calls, access);
                        }
                        Err(e) => self.set_status(trf("⚠ {name}: not a macro ({e})", &[("name", &name), ("e", &e)])),
                    }
                }
                return;
            }
            // Settings, at a section ("modules", "map"…).
            "app.settings" => {
                match call.params["section"].as_str() {
                    Some(s) => self.settings_win.show_section(s),
                    None => self.settings_win.show(),
                }
                return;
            }
            // In the background, with progress in Settings.
            "tag.wiki_offline" => {
                let remove = call.params["remove"].as_bool().unwrap_or(false);
                tag_hints::offline_action(&self.ctx, remove);
                if !remove {
                    self.settings_win.show_section("interface");
                }
                return;
            }
            // The app shows a card instead of answering with data.
            "tag.wiki" => {
                let key = call.params["key"].as_str().unwrap_or_default().to_string();
                let value = call.params["value"].as_str().map(str::to_string);
                let ctx = self.ctx.clone();
                self.wiki.show(&ctx, &key, value.as_deref());
                return;
            }
            // The app's own commands (from a panel, a script, the debug
            // hooks): no parameters.
            id if id.starts_with("app.") || id.starts_with("ui.") || (id.starts_with("view.") && !self.editor.actions().iter().any(|a| a.id == id)) => {
                let id = id.to_string();
                self.run_app_command(&id);
                return;
            }
            _ => {}
        }
        // Tools with parameters run with the values last used, and can be
        // adjusted afterwards (the "Adjust" panel).
        let tool = call.action.strip_prefix("tool.").map(str::to_string).filter(|id| self.editor.tool(id).is_some_and(|t| !t.info().params.is_empty()));
        if let Some(id) = &tool {
            if call.params.is_null() {
                if let Some(p) = self.tool_params.get(id) {
                    call.params = p.clone();
                }
            }
        }
        let selection_before: Vec<String> = match self.editor.layer() {
            Some(l) if tool.is_some() => l.ds.id_strings(l.selection.iter().copied()),
            _ => Vec::new(),
        };
        let is_open = call.action == "file.open";
        let is_goto = call.action == "selection.set" && call.params.get("ids").and_then(Value::as_array).is_some_and(|a| a.len() == 1);
        let preset_used = (call.action == "preset.apply").then(|| call.params["preset"].as_str().map(str::to_string)).flatten();
        match self.editor.run(&call) {
            Ok(v) => {
                if call.action == "tool.shape_apply" {
                    self.shapes_reopen = true;
                }
                // Untagged: the fix is a choice, the feature types offered.
                if call.action == "issue.fix" && v["choose_type"].as_bool() == Some(true) {
                    self.show_right = true;
                    self.props.open_type_search();
                }
                if call.action == "view3d.export" {
                    let file = std::path::Path::new(v["path"].as_str().unwrap_or("")).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
                    self.set_status(i18n::trnf("Exported {n} triangle to {file}", "Exported {n} triangles to {file}", v["triangles"].as_u64().unwrap_or(0) as usize, &[("file", &file)]));
                }
                if call.action == "preset.add_pack" {
                    self.set_status(i18n::trnf("{n} preset from {name}", "{n} presets from {name}", v["presets"].as_u64().unwrap_or(0) as usize, &[("name", &v["name"].as_str().unwrap_or(""))]));
                }
                if is_open {
                    self.zoom_pending = true;
                    self.keep_view = false;
                    let secs = v["millis"].as_f64().unwrap_or(0.0) / 1000.0;
                    self.set_status(trf("Opened in {s} s", &[("s", &format!("{secs:.1}"))]));
                }
                let _ = is_goto;
                // Recently used presets, wherever they were applied from.
                if let Some(id) = preset_used {
                    self.props.note_used(&id);
                    self.settings.recent_presets = self.props.recent.clone();
                    self.save_settings();
                }
                if let (Some(id), Some(l), true) = (tool, self.editor.layer(), v["changed"] == json!(true)) {
                    let params = if call.params.is_null() { json!({}) } else { call.params.clone() };
                    self.tool_params.insert(id.clone(), params.clone());
                    self.last_tool = Some(LastTool { id, params, selection: selection_before, layer: l.uid, step: l.history.len_done(), at: None });
                }
            }
            Err(e) => self.warn(e),
        }
    }

    /// The "Adjust" panel of the last tool run: its parameters, live. A
    /// change undoes the tool and runs it again on the same selection.
    fn adjust_panel(&mut self, ctx: &egui::Context) {
        let Some(last) = &self.last_tool else { return };
        // Only while that run is still the last step of the active layer.
        let current = self.editor.layer().is_some_and(|l| l.uid == last.layer && l.history.len_done() == last.step);
        let Some(tool) = self.editor.tool(&last.id).filter(|_| current) else {
            self.last_tool = None;
            return;
        };
        let info = tool.info();
        let mut params = last.params.clone();
        let mut changed = false;
        let mut close = false;
        // Beside the contextual tools, at the height of its own (else at
        // the top, under the scale bar).
        let top = self.map_top_left();
        let at = self.tool_rects.iter().find(|(id, _)| *id == last.id).map(|(_, r)| r.top() - theme::MARGIN);
        let pos = last.at.unwrap_or(match self.tool_bar_rect {
            Some(r) => egui::pos2(r.right() + theme::space::S, at.unwrap_or(top.y).max(top.y)),
            None => top,
        });
        egui::Area::new(egui::Id::unique("adjust_last")).fixed_pos(pos).pivot(egui::Align2::LEFT_TOP).order(egui::Order::Background).show(ctx, |ui| {
            theme::card_frame(ui.style()).show(ui, |ui| {
                ui.set_width(240.0);
                theme::panel_title(ui, tr(info.name), |ui| {
                    if crate::theme::icon_button(ui, "x").on_hover_text(tr("Close")).clicked() {
                        close = true;
                    }
                });
                egui::Grid::new("adjust_params").num_columns(2).spacing([theme::space::M, theme::space::S]).show(ui, |ui| {
                    for spec in &info.params {
                        ui.label(tr(spec.label));
                        match spec.kind {
                            mapache_tools::ParamKind::Number { default, min, max, unit } => {
                                let mut v = params.get(spec.name).and_then(Value::as_f64).unwrap_or(default);
                                let speed = ((max - min) / 400.0).max(0.01);
                                if ui.add(egui::DragValue::new(&mut v).range(min..=max).speed(speed).suffix(format!(" {unit}"))).changed() {
                                    params[spec.name] = json!(v);
                                    changed = true;
                                }
                            }
                            mapache_tools::ParamKind::Bool { default } => {
                                let mut v = params.get(spec.name).and_then(Value::as_bool).unwrap_or(default);
                                if ui.checkbox(&mut v, "").changed() {
                                    params[spec.name] = json!(v);
                                    changed = true;
                                }
                            }
                            mapache_tools::ParamKind::Text { default } => {
                                // Applied when left (Enter or another field).
                                let id = egui::Id::unique(("adjust_text", spec.name));
                                let shown = params.get(spec.name).and_then(Value::as_str).unwrap_or(default).to_string();
                                let width = crate::theme::ROW * 6.0;
                                if let Some(v) = crate::theme::commit_field(ui, id, &shown, |ui, buf| ui.add(egui::TextEdit::singleline(buf).desired_width(width))) {
                                    params[spec.name] = json!(v);
                                    changed = true;
                                }
                            }
                            mapache_tools::ParamKind::Choice { default, options } => {
                                let v = params.get(spec.name).and_then(Value::as_str).unwrap_or(default).to_string();
                                let label = options.iter().find(|o| o.0 == v).map_or(v.clone(), |o| tr(o.1).to_string());
                                egui::ComboBox::from_id_salt(("adjust_choice", spec.name)).selected_text(label).show_ui(ui, |ui| {
                                    for (value, name) in options.iter() {
                                        if ui.selectable_label(v == *value, tr(name)).clicked() && v != *value {
                                            params[spec.name] = json!(value);
                                            changed = true;
                                        }
                                    }
                                });
                            }
                        }
                        ui.end_row();
                    }
                });
                ui.add_space(theme::space::XS);
                ui.label(theme::hint(tr("A change does it again with the new values; it stays as it is once you edit anything else or close this")));
            });
        });
        if close {
            self.last_tool = None;
        } else if changed {
            let last = self.last_tool.take().unwrap();
            self.run(ActionCall::new("edit.undo", Value::Null));
            self.run(ActionCall::new("selection.set", json!({ "ids": last.selection })));
            self.run(ActionCall::new(format!("tool.{}", last.id), params));
            if let Some(again) = &mut self.last_tool {
                again.at = Some(pos);
            }
        } else if let Some(last) = &mut self.last_tool {
            last.at = Some(pos);
        }
    }

    /// Open a file in the background (progress card, UI stays live).
    fn open_file(&mut self, path: PathBuf) {
        self.remember_file(&path);
        self.start.open = false;
        if is_session(&path) {
            return self.open_session(path);
        }
        self.queue_job(Job::for_path(path));
    }

    /// Queue a job asked for on the active layer.
    fn queue_job(&mut self, job: Job) {
        self.queue_job_for(job, self.editor.layer().map(|l| l.uid));
    }

    /// Queue a job whose result goes to layer `target` (by uid).
    fn queue_job_for(&mut self, job: Job, target: Option<u64>) {
        self.open_queue.push((job, target));
        self.start_next_load();
    }

    fn start_next_load(&mut self) {
        if self.loading.is_some() || self.open_queue.is_empty() {
            return;
        }
        let ctx = self.ctx.clone();
        let (job, target) = self.open_queue.remove(0);
        self.loading_for = target;
        self.loading = Some(match job {
            Job::Open(p) => loader::Loading::open(p, self.map.look.clone(), ctx),
            Job::Reference(p, meta) => loader::Loading::reference(p, meta, ctx),
            Job::ImportReference(url, meta) => loader::Loading::import_reference(url, meta, ctx),
            Job::Download(d) => loader::Loading::download(d, ctx),
            Job::SignIn(server, client_id, scopes) => loader::Loading::sign_in(server, client_id, scopes, ctx),
            Job::Upload(u) => loader::Loading::upload(u, ctx),
            Job::Conflicts(api, objs) => loader::Loading::conflicts(api, objs, ctx),
            Job::History(id) => loader::Loading::history(self.editor.detached("osm.history", &json!({ "id": id.to_string() })), id, ctx),
            Job::Import(url) => loader::Loading::import(url, ctx),
            Job::JosmRules => loader::Loading::josm_rules(ctx),
            Job::RulesUrl(url) => loader::Loading::rules_url(url, ctx),
            Job::InstallStyle(url, id, title) => loader::Loading::install_style(url, id, title, ctx),
            Job::Recover(found) => {
                let path = found.osm.clone();
                self.recovering.push(found);
                loader::Loading::open(path, self.map.look.clone(), ctx)
            }
        });
    }

    fn poll_loading(&mut self) {
        let Some(l) = &self.loading else { return };
        let Some(result) = l.poll() else { return };
        // A query that failed goes back to its window, with why.
        if let (Some(q), Err(e)) = (&l.query, &result)
            && e != "cancelled"
        {
            self.query_win.show_failed(q, e);
        }
        self.loading = None;
        let target = self.loading_for.take();
        match result {
            Ok(loader::Done::Opened(done)) => {
                let recovered = self.recovering.iter().position(|f| f.osm == done.path).map(|i| self.recovering.remove(i));
                let v = self.editor.open_loaded(done.path, done.ds, done.stats, done.millis);
                if let Some(uid) = self.editor.layer().map(|l| l.uid) {
                    self.map.adopt_scene(uid, done.scene, done.updates);
                }
                if let Some(f) = recovered {
                    // Back to what it was: its name and source, unsaved.
                    if let Some(l) = self.editor.layer_mut() {
                        l.name = f.meta.name.clone();
                        l.path = f.meta.source.clone().filter(|p| p.is_file());
                        l.mark_unsaved();
                    }
                    autosave::discard(&f);
                    self.zoom_pending = true;
                    self.set_status(i18n::trnf("Recovered {name} with {n} unsaved change", "Recovered {name} with {n} unsaved changes", f.meta.changes, &[("name", &f.meta.name)]));
                    self.handle_events();
                    self.start_next_load();
                    return;
                }
                self.zoom_pending = true;
                // The counts are next to it in the status bar already.
                let _ = &v;
                self.set_status(trf("Opened in {s} s", &[("s", &format!("{:.1}", done.millis as f64 / 1000.0))]));
            }
            Ok(loader::Done::Fetched { call, journal, fetched }) => {
                use mapache_editor::download::Fetched;
                let had_layer = self.editor.layer().is_some();
                let (data, bounds, source) = match &fetched {
                    Fetched::Data { ds, source, millis, .. } => (true, ds.bounds.first().copied(), Some((source.clone(), *millis))),
                    _ => (false, None, None),
                };
                // New data goes to the active layer (or a new one); what
                // updates a layer goes to the one it was asked for.
                let applied = if data { Some(self.editor.apply_download(fetched)) } else { self.on_target(target, |ed| ed.apply_download(fetched)) };
                self.handle_events();
                if let Some(a) = applied {
                    if journal {
                        self.editor.record(call.clone());
                    }
                    if let Some(then) = a.then {
                        self.queue_job_for(Job::Download(then), target);
                    }
                }
                if !had_layer && bounds.is_some() {
                    // First data: frame the downloaded area.
                    self.zoom_target = bounds;
                }
                if let Some((source, millis)) = source {
                    // The editor's message already has the counts; add the source.
                    let msg = std::mem::take(&mut self.status.0);
                    self.set_status(trf("{msg} · from {source} in {secs} s", &[("msg", &msg), ("source", &tr(&source)), ("secs", &format!("{:.1}", millis as f64 / 1000.0))]));
                }
                if let Some((ids, tags, frame)) = self.remote_after.take() {
                    self.remote_select(ids, tags, frame);
                } else if call.action == "osm.download_object" {
                    // Objects asked for by id: selected (the editor did) and framed.
                    self.zoom_to_selection();
                }
            }
            Ok(loader::Done::Reference { path, data, meta }) => {
                let bbox = data.bbox();
                let n = data.features.len();
                let name = meta.name.clone().unwrap_or_else(|| path.file_name().unwrap_or_default().to_string_lossy().into_owned());
                self.editor.record(ActionCall::new("reference.open", meta.params(&path)));
                let task = meta.task_url.as_deref().and_then(|u| mapache_editor::tasking::TaskArea::from_url(u, meta.site.as_deref()));
                let task_msg = task.as_ref().map(|t| trf("Task {tasks} of Tasking Manager project #{project}: the review points out changes outside it", &[("tasks", &t.task_list()), ("project", &t.project)]));
                self.editor.add_reference_as(path, data, meta.name, task);
                if !self.keep_view {
                    self.outliner.tab = outliner::Tab::Layers;
                }
                if self.editor.layer().is_none() && !self.keep_view {
                    self.zoom_target = Some(bbox);
                }
                match task_msg {
                    Some(m) => self.set_status(m),
                    None => self.set_status(i18n::trnf("{name}: {n} feature · click a line or polygon to download the OSM data along or inside it", "{name}: {n} features · click a line or polygon to download the OSM data along or inside it", n, &[("name", &name)])),
                }
            }
            Ok(loader::Done::SignedIn(account)) => {
                let msg = if account.can("allow_write_notes") {
                    trf("Signed in as {user} (map and notes)", &[("user", &account.user)])
                } else {
                    trf("Signed in as {user}", &[("user", &account.user)])
                };
                self.notes.error = None;
                match mapache_editor::config::save_account(&account) {
                    Err(e) => {
                        self.set_status(trf("⚠ signed in, but the account could not be saved: {e}", &[("e", &e)]));
                        self.accounts.retain(|a| !a.same_as(&account));
                        self.accounts.push(account);
                    }
                    Ok(new) => {
                        self.accounts = mapache_editor::config::load_accounts();
                        let default = mapache_editor::default_account(&self.accounts, &account.server).map(|a| a.user.clone()).unwrap_or_default();
                        self.set_status(if !new {
                            trf("Signed in again as {user} (to add another account, sign out of the site in the browser first)", &[("user", &account.user)])
                        } else if default != account.user {
                            trf("Added {user}: uploads still go as {default} unless you pick {user} in Review & Upload", &[("user", &account.user), ("default", &default)])
                        } else {
                            msg
                        });
                    }
                }
                self.sync_account();
            }
            Ok(loader::Done::Uploaded { total, sent, server }) => {
                let unsure = sent.unsure.clone();
                // The layer uploaded gets its new ids and versions (and an
                // unsure part is noted: uploads stop until checked).
                let done = self.on_target(target, |ed| {
                    let o = ed.upload_done(total, sent, &server);
                    (o, ed.layer().is_some_and(|l| !l.is_dirty()))
                });
                if let Some((outcome, clean)) = done {
                    // Autosave keeps what's still pending; nothing is after a
                    // whole upload.
                    if let (true, Some(uid)) = (clean, target) {
                        self.autosave.forget(uid);
                    }
                    self.review.last_changesets = outcome.changesets.iter().map(|id| (*id, mapache_io::url::changeset_page(&server, id))).collect();
                    // Their counts (and open ones) changed.
                    if let Some(a) = self.upload_account() {
                        self.changesets.refresh(&self.editor, &self.ctx, &a.server(), &a.user);
                    }
                    match outcome.error {
                        None => self.review.uploaded(),
                        Some(e) => {
                            self.handle_events();
                            let msg = i18n::trnf("⚠ Uploaded {n} change, then the upload stopped: {e}. The rest is still to upload.", "⚠ Uploaded {n} changes, then the upload stopped: {e}. The rest is still to upload.", outcome.uploaded, &[("e", &i18n::tr_msg(&e))]);
                            if e.starts_with("conflict") {
                                self.check_conflicts_of(target);
                            }
                            self.set_status(msg);
                        }
                    }
                } else if let Some(u) = unsure
                    && let Err(e) = mapache_editor::config::keep_unsure(u)
                {
                    // Its layer is gone, but uploads still stop until
                    // that part is checked.
                    self.set_status(trf("⚠ settings not saved: {e}", &[("e", &e)]));
                }
            }
            Ok(loader::Done::Imported(path)) => self.open_file(path),
            Ok(loader::Done::StyleInstalled { id, title, url }) => {
                self.settings.style_layers.retain(|l| l.id != id);
                self.settings.style_layers.push(mapache_editor::config::StyleLayer { id: id.clone(), title: title.clone(), url, enabled: true, options: Default::default() });
                self.styles.remove(&format!("layer:{id}"));
                self.restyle();
                let (rules, skipped) = self.style_stats.get(&id).copied().unwrap_or_default();
                self.set_status(trf("Style {title}: {rules} rules drawn, {skipped} not supported", &[("title", &title), ("rules", &rules), ("skipped", &skipped)]));
                self.save_settings();
            }
            Ok(loader::Done::Rules(files, rules, skipped)) => {
                self.set_status(trf("Validator: {rules} rules from {files} files ({skipped} use unsupported MapCSS and are skipped)", &[("rules", &rules), ("files", &files), ("skipped", &skipped)]));
                self.data_changed_at = Instant::now();
                self.editor.validate(mapache_validator::Scope::Changes);
            }
            Ok(loader::Done::History(id, versions)) => {
                self.history_win.shown = Some((id, versions));
            }
            Ok(loader::Done::Conflicts(fetched)) => {
                if let Some((merged, open)) = self.on_target(target, |ed| ed.load_conflicts(fetched)) {
                    self.set_status(match (merged, open) {
                        (0, 0) => "No conflicts: the server has nothing newer than your edits".into(),
                        (m, 0) => trf("Merged {m} objects changed on the server; upload again", &[("m", &m)]),
                        (m, o) => trf("Merged {m} automatically; {o} need your choice (Review panel)", &[("m", &m), ("o", &o)]),
                    });
                    self.review.open();
                    self.show_right = true;
                }
            }
            Err(e) if e.starts_with("conflict") => {
                self.warn(e);
                self.check_conflicts_of(target);
            }
            Err(e) if e == "cancelled" => self.set_status(tr("Cancelled").into()),
            Err(e) => self.warn(e),
        }
        // Drain editor messages now so the status keeps the latest one.
        self.handle_events();
        self.start_next_load();
    }

    fn download_pending_area(&mut self) {
        if let Some(b) = self.map.pending_bbox() {
            self.map.pending_area = None;
            let server = self.download_server(&Value::Null).key();
            let whole = self.settings.download_whole_relations;
            let via = "api";
            self.run(ActionCall::new("osm.download", json!({ "bbox": b.swne(), "server": server, "whole_relations": whole, "relations_via": via })));
        }
    }

    /// Where a download comes from: the action's "server" param, else the
    /// one picked in the download bar, else the configured server.
    /// Where panels at the map's top left start: under the scale bar.
    fn map_top_left(&self) -> egui::Pos2 {
        let r = self.map.scale_rect;
        let top = if r.is_positive() { r.bottom() + theme::space::S } else { self.map.rect.top() + theme::MARGIN };
        egui::pos2(self.map.rect.left() + theme::MARGIN, top)
    }

    fn download_server(&self, params: &Value) -> mapache_io::osm_auth::Server {
        params.get("server").and_then(Value::as_str).or(self.download_from).and_then(mapache_io::osm_auth::Server::from_key).unwrap_or_else(|| self.settings.download_server())
    }

    /// Carry out a remote control request (an "Edit in JOSM" link). The
    /// links point at openstreetmap.org data (OpenGeofiction's when its
    /// sites send them), so downloads come from there, into a layer of
    /// their own unless the active one is from there too.
    fn remote_command(&mut self, c: remote::Command, ctx: &egui::Context) {
        use remote::Command as C;
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        let tags_json = |tags: &[(String, String)]| Value::Object(tags.iter().map(|(k, v)| (k.clone(), json!(v))).collect());
        match c {
            C::LoadAndZoom { bbox, select, zoom_only, new_layer, add_tags, changeset, server } => {
                self.review.set_hints(changeset.comment);
                self.zoom_target = Some(bbox);
                if zoom_only {
                    self.remote_select(select, add_tags, false);
                } else {
                    self.remote_after = Some((select, add_tags, false));
                    self.run(ActionCall::new("osm.download", json!({ "bbox": bbox.swne(), "new_layer": new_layer, "server": server })));
                }
            }
            C::LoadObject { ids, new_layer, add_tags, changeset, server } => {
                self.review.set_hints(changeset.comment);
                let list: Vec<String> = ids.iter().map(ToString::to_string).collect();
                self.remote_after = Some((ids, add_tags, true));
                self.run(ActionCall::new("osm.download_object", json!({ "ids": list, "new_layer": new_layer, "server": server })));
            }
            C::Import { url, read_only: true, name, origin, .. } => {
                let task_url = mapache_editor::tasking::TaskArea::from_url(&url, None).map(|_| url.clone());
                self.queue_job(Job::ImportReference(url, loader::RefMeta { name, task_url, site: origin }));
            }
            C::Import { url, .. } => self.queue_job(Job::Import(url)),
            C::AddNode { at, tags } => {
                self.ensure_layer();
                self.run(ActionCall::new("draw.node", json!({ "lat": at.lat(), "lon": at.lon(), "tags": tags_json(&tags) })));
                self.zoom_target = Some(BBox::point(at));
            }
            C::AddWay { points, tags } => {
                self.ensure_layer();
                let nodes: Vec<Value> = points.iter().map(|p| json!([p.lat(), p.lon()])).collect();
                self.run(ActionCall::new("draw.way", json!({ "nodes": nodes })));
                if !tags.is_empty() {
                    self.run(ActionCall::new("edit.set_tags", json!({ "tags": tags_json(&tags) })));
                }
                self.zoom_to_selection();
            }
            C::Imagery { title, url, kind } => {
                self.imagery.add(std::sync::Arc::new(imagery::Source::remote(&title, &url, kind == "wms")));
                self.set_status(trf("Imagery added: {name}", &[("name", &title)]));
            }
            C::ImageryId { id } => {
                self.remote_imagery.push(id);
                self.poll_remote_imagery(ctx);
            }
            C::OpenFile { path } => self.open_file(PathBuf::from(path)),
        }
    }

    /// Install an ontology on a thread of its own (a download mustn't hold
    /// the window); `poll_ontology_install` takes the result.
    fn install_ontology(&mut self, params: Value) {
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = self.ctx.clone();
        match mapache_mod_ontology::install_in_background(params, move |r| {
            let _ = tx.send(r);
            ctx.request_repaint();
        }) {
            Ok(()) => self.onto_install = Some(rx.into()),
            Err(e) => self.warn(e),
        }
    }

    fn poll_ontology_install(&mut self) {
        let Some(rx) = &self.onto_install else { return };
        let Some(r) = rx.take() else { return };
        self.onto_install = None;
        match r {
            Ok(v) => {
                let id = v["id"].as_str().unwrap_or_default().to_string();
                let n = v["classes"].as_u64().unwrap_or(0) as usize;
                let skipped = v["report"].as_array().map_or(0, Vec::len);
                let mut msg = i18n::trnf("{id} installed: {n} class", "{id} installed: {n} classes", n, &[("id", &id)]);
                if skipped > 0 {
                    msg = format!("{msg} · {}", i18n::trn("{n} thing its conversion didn't understand", "{n} things its conversion didn't understand", skipped));
                }
                self.set_status(msg);
                // An update of a pack that is on changes what is checked.
                self.editor.invalidate_issues();
                self.props.refresh_inspectors();
            }
            Err(e) => self.warn(e),
        }
    }

    /// The brand index: downloaded (when a week old) and read in the
    /// background once the brands module is on; then the data is checked
    /// again with it.
    fn poll_brands(&mut self, ctx: &egui::Context) {
        if !self.brands_started && self.editor.modules().any(|(m, on)| m.id == "brands" && on) {
            self.brands_started = true;
            let Some(dir) = mapache_editor::config::cache_dir() else { return };
            mapache_mod_brands::set_status(tr("Loading the brand index…"));
            self.brands = Some(loader::Pending::spawn(ctx, move || {
                let updated = mapache_mod_brands::data::update(&dir, mapache_mod_brands::data::MAX_AGE);
                match (updated, mapache_mod_brands::data::load(&dir)) {
                    (_, Ok(idx)) => {
                        let v = idx.version.clone();
                        mapache_mod_brands::set_index(std::sync::Arc::new(idx));
                        Ok(v)
                    }
                    (Err(e), Err(_)) | (Ok(()), Err(e)) => Err(e),
                }
            }));
        }
        let Some(rx) = &self.brands else { return };
        let Some(r) = rx.take() else { return };
        self.brands = None;
        match r {
            Ok(v) => {
                self.set_status(trf("Brand index {version} ready", &[("version", &v)]));
                self.editor.invalidate_issues();
                self.props.refresh_inspectors();
            }
            Err(e) => {
                mapache_mod_brands::set_status(trf("The brand index couldn't load: {e}", &[("e", &e)]));
                self.set_status(trf("⚠ The brand index couldn't load: {e}", &[("e", &e)]));
                self.props.refresh_inspectors();
            }
        }
    }

    /// Imagery asked for by id: a built-in source, else from the catalog
    /// once it has loaded.
    fn poll_remote_imagery(&mut self, ctx: &egui::Context) {
        for id in std::mem::take(&mut self.remote_imagery) {
            if let Some(l) = self.imagery.layers.iter().find(|l| l.source.id == id) {
                self.set_status(trf("{name} is already shown", &[("name", &l.name)]));
                continue;
            }
            if let Some(s) = imagery::builtin().into_iter().find(|s| s.id == id) {
                self.set_status(trf("Imagery added: {name}", &[("name", &s.name)]));
                self.imagery.add(s);
                continue;
            }
            let found = match self.imagery.catalog(ctx) {
                None => {
                    self.remote_imagery.push(id);
                    continue;
                }
                Some(Err(e)) => Err(e.clone()),
                Some(Ok(list)) => list.iter().find(|s| s.id == id).cloned().ok_or_else(|| trf("Unknown imagery: {id}", &[("id", &id)])),
            };
            match found.and_then(|s| self.imagery.add_catalog(&s, ctx).map(|_| s)) {
                Ok(s) => self.set_status(trf("Imagery added: {name}", &[("name", &s.name)])),
                Err(e) => self.set_status(e),
            }
        }
    }

    /// Ask before carrying out a remote request that changes the data or
    /// opens something: any web page can send one.
    fn remote_consent(&mut self, ctx: &egui::Context) {
        let Some(what) = self.remote_pending.first().and_then(remote::Command::needs_consent) else { return };
        let mut choice = None;
        theme::modal(ctx, "remote-consent", |ui| {
            ui.set_width(460.0);
            theme::dialog_title(ui, icons::with("shield-alert", tr("Allow this remote control request?")));
            ui.label(RichText::new(tr("A web page or another program on this computer asks Mapache to:")).weak());
            ui.add_space(theme::space::S);
            ui.label(RichText::new(&what).strong());
            ui.add_space(theme::space::L);
            ui.horizontal(|ui| {
                if ui.button(tr("Refuse")).clicked() {
                    choice = Some(false);
                }
                if ui.button(tr("Allow")).clicked() {
                    choice = Some(true);
                }
            });
        });
        if let Some(allow) = choice {
            let c = self.remote_pending.remove(0);
            if allow {
                self.remote_command(c, ctx);
            }
        }
    }

    /// UI checks (MAPACHE_AGENT_CALLS=n): still waiting for an agent's n
    /// calls.
    fn agent_wait(&self) -> bool {
        std::env::var("MAPACHE_AGENT_CALLS").ok().and_then(|v| v.parse::<usize>().ok()).is_some_and(|n| self.agents.as_ref().is_none_or(|a| a.ran < n))
    }

    /// Run a call whose network part (`Editor::prefetch`) goes first on a
    /// thread, the window answering meanwhile; others at once.
    fn run_fetched(&mut self, call: ActionCall) {
        match self.editor.prefetch(&call.action, &call.params) {
            Some(work) => {
                self.set_status(tr("Downloading GPS traces…").into());
                self.fetching.push((call.action, loader::Pending::spawn(&self.ctx, work)));
            }
            None => self.run(call),
        }
    }

    /// Calls whose network part ended: run them with what it gave.
    fn fetched(&mut self) {
        let mut done = Vec::new();
        self.fetching.retain(|(action, p)| match p.take() {
            Some(r) => {
                done.push((action.clone(), r));
                false
            }
            None => true,
        });
        for (action, r) in done {
            match r {
                Ok(params) => self.run(ActionCall::new(action, params)),
                Err(e) => self.warn(e),
            }
        }
    }

    /// An action's name as menus show it (its id when it has none).
    fn action_label(&self, id: &str) -> String {
        self.editor.actions().into_iter().find(|s| s.id == id).map(|s| tr(&s.name).to_string()).unwrap_or_else(|| id.to_string())
    }

    /// What AI agents may do besides the open data (the AI agents window).
    fn agent_grants(&self) -> Grants {
        Grants { files: self.settings.agents_files, network: self.settings.agents_network }
    }

    /// Let AI agents work on the open data, or not (the AI agents window).
    fn set_agents(&mut self, ctx: &egui::Context, on: bool) {
        self.settings.agents_off = !on;
        match self.agents.as_mut() {
            // Off: connections close, and new ones hear agents are off.
            Some(a) => a.set_off(!on),
            None => self.start_agents(ctx),
        }
        self.save_settings();
    }

    fn start_agents(&mut self, ctx: &egui::Context) {
        let Some(dir) = mapache_editor::config::dir() else { return };
        // One window serves agents: another, still open, keeps them.
        if agent::other_window(&dir) {
            if self.agents_elsewhere.is_none() {
                self.set_status(tr("AI agents connect to the other Mapache window; this one takes over when it closes").into());
            }
            self.agents_elsewhere = Some(Instant::now());
            return;
        }
        self.agents_elsewhere = None;
        match agent::Agents::start(ctx.clone(), &dir) {
            Ok(mut a) => {
                a.preset = self.agent_grants();
                a.choice = a.preset;
                a.off = self.settings.agents_off;
                self.agents = Some(a);
            }
            Err(e) => self.set_status(trf("⚠ AI agents can't connect: {e}", &[("e", &e)])),
        }
    }

    /// AI agents: ask the user about a new connection, then run what the
    /// allowed ones sent, as theirs.
    fn agents_frame(&mut self, ctx: &egui::Context) {
        // Another window served them: look again now and then.
        if self.agents.is_none()
            && let Some(at) = self.agents_elsewhere
        {
            if at.elapsed() >= Duration::from_secs(5) {
                self.start_agents(ctx);
            } else {
                ctx.request_repaint_after(Duration::from_secs(5) - at.elapsed());
            }
        }
        let Some(a) = self.agents.as_mut() else { return };
        a.poll();
        if let Some(s) = a.asking() {
            let (conn, client) = (s.conn, s.client.clone());
            // UI checks (MAPACHE_AGENT_CONSENT=allow, allow:files,network or refuse).
            let auto = std::env::var("MAPACHE_AGENT_CONSENT").ok().map(|v| match v.split_once(':') {
                _ if v == "refuse" => agent::Consent::Refused,
                Some((_, list)) => agent::Consent::Allowed(Grants::parse(list).unwrap_or_default()),
                None => agent::Consent::Allowed(Grants::NONE),
            });
            // Let in without asking, with the access set in the AI agents
            // window.
            let trusted = self.settings.agents_no_ask || self.settings.agents_trusted.contains(&client);
            let auto = auto.or_else(|| trusted.then(|| agent::Consent::Allowed(Grants { files: self.settings.agents_files, network: self.settings.agents_network })));
            let mut decided = auto;
            if decided.is_none() {
                let (choice, remember) = (&mut a.choice, &mut a.remember);
                theme::modal(ctx, "agent-consent", |ui| {
                    ui.set_width(480.0);
                    theme::dialog_title(ui, icons::with("bot", &trf("Let {client} work on your open data?", &[("client", &client)])));
                    ui.label(RichText::new(tr("An AI agent asks to read the data you have open and edit it. Each edit shows on the map, is marked as the agent's in the history and the changes, and can be undone. It can never upload: you review and upload.")).weak());
                    ui.add_space(theme::space::M);
                    ui.checkbox(&mut choice.files, tr("Also open and save files"));
                    ui.checkbox(&mut choice.network, tr("Also use the network (download data, look things up)"));
                    ui.add_space(theme::space::S);
                    ui.checkbox(remember, trf("Don't ask again for {client} (with this access)", &[("client", &client)]));
                    ui.add_space(theme::space::L);
                    ui.horizontal(|ui| {
                        if ui.button(tr("Refuse")).clicked() {
                            decided = Some(agent::Consent::Refused);
                        }
                        if ui.button(tr("Allow")).clicked() {
                            decided = Some(agent::Consent::Allowed(*choice));
                        }
                    });
                });
            }
            // Remembered: let in without asking from now on, with the
            // access chosen (what the AI agents window shows).
            let mut save = false;
            if let (Some(agent::Consent::Allowed(g)), true) = (decided, a.remember) {
                if !self.settings.agents_trusted.contains(&client) {
                    self.settings.agents_trusted.push(client.clone());
                }
                (self.settings.agents_files, self.settings.agents_network) = (g.files, g.network);
                a.preset = g;
                save = true;
            }
            if let Some(d) = decided {
                a.decide(conn, d);
                if let agent::Consent::Allowed(_) = d {
                    self.set_status(trf("{client} is connected: its edits are marked as its own", &[("client", &client)]));
                }
            }
            if save {
                self.save_settings();
            }
        }
        // Subscribed agents hear when the view or selection changes.
        let key = {
            use std::hash::{Hash, Hasher};
            let mut h = rustc_hash::FxHasher::default();
            let b = self.map.view_bbox();
            (b.min.lat, b.min.lon, b.max.lat, b.max.lon).hash(&mut h);
            if let Some(l) = self.editor.layer() {
                (l.uid, &l.selection).hash(&mut h);
            }
            h.finish()
        };
        if let Some(a) = self.agents.as_mut() {
            a.view_is(key, ctx);
        }
        // A call needing access its connection lacks: give it, or not.
        if let Some((client, grants, action, params)) = self.agents.as_ref().and_then(|a| a.wants.as_ref()).map(|(c, g, call)| (c.clone(), *g, call.action.clone(), call.params.clone())) {
            let missing = self.editor.missing_access(&ActionCall::new(action.clone(), params), &grants);
            let label = self.action_label(&action);
            let what: Vec<&str> = missing.iter().map(|m| if m == "network" { tr("use the network") } else { tr("open and save files") }).collect();
            let mut decided = None;
            let mut always = self.agents.as_ref().is_some_and(|a| a.remember);
            theme::modal(ctx, "agent-wants", |ui| {
                ui.set_width(480.0);
                theme::dialog_title(ui, icons::with("bot", &trf("Let {client} {what}?", &[("client", &client), ("what", &what.join(&format!(" {} ", tr("and"))))])));
                ui.label(RichText::new(trf("It needs it for “{action}”. You gave it access to the open data only.", &[("action", &label)])).weak());
                ui.add_space(theme::space::M);
                ui.checkbox(&mut always, tr("From now on, for every agent (Automation → AI agents)"));
                ui.add_space(theme::space::L);
                ui.horizontal(|ui| {
                    if ui.button(tr("Refuse")).clicked() {
                        decided = Some(false);
                    }
                    if ui.button(tr("Allow")).clicked() {
                        decided = Some(true);
                    }
                });
            });
            if let Some(a) = self.agents.as_mut() {
                a.remember = always;
            }
            if let Some(allow) = decided {
                let (_, _, call) = self.agents.as_mut().and_then(|a| a.wants.take()).expect("wanted above");
                if let Some(a) = self.agents.as_mut() {
                    a.remember = false;
                }
                if allow {
                    let g = missing.iter().fold(grants, |g, m| g.with(m));
                    if always {
                        self.settings.agents_files |= g.files;
                        self.settings.agents_network |= g.network;
                        let p = self.agent_grants();
                        if let Some(a) = self.agents.as_mut() {
                            a.preset = p;
                            a.choice = p;
                        }
                        self.save_settings();
                    }
                    if let Some(a) = self.agents.as_mut() {
                        a.grant(call.conn, g, call);
                    }
                } else {
                    let why = format!("{} needs {}: the user refused it", call.action, missing.join(" and "));
                    call.answer(Err(why));
                }
            }
        }
        // A big change taken back: the user says whether it may be made.
        if let Some(h) = self.agents.as_ref().and_then(|a| a.held.as_ref()) {
            let (client, count, name) = (h.client.clone(), h.count, crate::i18n::tr_msg(&h.name));
            // UI checks: MAPACHE_AGENT_BIG=allow or refuse (else allowed
            // when MAPACHE_AGENT_CONSENT answers the connection).
            let mut decided = match std::env::var("MAPACHE_AGENT_BIG").as_deref() {
                Ok(v) => Some(v == "allow"),
                Err(_) => std::env::var_os("MAPACHE_AGENT_CONSENT").map(|_| true),
            };
            if decided.is_none() {
                theme::modal(ctx, "agent-big-change", |ui| {
                    ui.set_width(480.0);
                    theme::dialog_title(ui, icons::with("bot", &trnf("Let {client} change {n} object?", "Let {client} change {n} objects?", count, &[("client", &client), ("n", &count)])));
                    ui.label(RichText::new(trf("“{step}” changes more than {limit} objects at once. It was taken back until you decide; allowed, it is made again and can be undone.", &[("step", &name), ("limit", &agent::ASK_ABOVE)])).weak());
                    ui.add_space(theme::space::L);
                    ui.horizontal(|ui| {
                        if ui.button(tr("Refuse")).clicked() {
                            decided = Some(false);
                        }
                        if ui.button(tr("Allow")).clicked() {
                            decided = Some(true);
                        }
                    });
                });
            }
            if let Some(allow) = decided {
                let h = self.agents.as_mut().and_then(|a| a.held.take()).expect("held above");
                if allow {
                    let r = self.agent_run(&h.client, &h.grants, &h.call.action, h.call.params.clone());
                    h.call.answer(r);
                } else {
                    h.call.answer(Err(format!("the user didn't allow changing {} objects at once: ask for less, or explain why to the user first", h.count)));
                }
            }
        }
        // A call run as a background task: answered once it ends, with
        // what the app said of it; one on its own thread: done once it
        // says so.
        let tasks_idle = self.loading.is_none() && self.open_queue.is_empty() && self.onto_install.is_none();
        let done = match self.agents.as_ref().and_then(|a| a.waiting.as_ref()) {
            Some(agent::Waiting::Task(_)) => tasks_idle,
            Some(agent::Waiting::Thread(rx)) => !matches!(rx.try_recv(), Err(std::sync::mpsc::TryRecvError::Empty)),
            Some(agent::Waiting::Then(..)) => true,
            None => false,
        };
        // Its network part done: the action runs with what it gave.
        if done && matches!(self.agents.as_ref().and_then(|a| a.waiting.as_ref()), Some(agent::Waiting::Then(..))) {
            if let Some(agent::Waiting::Then(rx, call, client, grants)) = self.agents.as_mut().and_then(|a| a.waiting.take()) {
                match rx.try_recv() {
                    Ok(Ok(params)) => {
                        let r = self.agent_run(&client, &grants, &call.action, params);
                        call.answer(r);
                    }
                    Ok(Err(e)) => call.answer(Err(e)),
                    // Still fetching: wait on.
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        if let Some(a) = self.agents.as_mut() {
                            a.waiting = Some(agent::Waiting::Then(rx, call, client, grants));
                        }
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => call.answer(Err("the download stopped".into())),
                }
            }
        }
        match self.agents.as_ref().and_then(|a| a.waiting.as_ref()) {
            Some(agent::Waiting::Task(_)) if done => {
                if let Some(agent::Waiting::Task(call)) = self.agents.as_mut().and_then(|a| a.waiting.take()) {
                    let said = self.status.0.clone();
                    let r = match said.strip_prefix("⚠ ") {
                        Some(e) => Err(e.to_string()),
                        None => Ok(json!({ "done": true, "message": said, "layers": self.editor.layers().iter().map(|l| l.name.clone()).collect::<Vec<_>>(), "active": self.editor.layer().map(|l| l.name.clone()) })),
                    };
                    call.answer(r);
                }
            }
            // The thread answered it.
            Some(agent::Waiting::Thread(_)) if done => {
                if let Some(a) = self.agents.as_mut() {
                    a.waiting = None;
                }
            }
            _ => {}
        }
        if self.agents.as_ref().is_some_and(|a| a.waiting.is_some()) {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        // What the allowed connections sent, in order.
        while let Some((client, grants, call)) = self.agents.as_mut().and_then(agent::Agents::next_call) {
            // Access its connection wasn't given: the user is asked now
            // (UI checks keep refusing, as before).
            let wanted = self.editor.missing_access(&ActionCall::new(call.action.clone(), call.params.clone()), &grants);
            if !wanted.is_empty() && std::env::var_os("MAPACHE_AGENT_CONSENT").is_none() {
                if let Some(a) = self.agents.as_mut() {
                    a.wants = Some((client, grants, call));
                }
                break;
            }
            // Loading a file or downloading: the app's background task, as
            // for the user, so the window keeps answering.
            if AGENT_TASKS.contains(&call.action.as_str()) {
                let c = ActionCall::new(call.action.clone(), call.params.clone());
                match self.editor.refusal(&c, &grants) {
                    Some(why) => call.answer(Err(why)),
                    None => {
                        self.status.0.clear();
                        let before = (self.loading.is_some(), self.open_queue.len(), self.onto_install.is_some());
                        let action = c.action.clone();
                        // Its params refused: answered now (waiting for the
                        // tasks to go idle, another's message could
                        // replace the error).
                        if let Err(e) = self.agent_task(c) {
                            self.warn(&e);
                            call.answer(Err(e));
                            continue;
                        }
                        // Nothing started and nothing said: its params
                        // didn't make a task (the user's path is silent).
                        let started = (self.loading.is_some() && !before.0) || self.open_queue.len() > before.1 || (self.onto_install.is_some() && !before.2);
                        if !started && self.status.0.is_empty() {
                            call.answer(Err(format!("{action} started nothing: check its params (describe_action)")));
                            continue;
                        }
                        if let Some(a) = self.agents.as_mut() {
                            a.waiting = Some(agent::Waiting::Task(call));
                        }
                        break;
                    }
                }
                continue;
            }
            // A network part first (a preset pack from an address): on a
            // thread; the action then runs here.
            if let Some(work) = self.editor.prefetch(&call.action, &call.params) {
                let c = ActionCall::new(call.action.clone(), call.params.clone());
                match self.editor.refusal(&c, &grants) {
                    Some(why) => call.answer(Err(why)),
                    None => {
                        let (tx, rx) = std::sync::mpsc::channel();
                        crate::loader::reply(&tx, &ctx, work);
                        if let Some(a) = self.agents.as_mut() {
                            a.waiting = Some(agent::Waiting::Then(rx, call, client, grants));
                        }
                        break;
                    }
                }
                continue;
            }
            // Only servers or files (the wiki, history, changesets): on a
            // thread, which answers.
            if let Some(work) = self.editor.detached(&call.action, &call.params) {
                let c = ActionCall::new(call.action.clone(), call.params.clone());
                match self.editor.refusal(&c, &grants) {
                    Some(why) => call.answer(Err(why)),
                    None => {
                        let (tx, rx) = std::sync::mpsc::channel();
                        let ctx = ctx.clone();
                        std::thread::spawn(move || {
                            call.answer(work());
                            let _ = tx.send(());
                            ctx.request_repaint();
                        });
                        if let Some(a) = self.agents.as_mut() {
                            a.waiting = Some(agent::Waiting::Thread(rx));
                        }
                        break;
                    }
                }
                continue;
            }
            let mark = self.editor.layer().map(|l| (l.uid, l.history.len_done()));
            let r = self.agent_run(&client, &grants, &call.action, call.params.clone());
            // Too big to make unasked: taken back (and not left to redo),
            // then asked about above.
            let big = match (&r, mark) {
                (Ok(_), Some((uid, n))) => self.editor.layer().filter(|l| l.uid == uid).map(|l| (n, l.history.changed_since(n))).filter(|(_, (count, _))| *count > agent::ASK_ABOVE).map(|(n, (count, name))| (n, count, name.unwrap_or("").to_string())),
                _ => None,
            };
            match big {
                Some((n, count, name)) => {
                    self.editor.take_back_to(n);
                    if let Some(a) = self.agents.as_mut() {
                        a.held = Some(agent::Held { client, grants, call, count, name });
                    }
                    break;
                }
                None => call.answer(r),
            }
        }
    }

    /// Start an agent's load or download as the app's background task,
    /// the user's path (downloads: planned with the agent's params, which
    /// say what the user's path would take from the selection).
    fn agent_task(&mut self, c: ActionCall) -> Result<(), String> {
        match c.action.as_str() {
            "osm.conflicts" => {
                let uid = self.editor.layer().map(|l| l.uid).ok_or("no data open")?;
                self.check_conflicts_of(Some(uid));
            }
            "validator.get_josm_rules" => self.queue_job(Job::JosmRules),
            "ontology.install" => self.install_ontology(c.params.clone()),
            _ => self.run(c),
        }
        Ok(())
    }

    /// Where the 3D view opens: around the selection, else the middle of
    /// the map.
    fn view3d_place(&self) -> LatLon {
        let sel = self.editor.selection().to_vec();
        let b = self.editor.layer().map(|l| l.ds.bbox_of(&sel)).unwrap_or(BBox::EMPTY);
        if b.is_empty() {
            LatLon::from_en(self.map.center)
        } else {
            b.center()
        }
    }

    /// Run an agent's call: the app's own (`app.view`,
    /// `view.zoom_selection`) or an editor action as the agent's.
    fn agent_run(&mut self, client: &str, grants: &Grants, action: &str, params: Value) -> Result<Value, String> {
        if self.uploading() {
            return Err("an upload is running in Mapache: try again once it ends".into());
        }
        match action {
            "app.view" => Ok(self.agent_view()),
            "view.zoom_selection" => {
                self.zoom_to_selection();
                Ok(Value::Null)
            }
            "view.go_to" => self.go_to(&params),
            _ => self.editor.run_as(&ActionCall::new(action, params), grants, client),
        }
    }

    /// `view.go_to`: the map to an area (`bbox`) or a point (`lat`, `lon`:
    /// a few streets around it), as a place picked in ⌘K.
    fn go_to(&mut self, p: &Value) -> Result<Value, String> {
        let b = match (mapache_tools::bbox_param(p, "bbox")?, p["lat"].as_f64(), p["lon"].as_f64()) {
            (Some(b), _, _) => b,
            (None, Some(lat), Some(lon)) => BBox::from_degrees(lat - 0.002, lon - 0.002, lat + 0.002, lon + 0.002),
            _ => return Err("give \"bbox\" or \"lat\" and \"lon\"".into()),
        };
        self.zoom_target = Some(b);
        Ok(Value::Null)
    }

    /// What `get_view` tells an agent: the view, the selection, the layers.
    fn agent_view(&self) -> Value {
        let b = self.map.view_bbox();
        let layers: Vec<Value> = self.editor.layers().iter().map(|l| json!({ "name": l.name, "changes": l.ds.changes().len(), "visible": l.visible })).collect();
        let selection: Vec<String> = self.selected_ids();
        json!({
            "mode": "app",
            "bbox": b.swne(),
            "layers": layers,
            "active": self.editor.layer().map(|l| l.name.clone()),
            "selection": selection,
        })
    }

    /// Select the objects a remote request named (those that are here),
    /// add its tags to them, and frame them if asked.
    fn remote_select(&mut self, ids: Vec<mapache_core::OsmId>, tags: Vec<(String, String)>, frame: bool) {
        let present: Vec<String> = ids.iter().map(|i| i.to_string()).filter(|i| self.editor.resolve(i).is_ok()).collect();
        if present.is_empty() {
            return;
        }
        self.run(ActionCall::new("selection.set", json!({ "ids": present })));
        if !tags.is_empty() {
            let map: serde_json::Map<String, Value> = tags.into_iter().map(|(k, v)| (k, json!(v))).collect();
            self.run(ActionCall::new("edit.set_tags", json!({ "tags": map })));
        }
        if frame {
            self.zoom_to_selection();
        }
    }

    /// A data layer to draw into, made if there is none.
    fn ensure_layer(&mut self) {
        if self.editor.layer().is_none() {
            self.run(ActionCall::new("file.new", json!({ "name": tr("Remote control") })));
        }
    }

    /// Copy the selection's objects (for pasting in any layer) and its tags
    /// as key=value text (for other programs and ⇧⌘V).
    fn copy_selection(&mut self, ctx: &egui::Context) {
        if let Ok(v) = self.editor.run_id("data.copy_tags", Value::Null) {
            ctx.copy_text(v["text"].as_str().unwrap_or("").to_string());
        }
        self.run(ActionCall::new("data.copy", Value::Null));
    }

    /// Paste copied objects: centered on the pointer (or the view's middle)
    /// or, with `here` false, where they were.
    fn paste_objects(&mut self, here: bool) {
        let at = here.then(|| self.map.hover_ll.unwrap_or_else(|| LatLon::from_en(self.map.center)));
        let params = match at {
            Some(p) => json!({ "at": [p.lat(), p.lon()] }),
            None => json!({}),
        };
        self.run(ActionCall::new("edit.paste", params));
    }

    /// Whether an on/off command is on (menus show it with a check mark).
    fn toggle_state(&self, id: &str) -> Option<bool> {
        Some(match id {
            "ui.toggle_left" => self.show_left,
            "ui.toggle_right" => self.show_right,
            "ui.toggle_download_bounds" => self.map.show_bounds,
            "ui.toggle_way_direction" => self.map.show_direction,
            "ui.toggle_oneway_arrows" => self.map.show_oneway,
            "ui.toggle_new_highlight" => !self.settings.hide_new_highlight,
            "ui.toggle_wireframe" => self.editor.view.style == "wireframe",
            "ui.toggle_sidewalk_colors" => self.map.color_sidewalks,
            "ui.toggle_lanes" => self.map.show_lanes,
            "ui.toggle_zebras" => self.map.show_zebras,
            _ => return None,
        })
    }

    /// Show a message in the status bar, translated when it comes from the
    /// editor in English (a "⚠ " warning keeps its sign).
    /// Put a folder's geotagged photos on the map (read in the
    /// background; `photo_folder_read` frames them once it's done).
    fn add_photo_folder(&mut self, dir: &std::path::Path) {
        self.photos.add_folder(dir, &self.ctx, true);
        self.set_status(tr("Looking for geotagged photos…").into());
    }

    /// A photo folder was read: say what was found, and frame it.
    fn photo_folder_read(&mut self, done: photos::FolderDone) {
        if !done.announce {
            return;
        }
        let (placed, unplaced) = (done.placed, done.unplaced);
        if placed > 0 {
            self.zoom_target = self.photos.local_bbox();
        }
        let msg = match (placed, unplaced) {
            (0, 0) => tr("⚠ No JPEG photos in that folder").to_string(),
            (0, u) => i18n::trn("⚠ The photo has no GPS position", "⚠ None of the {n} photos has a GPS position", u),
            (p, 0) => i18n::trn("{n} photo placed by its GPS position", "{n} photos placed by their GPS position", p),
            (p, u) => format!("{}; {}", i18n::trn("{n} photo placed", "{n} photos placed", p), i18n::trn("{n} has no GPS position", "{n} have no GPS position", u)),
        };
        self.set_status(msg);
    }

    /// The selection's ids (`n12`, `w3`…), for an action's params.
    fn selected_ids(&self) -> Vec<String> {
        self.editor.layer().map(|l| l.ds.id_strings(l.selection.iter().copied())).unwrap_or_default()
    }

    /// Look at (`lat`, `lon`) at `scale` (metres a point), over any zoom a
    /// load still has pending.
    fn set_view(&mut self, lat: f64, lon: f64, scale: f64) {
        self.map.center = LatLon::from_degrees(lat, lon).project();
        self.map.scale = scale;
        self.view_set();
    }

    /// The view was just set: a zoom pending from a load, a fly-to or the
    /// world view are let go.
    fn view_set(&mut self) {
        self.zoom_pending = false;
        self.zoom_target = None;
        self.show_world = false;
    }

    /// A problem in the status bar ("⚠ …", translated).
    fn warn(&mut self, e: impl std::fmt::Display) {
        self.set_status(format!("⚠ {e}"));
    }

    fn set_status(&mut self, s: String) {
        let s = match s.strip_prefix("⚠ ") {
            Some(rest) => format!("⚠ {}", i18n::tr_msg(rest)),
            None => i18n::tr_msg(&s),
        };
        self.status = (s, Instant::now());
    }

    /// Run a menu/keymap/palette id: an app command or an editor action.
    fn dispatch(&mut self, id: &str) {
        if id.starts_with("app.") || id.starts_with("view.") || id.starts_with("ui.") {
            self.run_app_command(id);
        } else {
            self.run(ActionCall::new(id, Value::Null));
        }
    }

    /// Whether the active layer has changes to upload, as worked out last
    /// by [`Self::refresh_upload`] (for this layer: false until then).
    fn has_upload(&self) -> bool {
        let Some(l) = self.editor.layer() else { return false };
        self.to_upload.key().is_some_and(|k| k.0 == l.uid) && *self.to_upload.value()
    }

    /// Works out again whether the active layer has changes to upload,
    /// when its data changed (at most every [`throttle::EVERY`]).
    fn refresh_upload(&mut self, ctx: &egui::Context) {
        let Some(l) = self.editor.layer() else { return };
        let (_, wait) = self.to_upload.get((l.uid, l.ds.generation()), std::time::Instant::now(), throttle::EVERY, || l.ds.has_changes_to_upload());
        if let Some(wait) = wait {
            ctx.request_repaint_after(wait);
        }
    }

    /// Whether a menu item can run now.
    fn can_run(&self, id: &str) -> bool {
        match id {
            "app.save" | "app.save_as" | "app.export_journal" | "app.replace_tags" | "view.zoom_data" => self.editor.layer().is_some(),
            // Changes to upload, saved to a file or not.
            "app.review" | "app.export_changes" => self.has_upload(),
            "app.review_selection" => self.has_upload() && self.editor.layer().is_some_and(|l| !l.selection.is_empty()),
            "app.download_view" => self.map.scale < 60.0,
            // With a module that draws in 3D, and data to show.
            "app.buildings_3d" => self.editor.has_3d() && self.editor.layer().is_some(),
            "app.download_selected_polygon" => self.editor.selected_feature().is_some_and(|f| f.is_area()),
            "view.zoom_reference" => self.editor.selected_feature().is_some(),
            "app.download_along_selected" => self.editor.selected_feature().is_some_and(|f| !f.lines().is_empty()),
            "view.zoom_selection" => !self.editor.selection().is_empty() || self.editor.selected_feature().is_some(),
            "app.copy" => !self.editor.selection().is_empty(),
            "app.paste" | "app.paste_in_place" => self.editor.clipboard.is_some() && self.editor.layer().is_some(),
            _ if id.starts_with("app.") || id.starts_with("view.") || id.starts_with("ui.") => true,
            _ => self.editor.check(id).is_ok(),
        }
    }

    fn run_app_command(&mut self, id: &str) {
        match id {
            "ui.palette" => self.palette.toggle(),
            "app.download_view" => {
                let b = self.map.view_bbox();
                self.run(ActionCall::new("osm.download", json!({ "bbox": b.swne() })));
            }
            "app.download_area" => {
                self.map.pending_area = None;
                self.map.picking_area = true;
                self.set_status(tr("Drag a rectangle on the map to download it · Esc cancels").into());
            }
            "app.open_reference" => {
                if let Some(p) = rfd::FileDialog::new()
                    .add_filter(tr("Reference layers (GeoJSON, KML, KMZ, Shapefile, GPX)"), REFERENCE_EXTS)
                    .pick_file()
                {
                    self.queue_job(Job::Reference(p, Default::default()));
                }
            }
            "app.download_selected_polygon" => self.run(ActionCall::new("osm.download_polygon", Value::Null)),
            "app.download_along_selected" => self.run(ActionCall::new("osm.download_along", json!({ "width": self.along_width }))),
            "view.zoom_reference" => {
                if let Some(f) = self.editor.selected_feature() {
                    let b = f.bbox();
                    self.map.zoom_to(b);
                }
            }
            "app.about" => self.show_about = true,
            "app.licenses" => self.licenses.open = true,
            "app.start_window" => self.start.open = true,
            "app.user_guide" => self.ctx.open_url(egui::OpenUrl::new_tab(start_ui::guide_url())),
            "app.report_problem" => self.ctx.open_url(egui::OpenUrl::new_tab("https://github.com/oxcar/mapache/issues")),
            // As closing the window: asks about unsaved edits first.
            "app.quit" => self.ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            "app.agents" => self.agents_window.open = true,
            "app.gpx_mine" => self.traces.show(),
            // Every public trace in the view, together.
            "app.gpx_area" => {
                let b = self.map.view_bbox();
                self.run_fetched(ActionCall::new("gpx.area", json!({ "bbox": b.swne(), "name": tr("OSM GPS traces") })));
            }
            "app.automation_guide" => {
                let page = if i18n::current() == "es" { "es/automation.md" } else { "automation.md" };
                self.ctx.open_url(egui::OpenUrl::new_tab(format!("https://github.com/oxcar/mapache/blob/main/docs/guide/{page}")));
            }
            "app.save_session" => {
                if let Some(p) = rfd::FileDialog::new().add_filter(tr("Mapache session"), &["mapache"]).set_file_name("session.mapache").save_file() {
                    self.save_session(p);
                }
            }
            "app.open_session" => {
                if let Some(p) = rfd::FileDialog::new().add_filter(tr("Mapache session"), &["mapache"]).pick_file() {
                    self.open_session(p);
                }
            }
            "app.open_dialog" => {
                // ".osm.pbf" and ".osm.bz2" match on their last extension.
                if let Some(p) = rfd::FileDialog::new()
                    .add_filter(tr("OSM data, reference layers and sessions"), &["osm", "bz2", "pbf", "osc", "gpx", "geojson", "json", "kml", "kmz", "shp", "mapache"])
                    .pick_file()
                {
                    self.open_file(p);
                }
            }
            "app.save" | "app.save_as" => {
                let Some(l) = self.editor.layer() else { return };
                let path = match (&l.path, id) {
                    // Only overwrite plain .osm files; .pbf/.bz2 sources are never
                    // overwritten with XML, so those ask where to save.
                    (Some(p), "app.save") if mapache_io::is_osm_xml(p) => Some(p.clone()),
                    _ => {
                        let base = mapache_io::base_name(&l.name);
                        rfd::FileDialog::new().add_filter("OSM XML", &["osm"]).set_file_name(format!("{base}.osm")).save_file()
                    }
                };
                if let Some(p) = path {
                    self.run(ActionCall::new("file.save", json!({ "path": p })));
                    if p.exists() {
                        self.remember_file(&p);
                    }
                }
            }
            "view.zoom_data" => {
                if let Some(l) = self.editor.layer() {
                    let b = l.ds.focus_bbox();
                    self.map.zoom_to(b);
                }
            }
            "view.zoom_selection" => self.zoom_to_selection(),
            // Show only the selection; again (or nothing selected): all.
            "view.isolate" => {
                let ids: Vec<String> = self.selected_ids();
                let same = self.editor.layer().is_some_and(|l| {
                    let mut a: Vec<_> = l.selection.iter().map(|&p| l.ds.osm_id(p)).collect();
                    let mut b = self.editor.view.filters.only.clone();
                    a.sort();
                    b.sort();
                    a == b
                });
                if ids.is_empty() || same {
                    self.run(ActionCall::new("filter.only", json!({})));
                } else {
                    self.run(ActionCall::new("filter.only", json!({ "ids": ids })));
                }
            }
            "view.zoom_area" => {
                self.map.picking_area = false;
                self.map.zooming_area = true;
                self.set_status(tr("Drag a rectangle to zoom to it · Esc cancels").into());
            }
            "ui.toggle_panels" => {
                // Both: hide whatever shows, else show both.
                let show = !(self.show_left || self.show_right);
                self.show_left = show;
                self.show_right = show;
            }
            "ui.toggle_left" => self.show_left = !self.show_left,
            "ui.toggle_sidewalk_colors" => {
                self.map.color_sidewalks = !self.map.color_sidewalks;
                self.settings.color_sidewalks = self.map.color_sidewalks;
                self.save_settings();
            }
            "ui.toggle_zebras" => {
                self.map.show_zebras = !self.map.show_zebras;
                self.settings.hide_zebras = !self.map.show_zebras;
                self.save_settings();
            }
            "ui.toggle_lanes" => {
                self.map.show_lanes = !self.map.show_lanes;
                self.settings.hide_lanes = !self.map.show_lanes;
                self.save_settings();
            }
            "ui.toggle_wireframe" => {
                // Back to the style it came from.
                let to = if self.editor.view.style == "wireframe" {
                    std::mem::take(&mut self.before_wireframe).filter(|s| s != "wireframe").unwrap_or_else(|| "dark".into())
                } else {
                    self.before_wireframe = Some(self.editor.view.style.clone());
                    "wireframe".into()
                };
                self.run(ActionCall::new("map.style", json!({ "style": to })));
            }
            "ui.toggle_new_highlight" => {
                self.settings.hide_new_highlight = !self.settings.hide_new_highlight;
                // Redraw with it (sync_look saves the settings).
                self.view_version = self.view_version.wrapping_add(1);
                self.sync_look();
            }
            "ui.toggle_way_direction" => {
                self.map.show_direction = !self.map.show_direction;
                self.settings.hide_way_direction = !self.map.show_direction;
                self.save_settings();
            }
            "ui.toggle_oneway_arrows" => {
                self.map.show_oneway = !self.map.show_oneway;
                self.settings.hide_oneway_arrows = !self.map.show_oneway;
                self.save_settings();
            }
            "ui.toggle_download_bounds" => {
                self.map.show_bounds = !self.map.show_bounds;
                self.settings.hide_download_bounds = !self.map.show_bounds;
                self.save_settings();
            }
            "ui.toggle_right" => self.show_right = !self.show_right,
            "app.changesets" => self.changesets.open = !self.changesets.open,
            "app.review" | "app.review_selection" => {
                self.review.open_with(id == "app.review_selection");
                self.show_right = true;
                // Validate now rather than after the edit pause.
                if self.editor.issues_stale() {
                    self.editor.validate(mapache_validator::Scope::Changes);
                }
            }
            "app.sign_in" => self.sign_in(self.settings.server()),
            "app.sign_out" => {
                if let Some(a) = self.account() {
                    self.sign_out(&a);
                }
            }
            "app.upload" => self.start_upload(),
            "app.check_conflicts" => self.check_conflicts(),
            "app.josm_rules" => self.queue_job(Job::JosmRules),
            "app.style_catalog" => {
                let ctx = self.ctx.clone();
                self.style_catalog.show(&ctx);
            }
            "app.load_rule_file" => {
                if let Some(p) = rfd::FileDialog::new().add_filter(tr("MapCSS rules"), &["mapcss"]).pick_file() {
                    self.run(ActionCall::new("validator.load_rules", json!({ "path": p.to_string_lossy() })));
                    self.data_changed_at = Instant::now();
                }
            }
            "app.query_download" => self.query_win.show(),
            "app.add_preset_pack" => {
                if let Some(p) = rfd::FileDialog::new().add_filter(tr("Presets (JOSM .xml, Mapache .json)"), &["xml", "json"]).pick_file() {
                    self.run(ActionCall::new("preset.add_pack", json!({ "path": p.to_string_lossy() })));
                }
            }
            "app.add_ontology_pack" => {
                if let Some(p) = rfd::FileDialog::new().add_filter(tr("Ontologies (.json, .ttl, .owl)"), &["json", "ttl", "owl"]).pick_file() {
                    self.install_ontology(json!({ "path": p.to_string_lossy() }));
                }
            }
            "app.run_script" => self.run(ActionCall::new("app.run_script", Value::Null)),
            "app.replace_tags" => {
                let has = !self.editor.selection().is_empty();
                self.replace_win.show(has);
            }
            "app.copy" => {
                let ctx = self.ctx.clone();
                self.copy_selection(&ctx);
            }
            "app.paste" => self.paste_objects(true),
            "app.paste_in_place" => self.paste_objects(false),
            "app.add_notes" => {
                self.notes.added = true;
                self.notes.enabled = true;
                let server = self.settings.server();
                self.set_status(trf("Notes from {server} on: zoom in to see them", &[("server", &tr(&server.name))]));
            }
            "app.add_panoramax" | "app.add_mapillary" => {
                let source = if id == "app.add_mapillary" { photos::Source::Mapillary } else { photos::Source::Panoramax };
                self.photos.add(source);
                if source == photos::Source::Mapillary && self.photos.mapillary_token.trim().is_empty() {
                    // Mapillary needs the user's client token: where to paste it.
                    self.settings_win.show_section("map");
                    self.set_status(tr("⚠ Mapillary needs a client token: paste it in Settings → Map").into());
                } else {
                    self.set_status(trf("{source} photos added: zoom in (under {scale} m/pt) to see them", &[("source", &source.name()), ("scale", &source.max_scale())]));
                }
            }
            "app.add_photo_folder" => self.run(ActionCall::new("photos.add_folder", json!({}))),
            "app.new_note" => {
                self.notes.added = true;
                self.notes.enabled = true;
                self.map.cancel_drawing();
                self.map.placing_note = true;
                self.set_status(tr("Click on the map where the note should go · Esc cancels").into());
            }
            "app.history" => {
                let sel = self.editor.selection().to_vec();
                match (sel.as_slice(), self.editor.layer()) {
                    ([p], Some(l)) if l.ds.meta(*p).id > 0 => {
                        let id = l.ds.osm_id(*p);
                        self.queue_job(Job::History(id));
                    }
                    _ => self.set_status(tr("⚠ Select one object that exists on OpenStreetMap").into()),
                }
            }
            "app.settings" => self.settings_win.show(),
            // Around the selection, else the middle of the map.
            // The 3D view with its buildings layer on (with a module that
            // draws in 3D: a key bound to it does nothing without one).
            "app.buildings_3d" if self.editor.has_3d() => {
                let at = self.view3d_place();
                self.view3d.set_layer("buildings", true);
                self.view3d.show_at(at);
            }
            "app.building_mode" => {
                if self.editor.layer().is_none() {
                    self.run(ActionCall::new("file.new", Value::Null));
                }
                self.map.cancel_drawing();
                self.map.rect_mode = Some(Vec::new());
                self.set_status(tr("Building mode: click two corners, then the width · Esc leaves").into());
            }
            "ui.show_view" => {
                self.outliner.tab = outliner::Tab::View;
                self.show_left = true;
            }
            "app.open_style" => {
                if let Some(p) = rfd::FileDialog::new().add_filter(tr("MapCSS style"), &["mapcss", "css"]).pick_file() {
                    self.styles.remove(&p.to_string_lossy().into_owned()); // reload if edited
                    self.run(ActionCall::new("map.style", json!({ "style": p })));
                }
            }
            "app.review_close" => {
                self.review.close();
                self.map.change_overlay = None;
            }
            "ui.show_issues" => {
                self.outliner.tab = outliner::Tab::Issues;
                self.show_left = true;
            }
            "app.export_changes" => {
                let Some(l) = self.editor.layer() else { return };
                let base = mapache_io::base_name(&l.name);
                if let Some(p) = rfd::FileDialog::new().add_filter("osmChange", &["osc"]).set_file_name(format!("{base}.osc")).save_file() {
                    self.run(ActionCall::new("file.export_changes", json!({ "path": p })));
                }
            }
            // Which steps go in: chosen in its window, then saved.
            "app.export_journal" => self.script_save.show(),
            _ => {}
        }
    }

    /// Run a script (a list of actions, as "Export Session as Script"
    /// writes). Edits only: as one undo step, all or nothing. With files
    /// opened, data downloaded or layers closed: one by one, in order,
    /// stopping at the first error. Uploads never run from a script.
    fn run_script(&mut self, name: &str, calls: Vec<ActionCall>) {
        if calls.iter().any(|c| c.action == "osm.upload") {
            self.set_status(trf("⚠ {name}: macros don't upload — review and upload yourself", &[("name", &name)]));
            return;
        }
        let n = calls.len();
        let structural = |c: &ActionCall| matches!(c.action.as_str(), "file.open" | "file.new" | "file.save" | "reference.open" | "osm.download" | "osm.download_polygon" | "relation.download_members" | "osm.update" | "osm.update_areas" | "osm.download_referrers" | "osm.download_object" | "session.reset" | "layer.close") || c.action.starts_with("app.") || c.action.starts_with("ui.");
        if self.editor.layer().is_some() && !calls.iter().any(structural) {
            let batch = ActionCall::new("edit.batch", json!({ "name": name, "calls": calls }));
            let r = self.editor.run(&batch);
            // The edits' own messages first: the script's summary stays.
            self.handle_events();
            match r {
                Ok(_) => self.set_status(i18n::trnf("Macro {name}: {n} action, one undo step", "Macro {name}: {n} actions, one undo step", n, &[("name", &name)])),
                Err(e) => self.set_status(trf("⚠ {name}: {e}", &[("name", &name), ("e", &i18n::tr_msg(&e))])),
            }
            return;
        }
        for (i, c) in calls.iter().enumerate() {
            if c.action.starts_with("app.") || c.action.starts_with("ui.") {
                continue;
            }
            if let Err(e) = self.editor.run(c) {
                self.set_status(trf("⚠ {name}, action {i} ({action}): {e} — the ones before it stay done", &[("name", &name), ("i", &(i + 1)), ("action", &c.action), ("e", &i18n::tr_msg(&e))]));
                return;
            }
            if c.action == "file.open" {
                self.zoom_pending = true;
            }
        }
        self.handle_events();
        self.set_status(i18n::trnf("Macro {name}: {n} action", "Macro {name}: {n} actions", n, &[("name", &name)]));
    }

    /// Frame the selected objects (relations through their members). A
    /// reference feature is framed when no data is selected.
    fn zoom_to_selection(&mut self) {
        let mut b = self.editor.layer().map(|l| l.ds.bbox_of(&l.selection)).unwrap_or(BBox::EMPTY);
        if b.is_empty() {
            if let Some(f) = self.editor.selected_feature() {
                b = f.bbox();
            }
        }
        if b.is_empty() {
            self.set_status(tr("Nothing selected to zoom to").into());
            return;
        }
        // The 3D window, when open, looks at it too.
        let sel = self.editor.layer().map(|l| l.selection.clone()).unwrap_or_default();
        self.view3d.look_at(&b, &sel);
        self.frame(b);
    }

    /// Zoom to an area with some context: 15% of its size, at least ~20 m.
    fn frame(&mut self, mut b: BBox) {
        let pad_lat = ((b.max.lat - b.min.lat) / 7).max(2000);
        let pad_lon = ((b.max.lon - b.min.lon) / 7).max(2000);
        b.min.lat -= pad_lat;
        b.min.lon -= pad_lon;
        b.max.lat += pad_lat;
        b.max.lon += pad_lon;
        self.map.zoom_to(b);
    }

    fn handle_keys(&mut self, ctx: &egui::Context) {
        let done = self.editor.layer().map_or(0, |l| l.history.len_done());
        self.map_mode_base = match (self.props.map_mode_on(), self.map_mode_base) {
            (true, Some(b)) => Some(b.min(done)),
            (true, None) => Some(done),
            (false, _) => None,
        };
        if !cfg!(target_os = "macos") && ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::K)) {
            self.palette.toggle();
            return;
        }
        // Typed in the field that has the keyboard?
        let focused = ctx.memory(|m| m.focused());
        if focused != self.focus_seen {
            self.focus_seen = focused;
            self.typed_in_field = false;
        }
        if focused.is_some() && ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Text(_) | egui::Event::Paste(_) | egui::Event::Key { key: Key::Backspace | Key::Delete, pressed: true, .. }))) {
            self.typed_in_field = true;
        }
        let field = ctx.egui_wants_keyboard_input();
        let busy = self.palette.open || self.uploading() || self.settings_win.capturing();
        // The precision shapes window under the pointer: its keys.
        if !busy && (!field || !self.typed_in_field) && self.shapes_win.hovered(ctx) && self.shapes_win.keys(ctx) {
            return;
        }
        // A field with nothing typed in: undo and redo are the map's.
        if !busy && field && !self.typed_in_field {
            let pressed = ctx.input_mut(|i| self.keymap.iter().filter(|(_, id)| id == "edit.undo" || id == "edit.redo").find(|(k, _)| i.consume_shortcut(k)).map(|(_, id)| id.clone()));
            if let Some(id) = pressed {
                self.dispatch(&id);
                return;
            }
        }
        if busy || field {
            return;
        }
        if self.map.is_drawing() {
            return; // Enter/Esc/Backspace belong to the drawing.
        }
        if self.map.pending_area.is_some() && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter)) {
            self.download_pending_area();
            return;
        }
        // A module's map mode: Enter finishes, Backspace undoes the last
        // click (never what was done before the mode, nor deletes).
        if self.props.map_mode_on() && !self.had_focus {
            if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter)) {
                self.props.stop_map_mode();
                return;
            }
            if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Backspace) || i.consume_key(Modifiers::NONE, Key::Delete)) {
                if self.map_mode_base.is_some_and(|b| done > b) {
                    self.run(ActionCall::new("edit.undo", Value::Null));
                } else {
                    self.set_status(tr("Nothing to undo in this mode").into());
                }
                return;
            }
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            if self.had_focus {
                return;
            }
            if self.props.stop_map_mode() {
                return;
            }
            if self.map.pending_area.take().is_some() {
                self.set_status(tr("Download cancelled").into());
                return;
            }
            if std::mem::take(&mut self.map.picking_area) {
                self.set_status(tr("Download cancelled").into());
                return;
            }
            if self.editor.reference_selection().is_some() && self.editor.selection().is_empty() {
                self.run(ActionCall::new("reference.clear", Value::Null));
                return;
            }
            if self.review.open && self.editor.selection().is_empty() {
                self.run_app_command("app.review_close");
                return;
            }
            if self.map.radial_at.take().is_none() && !self.editor.selection().is_empty() {
                self.run(ActionCall::new("selection.clear", Value::Null));
            }
            return;
        }
        // On the map, as in JOSM: ⌘C copies the selected objects (and their
        // tags as text, for other apps); ⌘V pastes the objects at the pointer,
        // ⌥⌘V where they were; ⇧⌘V pastes tags onto the selection (also ⌘V
        // when no objects were copied).
        let (copy, paste, shift, alt) = ctx.input(|i| {
            let copy = i.events.iter().any(|e| matches!(e, egui::Event::Copy));
            let paste = i.events.iter().find_map(|e| if let egui::Event::Paste(t) = e { Some(t.clone()) } else { None });
            (copy, paste, i.modifiers.shift, i.modifiers.alt)
        });
        if copy && !self.editor.selection().is_empty() {
            self.copy_selection(&ctx);
            return;
        }
        if let Some(text) = paste {
            if !shift && self.editor.clipboard.is_some() {
                self.paste_objects(!alt);
            } else if !self.editor.selection().is_empty() {
                self.run(ActionCall::new("edit.paste_tags", json!({ "text": text })));
            }
            return;
        }
        let pressed: Option<String> = ctx.input_mut(|i| {
            self.keymap.iter().find(|(k, _)| i.consume_shortcut(k)).map(|(_, id)| id.clone())
        });
        if let Some(id) = pressed {
            self.dispatch(&id);
        }
    }

    fn update_preview(&mut self) {
        // A tool under the pointer, else one a panel asks for (with its
        // parameters: a sidewalk at some distance).
        let asked = self.props.preview_call.as_ref().or(self.map.click_preview.as_ref()).and_then(|c| c.action.strip_prefix("tool.").map(|t| (t.to_string(), c.params.clone())));
        self.preview_asked = asked.as_ref().map(|(t, p)| format!("{t}|{p}"));
        let (tool, params) = match (self.hovered_tool.clone(), asked) {
            (Some(t), _) => {
                let p = self.tool_params.get(&t).cloned().unwrap_or(Value::Null);
                (t, p)
            }
            (None, Some(x)) => x,
            (None, None) => {
                self.preview = None;
                return;
            }
        };
        let Some(l) = self.editor.layer() else { return };
        let key = (format!("{tool}|{params}"), l.selection.clone(), l.ds.generation());
        if self.preview.as_ref().is_some_and(|(k, _)| *k == key) {
            return;
        }
        let r = self.editor.preview_tool(&tool, &params).map(|(c, _)| c);
        self.preview = Some((key, r));
    }

    /// The tools that apply to the selection, in groups shown apart (the
    /// column, the radial menu): the Tools menu's sections, then Delete
    /// alone at the end. Move (dragging does it) and Purge (rare, and like
    /// Delete to look at; in the Tools menu and the palette) are left out,
    /// and so are empty groups.
    fn tool_groups(&self) -> Vec<Vec<ToolEntry>> {
        let Some(l) = self.editor.layer().filter(|l| !l.selection.is_empty()) else { return Vec::new() };
        let key: ApplicableKey = (l.uid, l.ds.generation(), l.selection.clone(), self.editor.tools().len());
        // While a button is held (a value dragged in the Adjust panel
        // changes the data every frame), the last result for this layer and
        // selection stands: worked out again once it's let go.
        let held = self.ctx.input(|i| i.pointer.any_down());
        let fresh = self.applicable.borrow().as_ref().is_some_and(|(k, _)| *k == key || (held && k.0 == key.0 && k.2 == key.2 && k.3 == key.3));
        if !fresh {
            let ids = self
                .editor
                .tools()
                .iter()
                .map(|t| t.info())
                .filter(|i| i.category != mapache_tools::Category::Panel && !matches!(i.id, "move" | "purge"))
                .map(|i| i.id)
                .filter(|id| self.editor.check(&format!("tool.{id}")).is_ok())
                .collect();
            *self.applicable.borrow_mut() = Some((key, ids));
        }
        let cached = self.applicable.borrow();
        let applies = |id: &str| cached.as_ref().is_some_and(|(_, ids)| ids.contains(&id));
        let mut groups = Vec::new();
        let mut delete = Vec::new();
        for (_, list) in self.editor.tool_sections() {
            let mut group = Vec::new();
            for i in list {
                if matches!(i.id, "move" | "purge") || !applies(i.id) {
                    continue;
                }
                let t = (i.id.to_string(), i.name.to_string(), keymap::display(&format!("tool.{}", i.id)), i.icon);
                if i.id == "delete" { delete.push(t) } else { group.push(t) }
            }
            if !group.is_empty() {
                groups.push(group);
            }
        }
        if !delete.is_empty() {
            groups.push(delete);
        }
        groups
    }
}

impl App {
    /// Layers whose edits would be lost: unsaved, with OSM changes.
    fn unsaved_layers(&self) -> Vec<String> {
        self.editor.layers().iter().filter(|l| l.is_dirty() && !l.ds.changes().is_empty()).map(|l| l.name.clone()).collect()
    }

    /// Street photos within 20 m of the one selected street, in order
    /// along it (at most 16), with what each is.
    fn photos_along_selection(&self) -> Vec<(usize, String)> {
        let Some(l) = self.editor.layer() else { return Vec::new() };
        let [mapache_core::Prim::Way(w)] = l.selection[..] else { return Vec::new() };
        if self.photos.photos.is_empty() || !mapache_mod_sidewalks::is_street(&l.ds, w) {
            return Vec::new();
        }
        let pts: Vec<LatLon> = l.ds.way(w).nodes.iter().map(|&n| l.ds.coord(n)).collect();
        let mut found: Vec<(f64, usize, f64)> = Vec::new();
        for (i, p) in self.photos.photos.iter().enumerate() {
            // In metres about the photo.
            let plane = mapache_core::geodesy::Plane::new(p.at);
            let line: Vec<[f64; 2]> = pts.iter().map(|&q| plane.to_plane(q)).collect();
            if let Some(on) = mapache_core::plane::nearest_on_line(&line, [0.0, 0.0]).filter(|on| on.dist < 20.0) {
                found.push((on.along, i, on.dist));
            }
        }
        found.sort_by(|a, b| a.0.total_cmp(&b.0));
        found.truncate(16);
        found
            .into_iter()
            .map(|(along, i, d)| {
                let p = &self.photos.photos[i];
                (i, format!("{} · {} · {:.0} m along, {:.0} m away", p.source, p.date, along, d))
            })
            .collect()
    }

    /// What the app keeps for the session (not the settings): pending
    /// loads, autosaves, panels, photos, notes, imagery back to the start.
    /// Everything open, into a session file.
    /// The window's title: the session's name ("Untitled" until one is
    /// saved or opened), the active data layer's, then what is selected
    /// (its id and name: w12: Calle 5 de Mayo; or how many).
    fn update_title(&mut self) {
        let session = self.session_path.as_ref().and_then(|p| p.file_stem()).map_or_else(|| tr("Untitled").to_string(), |s| s.to_string_lossy().into_owned());
        let title = match self.editor.layer() {
            Some(l) => {
                let picked = match l.selection.as_slice() {
                    [] => String::new(),
                    // With its name, when it has one.
                    [p] => match l.ds.name_or_ref(*p) {
                        Some(name) => format!(" | {}: {name}", l.ds.osm_id(*p)),
                        None => format!(" | {}", l.ds.osm_id(*p)),
                    },
                    sel => format!(" | {}", i18n::trnf("{n} object", "{n} objects", sel.len(), &[("n", &sel.len())])),
                };
                format!("{session} — {}{picked}", l.name)
            }
            None => session,
        };
        if title != self.title {
            self.ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
    }

    fn save_session(&mut self, path: PathBuf) {
        let center = LatLon::from_en(self.map.center);
        let file = session::SessionFile {
            version: session::VERSION,
            view: (center.lat(), center.lon(), self.map.scale),
            active: self.editor.active_index(),
            layers: self.editor.layers().iter().map(|l| session::DataEntry { name: l.name.clone(), path: l.path.clone(), visible: l.visible, unsaved: l.is_dirty() }).collect(),
            references: self
                .editor
                .references()
                .iter()
                .map(|r| session::ReferenceEntry { name: r.name.clone(), path: r.path.clone(), visible: r.visible, task_url: r.task.as_ref().map(|t| t.boundary_url()), site: r.task.as_ref().and_then(|t| t.site.clone()) })
                .collect(),
            imagery: self
                .imagery
                .layers
                .iter()
                .map(|l| session::ImageryEntry { source: l.source.entry(&self.imagery.keys), name: l.name.clone(), visible: l.visible, opacity: l.opacity, offset: l.offset })
                .collect(),
            photos: self.photos.layers.iter().filter(|(s, _)| *s != photos::Source::Local).map(|(s, _)| s.name().to_string()).chain(self.photos.local_dirs.iter().map(|d| format!("folder:{}", d.display()))).collect(),
            notes: self.notes.enabled,
            windows: session::Windows {
                left: Some(self.show_left),
                right: Some(self.show_right),
                left_tab: Some(self.outliner.tab.name().into()),
                view3d: self.view3d.state(),
                changesets: self.changesets.open,
                review: self.review.open,
            },
        };
        let json = match serde_json::to_string_pretty(&file) {
            Ok(j) => j,
            Err(e) => return self.warn(e),
        };
        let data: Vec<&mapache_core::DataSet> = self.editor.layers().iter().map(|l| &l.ds).collect();
        match mapache_io::session::write(&path, &json, &data) {
            Ok(()) => {
                let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                self.set_status(i18n::trnf("Session saved to {name}: {n} data layer", "Session saved to {name}: {n} data layers", data.len(), &[("name", &name)]));
                self.remember_file(&path);
                self.session_path = Some(path);
                self.update_title();
            }
            Err(e) => self.warn(e),
        }
    }

    /// Open a session file in place of what is open (refused while a
    /// layer has unsaved edits).
    fn open_session(&mut self, path: PathBuf) {
        let unsaved = self.unsaved_layers();
        if !unsaved.is_empty() {
            return self.set_status(trf("⚠ Save or close the layers with unsaved changes first: {names}", &[("names", &unsaved.join(", "))]));
        }
        let (json, data) = match mapache_io::session::read(&path) {
            Ok(x) => x,
            Err(e) => return self.warn(e),
        };
        let file: session::SessionFile = match serde_json::from_str(&json) {
            Ok(f) => f,
            Err(e) => return self.set_status(trf("⚠ Not a Mapache session: {e}", &[("e", &e.to_string())])),
        };
        self.run(ActionCall::new("session.reset", json!({ "force": true })));
        self.imagery.layers.clear();
        let mut problems: Vec<String> = Vec::new();
        for (entry, ds) in file.layers.iter().zip(data) {
            // Saving with ⌘S writes there: only somewhere safe to.
            let save_to = entry.path.as_deref().and_then(|p| session::save_path(&path, p));
            if entry.path.is_some() && save_to.is_none() {
                problems.push(trf("{name} will ask where to save: its file isn't in the session's folder", &[("name", &entry.name)]));
            }
            let at = save_to.clone().unwrap_or_else(|| path.with_file_name(&entry.name));
            self.editor.open_loaded(at, ds, Default::default(), 0);
            if let Some(l) = self.editor.layer_mut() {
                l.name = entry.name.clone();
                l.path = save_to;
                l.visible = entry.visible;
                if entry.unsaved {
                    l.mark_unsaved();
                }
            }
        }
        if let Some(i) = file.active.filter(|&i| i < self.editor.layers().len()) {
            self.run(ActionCall::new("layer.activate", json!({ "index": i })));
        }
        for r in &file.references {
            if r.path.is_file() {
                self.queue_job(Job::Reference(r.path.clone(), loader::RefMeta { name: Some(r.name.clone()), task_url: r.task_url.clone(), site: r.site.clone() }));
            } else {
                problems.push(trf("{name} isn't at {path} any more", &[("name", &r.name), ("path", &r.path.display().to_string())]));
            }
        }
        problems.extend(self.restore_imagery(&file.imagery));
        for p in &file.photos {
            match p.as_str() {
                "Panoramax" => self.run_app_command("app.add_panoramax"),
                "Mapillary" => self.run_app_command("app.add_mapillary"),
                p => {
                    if let Some(dir) = p.strip_prefix("folder:") {
                        self.photos.add_folder(std::path::Path::new(dir), &self.ctx, false);
                    }
                }
            }
        }
        if file.notes {
            self.run_app_command("app.add_notes");
        }
        self.handle_events();
        // The view as it was: after the loads above, and kept while the
        // reference layers still loading come in.
        let (lat, lon, scale) = file.view;
        self.set_view(lat, lon, scale);
        self.keep_view = true;
        // The panels and windows as they were.
        let w = &file.windows;
        if let Some(v) = w.left {
            self.show_left = v;
        }
        if let Some(v) = w.right {
            self.show_right = v;
        }
        if let Some(t) = w.left_tab.as_deref().and_then(outliner::Tab::from_name) {
            self.outliner.tab = t;
        }
        if let Some(v) = &w.view3d {
            self.view3d.restore(v);
        }
        self.changesets.open = w.changesets;
        if w.review {
            self.review.open();
        }
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let msg = i18n::trnf("Opened session {name}: {n} data layer", "Opened session {name}: {n} data layers", file.layers.len(), &[("name", &name)]);
        self.set_status(if problems.is_empty() { msg } else { format!("{msg} · ⚠ {}", problems.join(" · ")) });
        self.session_path = Some(path);
        self.update_title();
    }

    /// A file or session opened or saved, first in the recent ones.
    fn remember_file(&mut self, path: &std::path::Path) {
        let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        mapache_editor::config::remember_file(&mut self.settings.recent_files, &path, cache::now());
        self.save_settings();
    }

    /// A download asked for (an area, a query), first in the recent ones
    /// and in this session's, to ask it again. Downloads of the selection
    /// (inside a polygon, along a line) and updates aren't kept: they
    /// depend on what is loaded.
    fn remember_download(&mut self, action: &str, params: &Value) {
        let Ok(Some(b)) = mapache_tools::bbox_param(params, "bbox") else { return };
        let (c, size) = (b.center(), mapache_core::measure::format_box(&b));
        let label = match action {
            "osm.download" => format!("{size} · {:.3}, {:.3}", c.lat(), c.lon()),
            "osm.download_query" => {
                let q = params.get("query").and_then(Value::as_str).unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ");
                let q = if q.chars().count() > 40 { format!("{}…", q.chars().take(40).collect::<String>()) } else { q };
                format!("{q} · {size}")
            }
            _ => return,
        };
        let d = mapache_editor::config::RecentDownload { action: action.to_string(), params: params.clone(), label, at: cache::now() };
        mapache_editor::config::remember_download(&mut self.session_downloads, d.clone());
        mapache_editor::config::remember_download(&mut self.settings.recent_downloads, d);
        self.save_settings();
    }

    /// What is open now, to pick it up again: the session file if the work
    /// came from one, else the data and reference layers' files and this
    /// session's downloads; the imagery and the view.
    fn last_work(&self) -> mapache_editor::config::LastWork {
        let center = LatLon::from_en(self.map.center);
        let mut files: Vec<PathBuf> = Vec::new();
        if let Some(s) = &self.session_path {
            files.push(s.clone());
        } else {
            files.extend(self.editor.layers().iter().filter_map(|l| l.path.clone()));
            files.extend(self.editor.references().iter().map(|r| r.path.clone()));
        }
        let imagery = self
            .imagery
            .layers
            .iter()
            .filter_map(|l| serde_json::to_value(session::ImageryEntry { source: l.source.entry(&self.imagery.keys), name: l.name.clone(), visible: l.visible, opacity: l.opacity, offset: l.offset }).ok())
            .collect();
        let downloads = if self.session_path.is_some() { Vec::new() } else { self.session_downloads.clone() };
        mapache_editor::config::LastWork { files, downloads, imagery, view: Some((center.lat(), center.lon(), self.map.scale)) }
    }

    /// Open again what was open when the app last closed: the files, the
    /// same downloads (fresh data), the imagery and the view.
    fn resume(&mut self) {
        let Some(w) = self.settings.last_work.clone() else { return };
        if !w.imagery.is_empty() && !w.files.iter().any(|f| is_session(f)) {
            let entries: Vec<session::ImageryEntry> = w.imagery.iter().filter_map(|v| serde_json::from_value(v.clone()).ok()).collect();
            self.imagery.layers.clear();
            for p in self.restore_imagery(&entries) {
                self.warn(p);
            }
        }
        for f in &w.files {
            if f.exists() {
                self.open_file(f.clone());
            } else {
                self.warn(trf("{path} isn't there any more", &[("path", &f.display().to_string())]));
            }
        }
        for d in &w.downloads {
            self.run(ActionCall::new(&d.action, d.params.clone()));
        }
        if let Some((lat, lon, scale)) = w.view {
            self.set_view(lat, lon, scale);
            self.zoom_pending = false;
        }
    }

    /// The imagery layers a session (or the last work) lists, added; what
    /// went wrong with any.
    fn restore_imagery(&mut self, entries: &[session::ImageryEntry]) -> Vec<String> {
        let mut problems = Vec::new();
        for e in entries {
            match imagery::Source::from_entry(&e.source, &self.imagery.keys) {
                Ok(src) => {
                    self.imagery.add(std::sync::Arc::new(src));
                    if let Some(l) = self.imagery.layers.last_mut() {
                        l.name = e.name.clone();
                        l.visible = e.visible;
                        l.opacity = e.opacity;
                        l.offset = e.offset;
                    }
                }
                Err(err) => problems.push(err),
            }
        }
        problems
    }

    /// The start window, while open, and what it asks for.
    fn start_window(&mut self, ctx: &egui::Context) {
        if !self.start.open {
            return;
        }
        let server = self.settings.server();
        let dev = (!server.is_real()).then(|| server.web.trim_start_matches("https://").trim_start_matches("http://").trim_end_matches('/').to_string());
        let st = start_ui::StartState {
            version: version_label(),
            new_version: self.new_version.clone(),
            dev_server: dev,
            recover: &mut self.recover,
            recent: &self.settings.recent_files,
            downloads: &self.settings.recent_downloads,
            last: self.settings.last_work.as_ref(),
            show_at_start: !self.settings.start_window_off,
        };
        let outs = self.start.ui(ctx, st);
        use start_ui::StartOut;
        for o in outs {
            match o {
                StartOut::Recover => self.apply_recovery("recover"),
                StartOut::Discard => self.apply_recovery("discard"),
                StartOut::Open(p) => self.open_file(p),
                StartOut::Forget(p) => {
                    self.settings.recent_files.retain(|r| r.path != p);
                    self.save_settings();
                }
                StartOut::ClearRecent => {
                    self.settings.recent_files.clear();
                    self.save_settings();
                }
                // Asked again, and the map fits its area (it may be anywhere).
                StartOut::Download(d) => {
                    let area = mapache_tools::bbox_param(&d.params, "bbox").ok().flatten();
                    self.run(ActionCall::new(&d.action, d.params));
                    if let Some(b) = area {
                        self.map.zoom_to(b);
                        self.zoom_pending = false;
                    }
                }
                StartOut::Resume => self.resume(),
                StartOut::ShowAtStart(on) => {
                    self.settings.start_window_off = !on;
                    self.save_settings();
                }
                StartOut::Settings(section) => self.settings_win.show_section(section),
                StartOut::Url(u) => ctx.open_url(egui::OpenUrl::new_tab(u)),
            }
        }
    }

    fn reset_app_session(&mut self) {
        self.session_path = None;
        self.session_downloads.clear();
        self.update_title();
        self.open_queue.clear();
        self.autosave.clear_own();
        let old = std::mem::take(&mut self.props);
        self.props.favorites = old.favorites;
        self.props.recent = old.recent;
        self.props.hints = old.hints;
        self.review = Default::default();
        self.history_win = Default::default();
        self.wiki = Default::default();
        self.query_win = Default::default();
        self.notes = Default::default();
        let token = std::mem::take(&mut self.photos.mapillary_token);
        self.photos = Default::default();
        self.photos.mapillary_token = token;
        self.imagery = imagery::Imagery::new(self.ctx.clone());
        self.imagery.keys = self.settings.imagery_keys.clone();
        self.imagery.custom = self.settings.custom_imagery.clone();
        if let Some(src) = self.settings.start_imagery().and_then(|id| imagery::builtin().into_iter().find(|s| s.id == id)) {
            self.imagery.add(src);
        }
        self.preview = None;
        self.last_tool = None;
        self.remote_after = None;
        self.zoom_target = None;
        self.keep_view = false;
        // The editor empties after this (session.reset): the start layer
        // comes once it has.
        self.start_layer_due = true;
        self.set_status(tr("New session").into());
    }

    /// An empty data layer to draw on right away, when nothing else is
    /// open or on its way (Settings → Map can turn it off).
    fn add_start_layer(&mut self) {
        self.start_layer = None;
        if self.settings.start_layer_off || !self.editor.layers().is_empty() || !self.open_queue.is_empty() {
            return;
        }
        if self.editor.run(&ActionCall::new("file.new", json!({ "name": tr("New layer") }))).is_ok() {
            self.start_layer = self.editor.layer().map(|l| l.uid);
        }
    }

    /// The start layer gives way to the first layer that comes (a file,
    /// a session, a recovered one) while it is still empty; once it holds
    /// anything, it is the user's.
    fn drop_start_layer(&mut self) {
        let Some(uid) = self.start_layer else { return };
        let layers = self.editor.layers();
        let Some(i) = layers.iter().position(|l| l.uid == uid) else {
            self.start_layer = None;
            return;
        };
        let ds = &layers[i].ds;
        if ds.node_count() + ds.way_count() + ds.relation_count() > 0 {
            self.start_layer = None;
        } else if layers.len() > 1 {
            self.start_layer = None;
            let _ = self.editor.run(&ActionCall::new("layer.close", json!({ "index": i })));
        }
    }

    /// A new session with unsaved edits: discard them or not.
    fn reset_guard(&mut self, ctx: &egui::Context) {
        if !self.reset_asking {
            return;
        }
        let names = self.unsaved_layers();
        if !names.is_empty() {
            let Some(choice) = leave_ui::ask(ctx, leave_ui::Leaving::NewSession, &names, self.saving_asks_where()) else { return };
            self.reset_asking = false;
            if self.leave(choice) {
                self.run(ActionCall::new("session.reset", json!({ "force": true })));
            }
            return;
        }
        let choice = theme::confirm(ctx, "reset_session", tr("Start a new session?"), tr("Start over"), false, |ui| {
            ui.label(tr("Every layer closes (data, reference, photos and notes) and the map starts empty. Nothing unsaved is lost."));
        });
        match choice {
            Some(true) => {
                self.reset_asking = false;
                self.run(ActionCall::new("session.reset", json!({ "force": true })));
            }
            Some(false) => self.reset_asking = false,
            None => {}
        }
    }

    /// Closing the window during an upload waits for it: killed halfway,
    /// the server may have taken some of it while the layer still has its
    /// new objects as new, which the next upload would create again.
    fn upload_quit_guard(&mut self, ctx: &egui::Context) -> bool {
        if self.quit_after_upload && !self.uploading() {
            self.quit_after_upload = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return false;
        }
        if !self.uploading() {
            return false;
        }
        if ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.quit_after_upload = true;
        }
        if self.quit_after_upload {
            let mut stay = false;
            theme::modal(ctx, "quit-upload", |ui| {
                ui.set_width(420.0);
                theme::dialog_title(ui, tr("Quitting when the upload ends"));
                ui.label(tr("Stopping an upload halfway can leave the server with part of it while this layer doesn't know, and the next upload would create those objects again."));
                ui.add_space(theme::space::L);
                if ui.button(tr("Keep Mapache open")).clicked() {
                    stay = true;
                }
            });
            if stay {
                self.quit_after_upload = false;
            }
        }
        true
    }

    /// Closing the window with unsaved edits asks first.
    fn quit_guard(&mut self, ctx: &egui::Context) {
        if self.upload_quit_guard(ctx) {
            return;
        }
        if ctx.input(|i| i.viewport().close_requested()) && !self.quit_confirmed && self.debug.screenshot.is_none() && self.debug.shots.is_empty() && !self.unsaved_layers().is_empty() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.quit_asking = true;
        }
        if !self.quit_asking {
            return;
        }
        let names = self.unsaved_layers();
        let Some(choice) = leave_ui::ask(ctx, leave_ui::Leaving::Quit, &names, self.saving_asks_where()) else { return };
        self.quit_asking = false;
        if self.leave(choice) {
            self.quit_confirmed = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    /// Do what was chosen about the unsaved edits; whether to go on
    /// (quit, start over): saved, or let go.
    fn leave(&mut self, choice: leave_ui::Leave) -> bool {
        use leave_ui::Leave;
        match choice {
            Leave::Save => self.save_unsaved(),
            Leave::SaveSession => {
                let Some(p) = rfd::FileDialog::new().add_filter(tr("Mapache session"), &["mapache"]).set_file_name("session.mapache").save_file() else { return false };
                self.save_session(p.clone());
                self.session_path.as_ref() == Some(&p)
            }
            Leave::Review => {
                self.run_app_command("app.review");
                false
            }
            Leave::Discard => true,
            Leave::Cancel => false,
        }
    }

    /// Whether saving the unsaved layers asks where for some (they have
    /// no .osm of their own to save into).
    fn saving_asks_where(&self) -> bool {
        self.editor.layers().iter().any(|l| l.is_dirty() && !l.ds.changes().is_empty() && !l.path.as_ref().is_some_and(|p| mapache_io::is_osm_xml(p)))
    }

    /// Save each layer with unsaved edits to its .osm, asking where for
    /// those without one; the active layer stays. Whether all were saved
    /// (a dialog cancelled or a write that failed stops it).
    fn save_unsaved(&mut self) -> bool {
        let active = self.editor.active_index();
        let todo: Vec<usize> = self.editor.layers().iter().enumerate().filter(|(_, l)| l.is_dirty() && !l.ds.changes().is_empty()).map(|(i, _)| i).collect();
        let mut all = true;
        for i in todo {
            self.run(ActionCall::new("layer.activate", json!({ "index": i })));
            let Some(l) = self.editor.layer() else { continue };
            let path = match &l.path {
                Some(p) if mapache_io::is_osm_xml(p) => Some(p.clone()),
                _ => {
                    let base = mapache_io::base_name(&l.name);
                    rfd::FileDialog::new().set_title(trf("Save {name}", &[("name", &l.name)])).add_filter("OSM XML", &["osm"]).set_file_name(format!("{base}.osm")).save_file()
                }
            };
            let Some(path) = path else {
                all = false;
                break;
            };
            self.run(ActionCall::new("file.save", json!({ "path": path })));
            if path.exists() {
                self.remember_file(&path);
            }
            if self.editor.layer().is_some_and(|l| l.is_dirty()) {
                all = false;
                break;
            }
        }
        if let Some(i) = active {
            self.run(ActionCall::new("layer.activate", json!({ "index": i })));
        }
        all
    }

    /// Offer the autosaves of a session that ended badly.
    fn recovery_dialog(&mut self, ctx: &egui::Context) {
        // The start window has it, while open.
        if self.recover.is_empty() || self.start.open {
            return;
        }
        let mut choice = None;
        theme::modal(ctx, "recover", |ui| {
            ui.set_width(460.0);
            theme::dialog_title(ui, icons::with("life-buoy", tr("Recover unsaved edits?")));
            ui.label(RichText::new(tr("Mapache closed without saving these layers. Their last autosave can be reopened.")).weak());
            ui.add_space(theme::space::M);
            for (f, on) in &mut self.recover {
                let source = f.meta.source.as_ref().and_then(|p| p.file_name()).map(|n| trf(" · from {file}", &[("file", &n.to_string_lossy())])).unwrap_or_default();
                ui.checkbox(on, i18n::trnf("{name} — {n} change, {ago}{source}", "{name} — {n} changes, {ago}{source}", f.meta.changes, &[("name", &f.meta.name), ("ago", &autosave::ago(f.meta.saved)), ("source", &source)]));
            }
            ui.add_space(theme::space::L);
            ui.horizontal(|ui| {
                let any = self.recover.iter().any(|(_, on)| *on);
                if ui.add_enabled(any, egui::Button::new(icons::with("rotate-ccw", tr("Recover")))).clicked() {
                    choice = Some("recover");
                }
                if ui.add_enabled(any, egui::Button::new(icons::with("trash-2", tr("Discard")))).on_hover_text(tr("Delete the selected autosaves for good")).clicked() {
                    choice = Some("discard");
                }
                if ui.button(tr("Not now")).on_hover_text(tr("Ask again next time")).clicked() {
                    choice = Some("later");
                }
            });
        });
        if std::env::var_os("MAPACHE_AUTO_RECOVER").is_some() {
            choice = Some("recover"); // test hook
        }
        if let Some(c) = choice {
            self.apply_recovery(c);
        }
    }

    /// Recover the autosaves ticked, discard them, or leave them for next
    /// time ("later").
    fn apply_recovery(&mut self, choice: &str) {
        match Some(choice) {
            Some("recover") => {
                for (f, on) in std::mem::take(&mut self.recover) {
                    if on {
                        self.queue_job(Job::Recover(f));
                    }
                }
            }
            Some("discard") => {
                self.recover.retain(|(f, on)| {
                    if *on {
                        autosave::discard(f);
                    }
                    !*on
                });
            }
            Some(_) => self.recover.clear(),
            None => {}
        }
    }
}

impl eframe::App for App {
    /// Panel widths, dialog positions and folded sections are kept between
    /// sessions (not in scripted screenshots).
    fn persist_egui_memory(&self) -> bool {
        std::env::var_os("MAPACHE_SCREENSHOT").is_none()
    }

    fn on_exit(&mut self) {
        // What was open, to pick it up again next time.
        if std::env::var_os("MAPACHE_SCREENSHOT").is_none() {
            self.settings.last_work = Some(self.last_work()).filter(|w| !w.is_empty());
            self.save_settings();
        }
        // The 3D view's own window where it was left.
        if self.view3d.window_rect != self.settings.view3d_window_rect && std::env::var_os("MAPACHE_SCREENSHOT").is_none() {
            self.settings.view3d_window_rect = self.view3d.window_rect;
            self.save_settings();
        }
        // A clean exit leaves nothing to recover; with unsaved edits (no
        // confirmation reached: the system ended the app) the autosave
        // stays, written once more so the last minute isn't lost.
        if (self.quit_confirmed || self.unsaved_layers().is_empty()) && !self.uploading() {
            self.autosave.clear_own();
        } else if let Some(e) = self.autosave.flush(&self.editor) {
            eprintln!("autosave at exit: {e}");
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let mut calls: Vec<ActionCall> = Vec::new();
        let mut app_cmds: Vec<&'static str> = Vec::new();
        // A value dragged in Settings, let go: now to disk.
        if self.settings_unsaved && !ctx.input(|i| i.pointer.any_down()) {
            self.settings_unsaved = false;
            self.save_settings();
        }
        // Choices made in panels: kept (to disk once the pointer is up).
        if let Some(values) = theme::take_prefs() {
            self.settings.panel_prefs = values;
            self.settings_unsaved = true;
        }
        // Sections opened or folded last frame: keep them for next time.
        if let Some(open) = theme::take_folds() {
            self.settings.open_sections = open;
            self.save_settings();
        }
        // Files opened from Finder or dropped on the Dock icon; the system
        // asking to quit (Dock, logout), as closing the window.
        #[cfg(target_os = "macos")]
        {
            if macos_open::take_quit() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            for path in macos_open::take() {
                self.open_file(path);
            }
        }
        // Requests from "Edit in JOSM" links (remote control).
        let remote_cmds = self.remote.as_ref().map(|r| r.take()).unwrap_or_default();
        for c in remote_cmds {
            if c.needs_consent().is_some() {
                self.remote_pending.push(c);
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            } else {
                self.remote_command(c, &ctx);
            }
        }
        self.remote_consent(&ctx);
        self.agents_frame(&ctx);

        let loading = self.loading.is_some() || !self.open_queue.is_empty() || self.outliner.analysis.busy() || self.agent_wait();
        if self.start_layer_due && self.editor.layers().is_empty() {
            self.start_layer_due = false;
            self.add_start_layer();
        }
        self.drop_start_layer();
        for c in self.debug.later() {
            self.run(c);
        }
        if self.debug.tick(loading) {
            let actions = std::mem::take(&mut self.debug.actions);
            let framed = actions.iter().any(|c| c.action == "view.fit");
            for c in actions {
                // App commands (ui.*, app.*, view.*) too, for UI checks
                // (run() passes them on, with their params where they take
                // any).
                self.run(c);
            }
            if let Some((lat, lon, scale)) = self.debug.view {
                self.set_view(lat, lon, scale);
            } else if !self.editor.selection().is_empty() && !framed {
                self.zoom_to_selection();
                self.zoom_pending = false;
            }
            if let Some(q) = self.debug.palette.take() {
                self.palette.open_with(&q);
            }
            if let Some((way, dir, i)) = self.debug.lane_pick.take() {
                lanes_ui::set_picked(ui.ctx(), &way, Some((dir, i)));
            }
            if let Some([a, b, c, d]) = self.debug.area {
                let (p, q) = (mapache_core::geo::project(a, b), mapache_core::geo::project(c, d));
                self.map.pending_area = Some((p, q));
            }
            match self.debug.tab.as_deref() {
                Some("issues") => self.outliner.tab = outliner::Tab::Issues,
                Some("history") => self.outliner.tab = outliner::Tab::History,
                Some("changes") => self.outliner.tab = outliner::Tab::Changes,
                Some("layers") => self.outliner.tab = outliner::Tab::Layers,
                Some("review") => self.run_app_command("app.review"),
                Some("review-selection") => self.run_app_command("app.review_selection"),
                Some("changesets") => self.changesets.open = true,
                Some("agents") => self.agents_window.open = true,
                Some("imagery-offsets") => self.debug.offsets_pending = true,
                Some("view") => self.outliner.tab = outliner::Tab::View,
                Some("ontologies") => self.outliner.tab = outliner::Tab::Ontologies,
                Some("analysis") => self.outliner.tab = outliner::Tab::Analysis,
                Some("imagery") => self.imagery.browser.open = true,
                Some("photos") => {
                    self.photos.add(photos::Source::Panoramax);
                    self.photos.add(photos::Source::Mapillary);
                }
                Some("notes") => {
                    self.notes.added = true;
                    self.notes.enabled = true;
                }
                Some("object-history") => self.run_app_command("app.history"),
                Some("change-type") => {
                    self.props.open_type_search();
                    // MAPACHE_TYPE_SEARCH: something typed in it.
                    if let Ok(q) = std::env::var("MAPACHE_TYPE_SEARCH") {
                        self.props.search = Some(q);
                    }
                }
                Some("imagery-address") => self.imagery.address.open = true,
                // What quitting asks with unsaved edits (make some first).
                Some("quit") => self.quit_asking = true,
                Some("query") => {
                    self.query_win.show();
                    // MAPACHE_QUERY: something typed in it; MAPACHE_QUERY_ERROR:
                    // back from Overpass with that error.
                    if let Ok(q) = std::env::var("MAPACHE_QUERY") {
                        match std::env::var("MAPACHE_QUERY_ERROR") {
                            Ok(e) => self.query_win.show_failed(&q, &e),
                            Err(_) => self.query_win.text = q,
                        }
                    }
                }
                Some(t) if t.starts_with("settings") => self.settings_win.show_section(t.trim_start_matches("settings").trim_start_matches(':')),
                _ => {}
            }
            if let Some(i) = self.debug.imagery {
                if let Some(src) = imagery::builtin().get(i) {
                    self.imagery.add(src.clone());
                }
                self.outliner.tab = outliner::Tab::Layers;
            }
        }
        let busy = self.loading.is_some() || self.map.preparing > 0 || self.editor.issues_stale() || self.wikidata_facts.is_some() || self.notes.pending() || self.view3d.busy() || self.agent_wait();
        self.debug.maybe_screenshot(&ctx, busy);
        if let Some((lat, lon, scale)) = self.debug.next_shot(&ctx, busy || self.map.lanes_left > 0, self.map.rect) {
            self.set_view(lat, lon, scale);
        }
        if let Some(t) = &self.debug.hover_tool {
            self.hovered_tool = Some(t.clone());
        }

        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        for p in dropped {
            self.open_file(p);
        }
        self.poll_loading();
        if !self.remote_imagery.is_empty() {
            self.poll_remote_imagery(&ctx);
        }
        self.poll_brands(&ctx);
        self.poll_ontology_install();
        self.poll_wikidata_facts();
        self.map.loading = self.loading.is_some();
        self.refresh_upload(&ctx);
        #[cfg(target_os = "macos")]
        {
            for id in self.native_menu.poll() {
                // What might stop it, then what came of it.
                if debug::menu_log() {
                    eprintln!(
                        "menu: {id} picked up (can run: {}, palette open: {}, asking to reset: {}, loading: {}, uploading: {}, keyboard in a field: {})",
                        self.can_run(&id),
                        self.palette.open,
                        self.reset_asking,
                        self.loading.as_ref().map_or("no".to_string(), |l| l.name.clone()),
                        self.uploading(),
                        ctx.egui_wants_keyboard_input()
                    );
                }
                if self.settings_win.captured_from_menu(&mut self.keys, &id) {
                    self.apply_keys();
                } else {
                    self.dispatch(&id);
                    if debug::menu_log() {
                        eprintln!("menu: {id} done (palette open: {}, asking to reset: {})", self.palette.open, self.reset_asking);
                    }
                }
            }
            let states: Vec<(String, bool)> = self
                .menus
                .iter()
                .flat_map(|m| &m.entries)
                .filter_map(|e| if let menus::Entry::Item { id, .. } = e { Some(id.clone()) } else { None })
                .map(|id| {
                    let on = self.can_run(&id);
                    (id, on)
                })
                .collect();
            self.native_menu.sync_enabled(|id| states.iter().find(|(i, _)| i == id).is_none_or(|(_, on)| *on));
            self.native_menu.sync_checked(|id| self.toggle_state(id));
        }
        self.handle_keys(&ctx);
        self.update_preview();
        let mut hovered_tool: Option<String> = None;

        // ---------------- top bar
        let mut menu_click: Option<String> = None;
        let top_panel = egui::Panel::top("top").frame(theme::panel_frame(ui.style()).inner_margin(egui::Margin::symmetric(theme::MARGIN as i8, theme::space::S as i8))).show(ui, |ui| {
            if !cfg!(target_os = "macos") {
                menu_click = menus::egui_bar(ui, &self.menus, |id| self.can_run(id), |id| self.toggle_state(id));
            }
            ui.horizontal(|ui| {
                // The tip: the menu's name and the command's key as the keymap
                // has it now.
                let key_tip = |name: &str, id: &str| match keymap::display(id) {
                    Some(k) => format!("{name}  {}", icons::shortcut(&k)),
                    None => name.to_string(),
                };
                let tool_button = |ui: &mut egui::Ui, icon: &str, tip: &str, enabled: bool| {
                    let b = egui::Button::new(RichText::new(icons::icon(icon)).size(theme::size::ICON + 1.0)).min_size(Vec2::new(28.0, 28.0));
                    ui.add_enabled(enabled, b).on_hover_text(tip).on_disabled_hover_text(tip).clicked()
                };
                // Spaced as the left panel's tab buttons; groups apart.
                ui.spacing_mut().item_spacing.x = 4.0;
                // A line between groups, clear on the bar's background.
                let group = |ui: &mut egui::Ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::new(theme::space::L, 28.0), egui::Sense::hover());
                    let color = ui.visuals().weak_text_color().gamma_multiply(0.6);
                    ui.painter().line_segment([egui::pos2(r.center().x, r.top() + 4.0), egui::pos2(r.center().x, r.bottom() - 4.0)], egui::Stroke::new(1.0, color));
                };
                if tool_button(ui, "folder-open", &key_tip(tr("Open…"), "app.open_dialog"), true) {
                    app_cmds.push("app.open_dialog");
                }
                if tool_button(ui, "save", &key_tip(tr("Save"), "app.save"), self.editor.layer().is_some()) {
                    app_cmds.push("app.save");
                }
                group(ui);
                if tool_button(ui, "cloud-download", &key_tip(tr("Download Area…"), "app.download_area"), true) {
                    app_cmds.push("app.download_area");
                }
                // As the menu: with changes to upload (or to close it).
                if tool_button(ui, "cloud-upload", &key_tip(tr("Review & Upload Changes…"), "app.review"), self.has_upload() || self.review.open) {
                    app_cmds.push(if self.review.open { "app.review_close" } else { "app.review" });
                }
                group(ui);
                if tool_button(ui, "undo-2", &key_tip(tr("Undo"), "edit.undo"), self.editor.check("edit.undo").is_ok()) {
                    calls.push(ActionCall::new("edit.undo", Value::Null));
                }
                if tool_button(ui, "redo-2", &key_tip(tr("Redo"), "edit.redo"), self.editor.check("edit.redo").is_ok()) {
                    calls.push(ActionCall::new("edit.redo", Value::Null));
                }
                // A group for the 3D view and precision shapes, when either is there.
                let shapes_on = self.editor.modules().any(|(m, on)| on && m.id == "shapes");
                if self.editor.has_3d() || shapes_on {
                    group(ui);
                }
                // The 3D view around the selection (or the map's middle),
                // lit while it shows; again closes it. Only with a module
                // that draws in 3D (3D view, Buildings): the window closes
                // when the last one is turned off.
                if !self.editor.has_3d() {
                    self.view3d.open = false;
                }
                let open3d = self.view3d.open;
                if self.editor.has_3d() {
                    let tip = key_tip(tr("3D view around the selection (or the map's middle)"), "app.buildings_3d");
                    let b = egui::Button::new(RichText::new(icons::icon("box")).size(theme::size::ICON + 1.0)).selected(open3d).min_size(Vec2::new(28.0, 28.0));
                    if ui.add_enabled(self.editor.layer().is_some() || open3d, b).on_hover_text(&tip).on_disabled_hover_text(&tip).clicked() {
                        if open3d {
                            self.view3d.open = false;
                        } else {
                            app_cmds.push("app.buildings_3d");
                        }
                    }
                }
                // The precision shapes window (its module on), beside it:
                // lit while open; again closes it.
                if shapes_on {
                    // Areas selected (a box selection's nodes aside, a ring as
                    // its multipolygon): opened to edit, unless they are what
                    // the window edits already (then it closes).
                    let open = self.shapes_win.open;
                    let areas: Vec<String> = self.editor.layer().map(|l| l.ds.id_strings(mapache_mod_shapes::existing::areas_of(&l.ds, &l.selection))).unwrap_or_default();
                    let to_edit = !areas.is_empty() && !(open && self.shapes_win.sources() == areas);
                    let tip = if to_edit { tr("Edit the selection precisely") } else { tr("Precision shapes") };
                    let b = egui::Button::new(RichText::new(icons::icon("drafting-compass")).size(theme::size::ICON + 1.0)).selected(open).min_size(Vec2::new(28.0, 28.0));
                    if ui.add(b).on_hover_text(tip).clicked() {
                        if to_edit {
                            calls.push(ActionCall::new("shapes.edit", json!({ "ids": areas })));
                        } else if open {
                            self.shapes_win.close();
                        } else {
                            calls.push(ActionCall::new("shapes.editor", json!({})));
                        }
                    }
                }
                // The notes layer on: New note, marked while placing one (a
                // click again gives up).
                if self.notes.added && self.notes.enabled {
                    group(ui);
                    let placing = self.map.placing_note;
                    let b = egui::Button::new(RichText::new(icons::icon("message-square-plus")).size(theme::size::ICON + 1.0)).selected(placing).min_size(Vec2::new(28.0, 28.0));
                    if ui.add(b).on_hover_text(key_tip(tr("New note"), "app.new_note")).clicked() {
                        if placing {
                            self.map.placing_note = false;
                        } else {
                            app_cmds.push("app.new_note");
                        }
                    }
                }
                // The command bar sits in the middle of the window, whatever
                // is on either side (it moves right only if they'd overlap).
                let bar_w = 340.0_f32.min(ui.available_width() - 80.0).max(160.0);
                let row = ui.max_rect();
                let left = (row.center().x - bar_w / 2.0).max(ui.cursor().left() + theme::space::M);
                ui.add_space(left - ui.cursor().left());
                let search = ui.add(
                    egui::Button::new(RichText::new(icons::with("search", &trf("Search actions, presets, tags…   {keys}", &[("keys", &keymap::shown("ui.palette", "Cmd+K"))]))).weak())
                        .min_size(Vec2::new(bar_w, 28.0)),
                );
                if search.clicked() {
                    self.palette.toggle();
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    // Layout toggles: a window drawn with its side panel, the
                    // panel's part lit while it shows.
                    let toggle = |ui: &mut egui::Ui, left: bool, tip: &str, on: bool| {
                        let r = ui.add(egui::Button::new("").min_size(Vec2::new(28.0, 28.0))).on_hover_text(tip);
                        let ink = ui.visuals().widgets.style(&r).fg_stroke.color;
                        let frame = egui::Rect::from_center_size(r.rect.center(), Vec2::new(16.0, 14.0));
                        let split = if left { frame.left() + 5.5 } else { frame.right() - 5.5 };
                        let p = ui.painter();
                        if on {
                            let part = if left { egui::Rect::from_x_y_ranges(frame.left()..=split, frame.y_range()) } else { egui::Rect::from_x_y_ranges(split..=frame.right(), frame.y_range()) };
                            let radius = if left { egui::CornerRadius { nw: 3, sw: 3, ne: 0, se: 0 } } else { egui::CornerRadius { nw: 0, sw: 0, ne: 3, se: 3 } };
                            p.rect_filled(part, radius, ui.visuals().selection.bg_fill);
                        }
                        p.rect_stroke(frame, 3.0, egui::Stroke::new(1.5, ink), egui::StrokeKind::Middle);
                        p.line_segment([egui::pos2(split, frame.top()), egui::pos2(split, frame.bottom())], egui::Stroke::new(1.5, ink));
                        r.clicked()
                    };
                    if toggle(ui, false, &key_tip(tr("Right Panel"), "ui.toggle_right"), self.show_right) {
                        app_cmds.push("ui.toggle_right");
                    }
                    if toggle(ui, true, &key_tip(tr("Left Panel"), "ui.toggle_left"), self.show_left) {
                        app_cmds.push("ui.toggle_left");
                    }
                    let hint = if self.map.placing_note {
                        tr("New note · click where it should go · Esc cancels")
                    } else if self.map.rect_mode.is_some() {
                        &trf("Buildings · click a corner, the next corner, then the width · {back} undoes a corner · Esc leaves", &[("back", &icons::shortcut("Backspace"))])
                    } else if self.map.pending_area.is_some() {
                        tr("Adjust the area by its handles · Enter downloads · Esc cancels")
                    } else if self.map.picking_area {
                        tr("Drag a rectangle to download it · Esc cancels")
                    } else if self.map.is_drawing() {
                        &trf("Drawing · click adds a node · {shift} angle in 15° steps · type a length in m · F follows the way · Enter/Esc finishes · {back} takes back", &[("shift", &icons::shortcut("Shift")), ("back", &icons::shortcut("Backspace"))])
                    } else {
                        // Nothing going on: the properties panel says how to
                        // start, not the bar.
                        ""
                    };
                    if !hint.is_empty() {
                        ui.add(egui::Label::new(RichText::new(hint).weak()).truncate()).on_hover_text(hint);
                    }
                });
            });
        });
        if let Some(id) = menu_click {
            self.dispatch(&id);
        }

        // ---------------- status bar
        // Below the top bar: what a maximized window fills (above the status bar).
        self.room_top = top_panel.response.rect.bottom();
        let status_panel = egui::Panel::bottom("status").frame(theme::panel_frame(ui.style()).inner_margin(egui::Margin::symmetric(theme::MARGIN as i8, theme::space::XS as i8))).show(ui, |ui| {
            ui.horizontal(|ui| {
                // On the left, what the pointer is on: its name (a building
                // part's building's), as in the 3D view.
                if let (Some(_), Some(hit), Some(l)) = (self.map.hover_ll, self.map.hover, self.editor.layer()) {
                    let p = hit.prim();
                    if l.ds.is_live(p) {
                        ui.label(RichText::new(view3d::pointed_name(&l.ds, p)).color(ui.visuals().strong_text_color()));
                    }
                }
                // The rest on the right, laid right to left (the last first).
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let age = self.status.1.elapsed().as_secs_f32();
                    let color = if age < 4.0 { ui.visuals().strong_text_color() } else { ui.visuals().weak_text_color() };
                    if !self.status.0.is_empty() {
                        ui.label(RichText::new(&self.status.0).color(color));
                        ui.separator();
                    }
                    // AI agents connected, each with a way to cut it off.
                    let mut cut = None;
                    for (conn, client) in self.agents.as_ref().map(agent::Agents::connected).unwrap_or_default() {
                        if ui.small_button(tr("Disconnect")).on_hover_text(tr("Stop this AI agent: its edits stay, and can be undone")).clicked() {
                            cut = Some(conn);
                        }
                        ui.label(RichText::new(icons::with("bot", &trf("{client} connected", &[("client", &client)]))).color(ui.visuals().strong_text_color()));
                        ui.separator();
                    }
                    if let (Some(conn), Some(a)) = (cut, self.agents.as_mut()) {
                        a.disconnect(conn);
                    }
                    if self.map.preparing > 0 {
                        ui.label(i18n::trn("Preparing map… {n} chunk", "Preparing map… {n} chunks", self.map.preparing));
                        ui.separator();
                    }
                    let sel = self.editor.selection().len();
                    if sel > 0 {
                        ui.label(i18n::trn("{n} selected", "{n} selected", sel));
                        ui.separator();
                    }
                    // Counted again as the data changes, at most every quarter
                    // second (a whole scan of the layer).
                    let layer = self.editor.layer();
                    let (&(n, w, r), wait) = self.counts.get(layer.map(|l| (l.uid, l.ds.generation())), Instant::now(), throttle::EVERY, || layer.map_or((0, 0, 0), |l| l.ds.live_counts()));
                    if let Some(wait) = wait {
                        ui.ctx().request_repaint_after(wait);
                    }
                    ui.label(format!("{} · {} · {}", trn("{n} node", "{n} nodes", n), trn("{n} way", "{n} ways", w), trn("{n} relation", "{n} relations", r)));
                    // Scale and frame time are for development (the map has its
                    // scale bar): only with MAPACHE_TIMING.
                    if self.timing {
                        ui.separator();
                        ui.monospace(format!("{:.1} ms", self.map.frame_ms));
                        ui.separator();
                        ui.monospace(format!("{:.2} m/pt", self.map.scale));
                    }
                    if let Some(ll) = self.map.hover_ll {
                        ui.separator();
                        ui.monospace(format!("{:.6}, {:.6}", ll.lat(), ll.lon()));
                    }
                });
            });
        });
        self.room_bottom = status_panel.response.rect.top();

        if self.review.open {
            if self.review.refresh(&self.editor) {
                self.map.change_overlay = Some(self.review.changes.clone());
            }
        }

        // The analysis grid follows edits, panel shown or not.
        let analysis_on = self.editor.modules().any(|(m, on)| m.id == "analysis" && on);
        if analysis_on {
            crate::analysis_ui::follow(&mut self.outliner.analysis, &self.editor);
        }
        self.map.grid = if analysis_on { self.outliner.analysis.grid.clone() } else { None };
        self.map.gaps = if analysis_on { self.outliner.analysis.gap_marks.clone() } else { None };

        // ---------------- side panels
        if self.show_left {
            egui::Panel::left("left").frame(theme::panel_frame(ui.style())).default_size(260.0).min_size(220.0).show(ui, |ui| {
                self.outliner.show_bounds = self.map.show_bounds;
                self.outliner.show_direction = self.map.show_direction;
                self.outliner.show_oneway = self.map.show_oneway;
                self.outliner.highlight_new = !self.settings.hide_new_highlight;
                self.outliner.color_sidewalks = self.map.color_sidewalks;
                self.map.rating = self.outliner.rating.clone();
                self.outliner.show_lanes = self.map.show_lanes;
                self.outliner.show_zebras = self.map.show_zebras;
                let me = self.account().map(|a| a.user.clone());
                let overlays = outliner::Overlays { photos: &mut self.photos, notes: &mut self.notes, scale: self.map.scale, notes_server: tr(&self.settings.server().name).to_string(), me };
                self.outliner.view = self.map.view_bbox();
                let (c, cmds) = self.outliner.ui(ui, &self.editor, &mut self.imagery, overlays);
                // The accessibility layer chosen in the View tab: kept for next time.
                let layer = self.outliner.rating.as_ref().map(|(a, b)| format!("{a}:{b}"));
                if layer != self.settings.accessibility_layer {
                    self.settings.accessibility_layer = layer;
                    self.save_settings();
                }
                calls.extend(c);
                app_cmds.extend(cmds);
                if std::mem::take(&mut self.outliner.poi_changed) {
                    self.settings.poi_icons_off = !self.outliner.poi_on;
                    self.settings.poi_hidden_groups = self.outliner.poi_hidden.clone();
                    self.apply_poi_settings();
                    self.save_settings();
                }
                if let Some(b) = self.outliner.zoom_to.take() {
                    self.map.zoom_to(b);
                }
            });
        }
        // Module marks show while their panel does.
        self.map.marks.clear();
        self.map.highlight.clear();
        self.map.click_action = None;
        if self.show_right {
            egui::Panel::right("props").frame(theme::panel_frame(ui.style())).default_size(340.0).min_size(310.0).show(ui, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    // Street photos along a selected street (sidewalks module).
                    self.props.photo_layers = !self.photos.layers.is_empty();
                    self.props.photos_near = self.photos_along_selection();
                    self.props.drag_pans = self.map.drag_pans;
                    calls.extend(self.props.ui(ui, &self.editor));
                    // Test hook: preview this tool call (JSON {action, params}).
                    if let Some(c) = std::env::var("MAPACHE_PREVIEW").ok().and_then(|s| serde_json::from_str::<ActionCall>(&s).ok()) {
                        self.props.preview_call = Some(c);
                    }
                    if let Some(i) = self.props.open_photo.take() {
                        self.photos.open = Some(i);
                    }
                    if let Some((k, v)) = self.props.wiki_request.take() {
                        self.wiki.show(ui.ctx(), &k, v.as_deref());
                    }
                    self.map.marks = self.props.marks();
                    self.map.highlight = self.props.hover.clone();
                    self.map.click_action = self.props.click.clone();
                    if let Some(prims) = self.props.focus.take() {
                        let b = self.editor.layer().map(|l| l.ds.bbox_of(&prims)).unwrap_or(mapache_core::BBox::EMPTY);
                        self.map.show(b);
                    }
                    if std::mem::take(&mut self.props.prefs_changed) {
                        self.settings.favorite_presets = self.props.favorites.clone();
                        self.settings.recent_presets = self.props.recent.clone();
                        self.save_settings();
                    }
                    if std::mem::take(&mut self.props.wants_history) {
                        app_cmds.push("app.history");
                    }
                    if std::mem::take(&mut self.props.wants_isolate) {
                        app_cmds.push("view.isolate");
                    }
                });
            });
        }

        // ---------------- review & upload: a dialog over the map (not
        // modal: picking a change still frames it on the map)
        if self.review.open {
            let mut open = true;
            let mut zoom_to: Option<BBox> = None;
            let screen = ctx.content_rect();
            let center = screen.center();
            // Tall enough for the upload buttons without scrolling.
            let size = [900.0f32.min(screen.width() - 40.0), 760.0f32.min(screen.height() - 60.0)];
            egui::Window::new(icons::with("cloud-upload", tr("Review changes")))
                .id(egui::Id::unique("review_window"))
                .open(&mut open)
                .default_size(size)
                .default_pos(center)
                .pivot(egui::Align2::CENTER_CENTER)
                .collapsible(false)
                .show(&ctx, |ui| {
                let server = self.settings.server();
                let user = self.upload_account().map(|a| a.user);
                let names: Vec<String> = self.accounts.iter().filter(|a| a.server == server.web).map(|a| a.user.clone()).collect();
                let default = mapache_editor::default_index(&self.accounts, &server.web);
                let acc = review::AccountView {
                    server: &server.name,
                    web: &server.web,
                    live: server.is_live(),
                    ogf: server.is_ogf(),
                    user: user.as_deref(),
                    accounts: names.iter().map(String::as_str).collect(),
                    default,
                    can_sign_in: mapache_io::osm_auth::client_id(&server).is_some(),
                    busy: self.loading.is_some(),
                    blocker: self.editor.layer().and_then(|l| l.upload_blocker(&server)).map(|b| i18n::tr_msg(&b)),
                    open_changesets: self.changesets.open_ones(),
                };
                // The mapper's open changesets, to upload into one.
                if let Some(u) = &user {
                    self.changesets.ensure(&self.editor, &ctx, &server, u);
                }
                let outs = self.review.ui(ui, &self.editor, &acc);
                for o in outs {
                    match o {
                        review::Out::Call(c) => calls.push(c),
                        review::Out::App(id) => app_cmds.push(id),
                        review::Out::Zoom(b) => zoom_to = Some(b),
                        review::Out::SignOut(user) => {
                            if let Some(a) = self.account_named(&server.web, &user) {
                                self.sign_out(&a);
                            }
                        }
                        review::Out::Hover(p) => self.outliner.change_hover = Some(p),
                        review::Out::UndoAgent(n) => calls.extend((0..n).map(|_| ActionCall::new("edit.undo", json!({})))),
                    }
                }
                });
            if !open {
                app_cmds.push("app.review_close");
            }
            if let Some(b) = zoom_to {
                self.frame(b);
            }
        }

        // ---------------- map
        let format = frame.wgpu_render_state().map(|rs| rs.target_format);
        let preview = self.preview.as_ref().and_then(|(_, r)| r.as_ref().ok()).cloned();
        // A changed object under the pointer in the changes' lists: how
        // it was, and what changed.
        let hovered = self.outliner.change_hover.take().or_else(|| self.debug.change_hover.as_deref().and_then(|id| self.editor.resolve(id).ok()));
        self.map.before_after = hovered.and_then(|p| self.editor.layer().and_then(|l| before_after(l, p)));
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| {
            // A relation under the pointer in the layers panel.
            if self.map.highlight.is_empty() && self.show_left {
                self.map.highlight = self.outliner.hover.clone();
            }
            // The palette, drawn later, owns the arrow keys while open.
            self.map.keys_elsewhere = self.palette.open;
            calls.extend(self.map.ui(ui, &mut self.editor, format, preview.as_ref(), &mut self.imagery));
            // A module's mode for a single placement ends with its click.
            if std::mem::take(&mut self.map.click_used) && self.props.click_once {
                self.props.stop_map_mode();
            }
        });
        if self.show_world && self.map.rect.width() > 1.0 {
            self.show_world = false;
            if self.zoom_target.is_none() {
                self.map.show_world();
            }
        }
        if let Some(b) = self.zoom_target.take() {
            self.map.zoom_to(b);
        }
        if std::mem::take(&mut self.zoom_pending) {
            app_cmds.push("view.zoom_data");
        }

        // ---------------- contextual tools (a column at the map's top left)
        // Floating bars sit in the background order: over the map, under
        // any dialog.
        let groups = self.tool_groups();
        self.tool_bar_rect = None;
        self.tool_rects.clear();
        // A tool of the column under the pointer: its own tooltip says why
        // it can't apply here, so the separate one stays away.
        let mut column_hover = false;
        if !groups.is_empty() && !self.map.is_drawing() {
            let pos = self.map_top_left();
            let shown = egui::Area::new(egui::Id::unique("context_bar")).fixed_pos(pos).pivot(egui::Align2::LEFT_TOP).order(egui::Order::Background).show(&ctx, |ui| {
                theme::bar_frame(ui.style()).show(ui, |ui| {
                    ui.vertical(|ui| {
                        // Icons only; the name, shortcut and what it does
                        // on hover; a line between groups.
                        for (g, group) in groups.iter().enumerate() {
                        if g > 0 {
                            // As the top bar's lines between groups.
                            let (r, _) = ui.allocate_exact_size(Vec2::new(32.0, theme::space::L), egui::Sense::hover());
                            let color = ui.visuals().weak_text_color().gamma_multiply(0.6);
                            ui.painter().line_segment([egui::pos2(r.left() + 4.0, r.center().y), egui::pos2(r.right() - 4.0, r.center().y)], egui::Stroke::new(1.0, color));
                        }
                        for (id, name, key, icon) in group {
                            let what = self.editor.tool(id).map(|t| t.info().description).unwrap_or("");
                            // Why it can't apply (found by previewing it).
                            let why = match &self.preview {
                                Some(((k, _, _), Err(e))) if self.hovered_tool.as_deref() == Some(id.as_str()) && k.split('|').next() == Some(id.as_str()) => Some(i18n::tr_msg(e)),
                                _ => None,
                            };
                            let b = egui::Button::new(RichText::new(icons::icon(icon)).size(theme::size::ICON + 3.0)).min_size(Vec2::new(32.0, 32.0));
                            let r = ui.add(b).on_hover_ui(|ui| {
                                ui.set_max_width(260.0);
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(tr(name)).strong());
                                    if let Some(k) = key {
                                        ui.label(RichText::new(icons::shortcut(k)).weak());
                                    }
                                });
                                if !what.is_empty() {
                                    // Keys in it as each system writes them.
                                    ui.label(i18n::tr_msg(what));
                                }
                                if let Some(why) = &why {
                                    crate::theme::problem(ui, why);
                                }
                            });
                            self.tool_rects.push((id.clone(), r.rect));
                            if r.hovered() {
                                hovered_tool = Some(id.clone());
                                column_hover = true;
                            }
                            if r.clicked() {
                                calls.push(ActionCall::new(format!("tool.{id}"), Value::Null));
                            }
                        }
                        }
                    });
                });
            });
            self.tool_bar_rect = Some(shown.response.rect);
        }
        self.map.covered = self.tool_bar_rect.into_iter().collect();

        // ---------------- pending download area
        let mut download_now = false;
        if let Some(b) = self.map.pending_bbox() {
            let size = mapache_core::measure::format_box(&b);
            let deg2 = mapache_io::api::bbox_area(&b);
            let from = self.download_server(&Value::Null);
            let has_overpass = from.overpass().is_some();
            let warn = if deg2 <= mapache_io::api::MAX_AREA {
                None
            } else if !has_overpass {
                Some("Too large for the development server: it has no Overpass, and its API takes at most 0.25 square degrees")
            } else if deg2 <= 1.0 {
                None
            } else {
                Some("Very large area: the download may take minutes or time out")
            };
            let pos = egui::pos2(self.map.rect.center().x, self.map.bottom_bars);
            egui::Area::new(egui::Id::unique("pending_area_bar")).fixed_pos(pos).pivot(egui::Align2::CENTER_BOTTOM).order(egui::Order::Background).show(&ctx, |ui| {
                theme::bar_frame(ui.style()).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(icons::with("square-dashed", &size));
                        // Source server: data from openstreetmap.org can be
                        // looked at and edited here, but only uploaded there.
                        let configured = self.settings.server();
                        let label = |s: &mapache_io::osm_auth::Server| if s.is_live() { "OpenStreetMap" } else if s.is_ogf() { "OpenGeofiction" } else { tr("Development server") };
                        egui::ComboBox::from_id_salt("download_from").selected_text(icons::with(icons::server_icon(&from), label(&from))).show_ui(ui, |ui| {
                            for (key, s) in [("dev", mapache_io::osm_auth::Server::dev()), ("live", mapache_io::osm_auth::Server::live()), ("ogf", mapache_io::osm_auth::Server::ogf())] {
                                if ui.selectable_label(from.web == s.web, label(&s)).clicked() {
                                    self.download_from = Some(key);
                                }
                            }
                        }).response.on_hover_text(trf("Where the data comes from. Uploads go to the {server}; data from elsewhere can be edited but not uploaded there.", &[("server", &tr(&configured.name))]));
                        if let Some(w) = warn {
                            ui.label(RichText::new(icons::with("triangle-alert", w)).color(theme::warning(ui)));
                        }
                        let mut whole = self.settings.download_whole_relations;
                        if ui
                            .checkbox(&mut whole, tr("Whole relations"))
                            .on_hover_text(tr("Also download the members the relations in the area lack (routes, multipolygons…; a route master's routes whole). Boundaries stay as they are: one can span a country."))
                            .changed()
                        {
                            self.settings.download_whole_relations = whole;
                            self.save_settings();
                        }
                        ui.separator();
                        let can = has_overpass || deg2 <= mapache_io::api::MAX_AREA;
                        if ui.add_enabled(can, egui::Button::new(icons::with("cloud-download", tr("Download")))).on_hover_text(tr("Enter")).clicked() {
                            download_now = true;
                        }
                        if ui.button(tr("Cancel")).on_hover_text(tr("Esc")).clicked() {
                            self.map.pending_area = None;
                        }
                    });
                });
            });
        }
        if download_now {
            self.download_pending_area();
        }

        // ---------------- showing only some objects: say which, offer all
        if !self.editor.view.filters.only.is_empty() {
            let only = &self.editor.view.filters.only;
            let name = match only.as_slice() {
                [id] => self
                    .editor
                    .layer()
                    .and_then(|l| l.ds.find(*id).map(|p| l.ds.label(p)))
                    .unwrap_or_else(|| id.to_string()),
                ids => trn("{n} object", "{n} objects", ids.len()),
            };
            let pos = egui::pos2(self.map.rect.center().x, self.map.rect.top() + 12.0);
            egui::Area::new(egui::Id::unique("only_bar")).fixed_pos(pos).pivot(egui::Align2::CENTER_TOP).order(egui::Order::Background).show(&ctx, |ui| {
                theme::bar_frame(ui.style()).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(icons::with("focus", &trf("Only {name}", &[("name", &name)])));
                        if ui.button(tr("Show all")).clicked() {
                            calls.push(ActionCall::new("filter.only", json!({})));
                        }
                    });
                });
            });
        }

        // ---------------- reference feature bar
        if groups.is_empty() && !self.map.is_drawing() && self.map.pending_area.is_none() {
            if let Some(f) = self.editor.selected_feature() {
                let label = Some(f.label()).filter(|l| !l.is_empty()).unwrap_or_else(|| tr("Selected feature").into());
                let is_area = f.is_area();
                let has_lines = !f.lines().is_empty();
                let pos = egui::pos2(self.map.rect.center().x, self.map.bottom_bars);
                egui::Area::new(egui::Id::unique("reference_bar")).fixed_pos(pos).pivot(egui::Align2::CENTER_BOTTOM).order(egui::Order::Background).show(&ctx, |ui| {
                    theme::bar_frame(ui.style()).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(icons::with("map", &label));
                            ui.separator();
                            if is_area && ui.button(icons::with("cloud-download", tr("Download OSM data inside"))).clicked() {
                                app_cmds.push("app.download_selected_polygon");
                            }
                            if has_lines {
                                let along = ui.button(icons::with("route", tr("Download along"))).on_hover_text(tr("Everything within this distance of the line (on each side)"));
                                if along.clicked() {
                                    app_cmds.push("app.download_along_selected");
                                }
                                egui::ComboBox::from_id_salt("along_width").width(72.0).selected_text(format!("{} m", self.along_width)).show_ui(ui, |ui| {
                                    for w in [25.0, 50.0, 100.0, 250.0, 500.0, 1000.0] {
                                        ui.selectable_value(&mut self.along_width, w, format!("{w} m"));
                                    }
                                });
                            }
                            if ui.button(icons::with("square-dashed", tr("Rectangle"))).on_hover_text(tr("Ignore the polygon and drag a rectangle to download")).clicked() {
                                calls.push(ActionCall::new("reference.clear", Value::Null));
                                app_cmds.push("app.download_area");
                            }
                            ui.separator();
                            if ui.button(icons::with("file-input", tr("Convert to data"))).on_hover_text(tr("Copy it into the data layer as new ways or points (simplified), to tag and upload; only from sources whose license allows it in OSM")).clicked() {
                                calls.push(ActionCall::new("reference.to_data", json!({})));
                            }
                            ui.separator();
                            if ui.button(icons::icon("scan")).on_hover_text(tr("Zoom to it")).clicked() {
                                app_cmds.push("view.zoom_reference");
                            }
                            if ui.button(icons::icon("x")).on_hover_text(tr("Deselect")).clicked() {
                                calls.push(ActionCall::new("reference.clear", Value::Null));
                            }
                        });
                    });
                });
            }
        }

        // ---------------- radial menu
        // MAPACHE_RADIAL: opened once something is selected (a file opens
        // in the background, after the start's actions).
        if self.debug.radial.is_some() && !self.editor.selection().is_empty() {
            self.map.radial_at = self.debug.radial.take();
        }
        if let Some(center) = self.map.radial_at {
            // Around the circle in the column's order and groups, without
            // Create relation and Delete (the column has them); an empty
            // place with a tick between groups.
            let groups = self.tool_groups();
            let mut slots: Vec<Option<&ToolEntry>> = Vec::new();
            for g in &groups {
                let tools: Vec<_> = g.iter().filter(|t| !matches!(t.0.as_str(), "create_relation" | "delete")).collect();
                if tools.is_empty() {
                    continue;
                }
                if !slots.is_empty() {
                    slots.push(None);
                }
                slots.extend(tools.into_iter().map(Some));
            }
            // The last group and the first meet at the top: a gap there too.
            if slots.contains(&None) {
                slots.push(None);
            }
            if slots.is_empty() {
                // Opened on something not selected yet: the selection runs
                // at the frame's end, the menu shows on the next one.
                if calls.is_empty() {
                    self.map.radial_at = None;
                }
            } else {
                let n = slots.len() as f32;
                // Round icon buttons on the ring, apart by a little more
                // than their size: the ring grows with how many there are.
                const D: f32 = 40.0;
                let radius = (n * (D + 10.0) / std::f32::consts::TAU).max(72.0);
                // Keep the circle and its buttons inside the map, clear of
                // the panels: near an edge the menu moves inward.
                let room = self.map.rect.shrink(radius + D / 2.0 + theme::space::M);
                let center = if room.is_positive() { room.clamp(center) } else { self.map.rect.center() };
                let bg = ctx.layer_painter(egui::LayerId::new(egui::Order::Middle, egui::Id::unique("radial_bg")));
                // The circle plain to see over any map (the map inside left
                // as it is): a clear ring.
                bg.circle_stroke(center, radius, egui::Stroke::new(2.0, Color32::from_white_alpha(140)));
                let mut close = false;
                let mut pointed: Option<&ToolEntry> = None;
                for (k, slot) in slots.iter().enumerate() {
                    let a = -std::f32::consts::FRAC_PI_2 + std::f32::consts::TAU * k as f32 / n;
                    let dir = Vec2::new(a.cos(), a.sin());
                    let p = center + dir * radius;
                    let Some(tool) = slot else {
                        bg.line_segment([p - dir * 6.0, p + dir * 6.0], egui::Stroke::new(2.0, Color32::from_white_alpha(140)));
                        continue;
                    };
                    let (id, _, _, icon) = tool;
                    egui::Area::new(egui::Id::unique(("radial", k))).fixed_pos(p).pivot(egui::Align2::CENTER_CENTER).order(egui::Order::Foreground).fade_in(false).show(&ctx, |ui| {
                        // A shadow under each, to stand apart from the map.
                        let shadow = egui::epaint::Shadow { offset: [0, 2], blur: 10, spread: 0, color: Color32::from_black_alpha(150) };
                        // Drawn by hand: a button's padding and the icon
                        // font's line height would set the icon off its
                        // circle's middle.
                        let (rect, r) = ui.allocate_exact_size(Vec2::splat(D), egui::Sense::click());
                        let look = ui.style().interact(&r);
                        let painter = ui.painter();
                        painter.add(shadow.as_shape(rect, egui::CornerRadius::same((D / 2.0) as u8)));
                        painter.circle(rect.center(), D / 2.0, look.bg_fill, look.bg_stroke);
                        painter.text(rect.center(), egui::Align2::CENTER_CENTER, icons::icon(icon), egui::FontId::proportional(theme::size::ICON + 3.0), look.fg_stroke.color);
                        if r.hovered() || self.debug.hover_tool.as_deref() == Some(id.as_str()) {
                            hovered_tool = Some(id.clone());
                            pointed = Some(*tool);
                        }
                        if r.clicked() {
                            calls.push(ActionCall::new(format!("tool.{id}"), Value::Null));
                            close = true;
                        }
                    });
                }
                // The middle: the name (and key) of the tool pointed at,
                // else a dot where the menu was opened.
                match pointed {
                    Some((_, name, key, _)) => {
                        egui::Area::new(egui::Id::unique("radial_name")).fixed_pos(center).pivot(egui::Align2::CENTER_CENTER).order(egui::Order::Foreground).interactable(false).fade_in(false).show(&ctx, |ui| {
                            theme::bar_frame(ui.style()).show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(tr(name)).strong());
                                    if let Some(k) = key {
                                        ui.label(RichText::new(icons::shortcut(k)).weak());
                                    }
                                });
                            });
                        });
                    }
                    None => {
                        bg.circle_filled(center, 3.0, Color32::from_white_alpha(200));
                    }
                }
                if close {
                    self.map.radial_at = None;
                }
            }
        }

        // ---------------- loading card
        if let Some(l) = &self.loading {
            // Esc cancels too (not uploads: the server must answer those).
            let mut cancel = l.cancellable() && !ctx.egui_wants_keyboard_input() && ctx.input(|i| i.key_pressed(Key::Escape));
            let card = |ui: &mut egui::Ui, cancel: &mut bool| {
                    ui.set_width(360.0);
                    ui.label(theme::strong(l.name.clone(), theme::size::TITLE));
                    ui.add_space(theme::space::M);
                    match l.fraction() {
                        Some(f) => {
                            ui.add(egui::ProgressBar::new(f).show_percentage());
                        }
                        None => {
                            ui.add(egui::Spinner::new());
                        }
                    }
                    ui.add_space(theme::space::S);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(format!("{} · {:.0} s", l.stage(), l.started.elapsed().as_secs_f32())).weak());
                        if l.cancellable() {
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.button(tr("Cancel")).clicked() {
                                    *cancel = true;
                                }
                            });
                        }
                    });
                    // An Overpass instance silent for a while: another one.
                    if l.can_skip() {
                        ui.add_space(theme::space::S);
                        ui.horizontal(|ui| {
                            ui.label(theme::hint(tr("It may be busy.")));
                            if ui.small_button(icons::with("refresh-cw", tr("Try another instance"))).on_hover_text(tr("Ask the next Overpass instance (Settings → Account sets which first)")).clicked() {
                                l.progress.skip();
                            }
                        });
                    }
            };
            if l.is_upload() {
                // Modal: nothing may change while the server applies the upload.
                theme::modal(&ctx, "uploading", |ui| card(ui, &mut cancel));
            } else {
                egui::Area::new(egui::Id::unique("loading")).fixed_pos(self.map.rect.center()).pivot(egui::Align2::CENTER_CENTER).order(egui::Order::Foreground).show(&ctx, |ui| {
                    theme::card_frame(ui.style()).show(ui, |ui| card(ui, &mut cancel));
                });
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
            if cancel {
                // Let go right away: a request waiting on the server can't
                // be interrupted, so its thread finishes on its own and its
                // result is dropped (it would arrive on a closed channel).
                l.progress.cancel();
                let what = l.name.clone();
                self.loading = None;
                self.remote_after = None;
                self.set_status(trf("Cancelled: {what}", &[("what", &what)]));
                self.start_next_load();
            }
        }

        // ---------------- about (macOS uses the native panel)
        if self.show_about {
            egui::Window::new(tr("About Mapache")).id(egui::Id::unique("about_window")).collapsible(false).resizable(false).open(&mut self.show_about).show(&ctx, |ui| {
                ui.label(theme::strong(tr("Mapache"), 18.0));
                ui.label(trf("Version {v}", &[("v", &version_label())]));
                ui.label(tr("An accessible desktop OpenStreetMap editor, focused on data quality and ease of use."));
                ui.add_space(theme::space::M);
                ui.label(theme::hint(tr("Fonts: Inter, JetBrains Mono (SIL OFL 1.1). Icons: Lucide (ISC).")));
                if ui.button(tr("Third-party licenses")).clicked() {
                    self.licenses.open = true;
                }
            });
        }
        self.licenses.ui(&ctx);
        self.fetched();
        let account = self.upload_account();
        for o in self.traces.ui(&ctx, &self.editor, account.as_ref()) {
            match o {
                traces_ui::Out::Fetch(c) => self.run_fetched(c),
                traces_ui::Out::SignIn => {
                    if let Some(a) = account.as_ref() {
                        self.sign_in_for(a.server(), mapache_io::osm_auth::scopes_adding(&a.permissions, mapache_io::osm_auth::READ_GPX));
                    }
                }
            }
        }
        // Scripts: steps to save, a script to run.
        {
            let specs = if self.script_save.open || self.script_run.is_open() { self.editor.actions() } else { Vec::new() };
            let label = |id: &str| specs.iter().find(|s| s.id == id).map(|s| tr(&s.name).to_string()).unwrap_or_else(|| id.to_string());
            if let Some(calls) = self.script_save.ui(&ctx, self.editor.journal(), &label) {
                if let Some(p) = rfd::FileDialog::new().add_filter("JSON", &["json"]).set_file_name("steps.json").save_file() {
                    let s = serde_json::to_string_pretty(&calls).unwrap_or_default();
                    match mapache_io::atomic::write_bytes(&p, mapache_io::atomic::Keep::Durable, s.as_bytes()) {
                        Ok(()) => self.set_status(trf("Steps saved to {path} (run them with Automation → Run Macro…)", &[("path", &p.display())])),
                        Err(e) => self.warn(e),
                    }
                }
            }
            if let Some((name, calls)) = self.script_run.ui(&ctx, &label) {
                self.run_script(&name, calls);
                let said = self.status.0.clone();
                self.script_run.ran(said);
            }
        }
        let st = agents_ui::State {
            on: !self.settings.agents_off,
            files: self.settings.agents_files,
            network: self.settings.agents_network,
            ask: !self.settings.agents_no_ask,
            elsewhere: self.agents.is_none() && self.agents_elsewhere.is_some(),
            connected: self.agents.as_ref().map(agent::Agents::connected).unwrap_or_default(),
            trusted: self.settings.agents_trusted.clone(),
            activity: if self.agents_window.open {
                let specs = self.editor.actions();
                let label = |id: &str| match id {
                    // The app's own, not editor actions.
                    "app.view" => tr("Look at the view").to_string(),
                    "view.zoom_selection" => tr("Zoom to selection (frame selected)").to_string(),
                    _ => specs.iter().find(|s| s.id == id).map(|s| tr(&s.name).to_string()).unwrap_or_else(|| id.to_string()),
                };
                self.agents.as_ref().map(agent::Agents::activity).unwrap_or_default().into_iter().map(|a| agents_ui::ActivityRow { label: label(&a.action), at: a.at, client: a.client, error: a.error }).collect()
            } else {
                Vec::new()
            },
        };
        for o in self.agents_window.ui(&ctx, &st) {
            match o {
                agents_ui::Out::SetOn(on) => self.set_agents(&ctx, on),
                agents_ui::Out::SetAccess { files, network, ask } => {
                    self.settings.agents_files = files;
                    self.settings.agents_network = network;
                    self.settings.agents_no_ask = !ask;
                    let g = self.agent_grants();
                    if let Some(a) = self.agents.as_mut() {
                        a.preset = g;
                        a.choice = g;
                    }
                    self.save_settings();
                }
                agents_ui::Out::Untrust(c) => {
                    self.settings.agents_trusted.retain(|t| *t != c);
                    self.save_settings();
                }
                agents_ui::Out::Disconnect(conn) => {
                    if let Some(a) = self.agents.as_mut() {
                        a.disconnect(conn);
                    }
                }
            }
        }

        self.history_win.ui(&ctx, &self.editor.data_server());
        self.adjust_panel(&ctx);
        // Download with a query: in the drawn rectangle, else the view.
        let (area, from_rect) = match self.map.pending_bbox() {
            Some(b) => (b, true),
            None => (self.map.view_bbox(), false),
        };
        self.wiki.ui(&ctx);
        let installed: Vec<String> = self.settings.style_layers.iter().map(|l| l.id.clone()).collect();
        let busy = self.loading.is_some();
        if let Some(e) = self.style_catalog.ui(&ctx, &installed, busy) {
            let title = e.title(i18n::current()).to_string();
            self.queue_job(Job::InstallStyle(e.url.clone(), e.id(), title));
        }
        if let Some(c) = self.replace_win.ui(&ctx, &mut self.editor) {
            calls.push(c);
        }
        let query_server = self.editor.query_server();
        if let Some(run) = self.query_win.ui(&ctx, area, from_rect, &query_server) {
            if from_rect {
                self.map.pending_area = None;
            }
            self.run(ActionCall::new("osm.download_query", json!({ "bbox": area.swne(), "query": run.query, "new_layer": run.new_layer })));
        }
        // Street photos.
        self.photos.tick(&ctx, self.map.view_bbox(), self.map.scale);
        for done in std::mem::take(&mut self.photos.folders_done) {
            self.photo_folder_read(done);
        }
        // A source that failed (e.g. a bad Mapillary token) says so once.
        if let Some(e) = self.photos.error.take() {
            self.warn(trf("Street photos: {error}", &[("error", &e)]));
        }
        // Photos of visible layers only (hidden ones are dropped).
        self.map.photos = self.photos.photos.iter().map(|p| (p.at, p.azimuth, map::photo_color(p.source), self.photos.is_cached(p))).collect();
        if let Some(i) = self.map.photo_clicked.take() {
            self.photos.open = Some(i);
        }
        if std::env::var_os("MAPACHE_OPEN_PHOTO").is_some() && self.photos.open.is_none() && !self.photos.photos.is_empty() {
            self.photos.open = Some(0); // test hook
        }
        self.photos.viewer(&ctx);
        // OSM notes (on the configured server).
        let server = self.settings.server();
        self.notes.tick(&self.editor, &ctx, self.map.view_bbox(), self.map.scale);
        match self.notes.loaded.take() {
            Some(Ok(0)) => self.set_status(trf("No open or recently closed notes here on {server}", &[("server", &tr(&server.name))])),
            Some(Ok(n)) => self.set_status(i18n::trnf("{n} note in this area on {server}", "{n} notes in this area on {server}", n, &[("server", &tr(&server.name))])),
            Some(Err(e)) => self.warn(e),
            None => {}
        }
        if self.notes.enabled && self.map.scale > notes_ui::MAX_SCALE && self.status.1.elapsed().as_secs() > 4 {
            self.set_status(tr("Zoom in to see notes").into());
        }
        // Photo layers shown but not loading: say why (zoom, or no token).
        if self.status.1.elapsed().as_secs() > 4 {
            let shown: Vec<photos::Source> = self.photos.layers.iter().filter(|(_, on)| *on).map(|(s, _)| *s).collect();
            let no_token = shown.contains(&photos::Source::Mapillary) && self.photos.mapillary_token.trim().is_empty();
            if let Some(s) = shown.iter().find(|s| self.map.scale > s.max_scale() && !(no_token && **s == photos::Source::Mapillary)) {
                self.set_status(trf("Zoom in (under {scale} m/pt) to see {source} photos", &[("scale", &s.max_scale()), ("source", &s.name())]));
            } else if no_token {
                self.set_status(tr("⚠ Mapillary needs a client token: paste it in Settings → Map").into());
            }
        }
        self.map.notes = if self.notes.enabled { self.notes.notes.iter().map(|n| (n.at, n.open)).collect() } else { Vec::new() };
        self.map.note_lit = self.outliner.note_hover.and_then(|id| self.notes.notes.iter().position(|n| n.id == id));
        self.map.new_note_at = self.notes.new_at;
        if std::env::var_os("MAPACHE_OPEN_NOTE").is_some() && self.notes.open.is_none() {
            self.notes.open = self.notes.notes.first().map(|n| n.id); // test hook
        }
        if let Some(i) = self.map.note_clicked.take() {
            self.notes.open = self.notes.notes.get(i).map(|n| n.id);
        }
        if let Some(at) = self.map.note_placed.take() {
            self.notes.new_at = Some(at);
            self.set_status(tr("Write the note; Move pin to put it elsewhere").into());
        }
        // What the pointer is on in the panels lights up there too.
        let hover = self.map.highlight.clone();
        let room = egui::Rect::from_min_max(egui::pos2(ctx.content_rect().left(), self.room_top), egui::pos2(ctx.content_rect().right(), self.room_bottom));
        self.view3d.room = room;
        self.shapes_win.room = room;
        calls.extend(self.view3d.ui(&ctx, &self.editor, frame.wgpu_render_state(), &hover, LatLon::from_en(self.map.center), &mut self.imagery));
        // The precision shapes window, while its module is on.
        if !self.editor.modules().any(|(m, on)| on && m.id == "shapes") {
            self.shapes_win.open = false;
        }
        calls.extend(self.shapes_win.ui(&ctx, LatLon::from_en(self.map.center), &mut self.imagery));
        // Placed by a click on the map: the map waits for it, then places.
        if std::mem::take(&mut self.shapes_win.want_click) {
            self.map.placing_shape = true;
            self.set_status(tr("Click where the design's middle goes (Esc gives up)").into());
        }
        if let Some(at) = self.map.shape_placed.take() {
            calls.push(self.shapes_win.place_call(at));
        }
        // Put back: opened again from what is on the map now (the points
        // added have their nodes).
        if std::mem::take(&mut self.shapes_reopen) {
            let ids: Vec<String> = self.selected_ids();
            // In the axes it had: not turned to its longest side anew.
            let mut params = json!({ "ids": ids });
            if let Some((at, rotation)) = self.shapes_win.axes() {
                params["at"] = json!([at.lat(), at.lon()]);
                params["rotation"] = json!(rotation);
            }
            calls.push(ActionCall::new("shapes.edit", params));
        }
        // The 3D view's reach, as the user (or a script) left it, kept.
        let reach = if self.view3d.reach == view3d::REACH { 0 } else { self.view3d.reach };
        // Whether it shows in a window of its own, and where that window
        // was (kept once it closes or goes back, not while it moves).
        let moving = self.view3d.open && self.view3d.separate;
        let rect = if moving { self.settings.view3d_window_rect } else { self.view3d.window_rect };
        if reach != self.settings.view3d_reach || self.view3d.separate != self.settings.view3d_window || rect != self.settings.view3d_window_rect {
            self.settings.view3d_reach = reach;
            self.settings.view3d_window = self.view3d.separate;
            self.settings.view3d_window_rect = rect;
            self.save_settings();
        }
        let account = self.upload_account();
        // The changeset manager (the upload server's, the account uploads
        // go as).
        match self.changesets.ui(&self.editor, &ctx, &server, account.as_ref()) {
            Some(changesets_ui::Ask::SignInForComments) => {
                let notes = account.as_ref().is_some_and(|a| a.can("allow_write_notes"));
                self.sign_in_for(server.clone(), if notes { mapache_io::osm_auth::SCOPES_ALL } else { mapache_io::osm_auth::SCOPES_WITH_COMMENTS }.to_string());
            }
            Some(changesets_ui::Ask::Frame(b)) => self.zoom_target = Some(b),
            Some(changesets_ui::Ask::UploadInto(id)) => {
                self.review.upload_into = Some(id);
                self.run_app_command("app.review");
            }
            None => {}
        }
        let here: Vec<mapache_editor::Account> = self.accounts.iter().filter(|a| a.server == server.web).cloned().collect();
        match self.notes.window(&self.editor, &ctx, &server.web, &here) {
            Some(notes_ui::Ask::SignInForNotes) => {
                self.sign_in_for(server.clone(), mapache_io::osm_auth::SCOPES_WITH_NOTES.to_string());
            }
            Some(notes_ui::Ask::MovePin) => {
                self.map.placing_note = true;
                self.set_status(tr("Click on the map where the note should go · Esc keeps it where it is").into());
            }
            None => {}
        }

        // ---------------- imagery catalog
        let center = mapache_core::LatLon::from_en(self.map.center);
        self.imagery.browser_ui(&ctx, Some(center));
        self.imagery.address_ui(&ctx);
        self.imagery.view_center = LatLon::from_en(self.map.center);
        // Test hook: the offsets window of the first photo layer, once
        // there is one.
        if self.debug.offsets_pending {
            if let Some(i) = self.imagery.layers.iter().position(|l| l.source.category == "photo") {
                self.debug.offsets_pending = false;
                if let Some((lat, lon, _)) = self.debug.view {
                    self.imagery.view_center = LatLon::from_degrees(lat, lon);
                }
                self.imagery.ask_offsets(i, &ctx);
            }
        }
        self.imagery.offsets_ui(&ctx);
        if std::mem::take(&mut self.imagery.custom_changed) {
            self.settings.custom_imagery = self.imagery.custom.clone();
            self.save_settings();
        }
        if let Ok(id) = std::env::var("MAPACHE_IMAGERY_ID") {
            // Test hook: add a catalog source by id once the index is in.
            if !self.debug.imagery_added && !self.imagery.layers.iter().any(|l| l.source.id == id) {
                if let Some(Ok(list)) = self.imagery.catalog(&ctx) {
                    if let Some(s) = list.iter().find(|s| s.id == id).cloned() {
                        self.debug.imagery_added = true;
                        if let Err(e) = self.imagery.add_catalog(&s, &ctx) {
                            self.set_status(e);
                        }
                    }
                }
            }
        }

        // ---------------- settings
        if self.settings_win.open {
            let server = self.settings.server();
            let st = settings_ui::State {
                editor: &self.editor,
                my_rules: &self.settings.my_rules,
                icon_rules: &self.settings.icon_rules,
                style_layers: &self.settings.style_layers,
                style_stats: &self.style_stats,
                style_options: &self.style_options,
                main_style_options: &self.settings.style_options,
                light_ui: self.settings.ui_theme == "light",
                accent: theme::parse_hex(&self.settings.accent_color),
                link: theme::parse_hex(&self.settings.link_color),
                accounts: mapache_io::osm_auth::Server::known()
                    .into_iter()
                    .map(|s| settings_ui::ServerAccount {
                        key: s.key(),
                        real: s.is_real(),
                        users: self.accounts.iter().filter(|a| a.server == s.web).map(|a| a.user.clone()).collect(),
                        default: mapache_editor::default_index(&self.accounts, &s.web),
                        can_sign_in: mapache_io::osm_auth::client_id(&s).is_some(),
                        web: s.web,
                    })
                    .collect(),
                mapillary_token: &self.settings.mapillary_token,
                keymap_preset: &self.settings.keymap_preset,
                drag_pans: self.map.drag_pans,
                pad_pans: self.map.pad_pans,
                overpass: &self.settings.overpass,
                overpass_fallback: !self.settings.overpass_no_fallback,
                start_imagery: self.settings.start_imagery(),
                start_layer: !self.settings.start_layer_off,
                start_window: !self.settings.start_window_off,
                imagery_keys: &self.settings.imagery_keys,
                server_key: server.key(),
                remote_on: !self.settings.remote_control_off,
                tag_hints: !self.settings.tag_hints_off,
                remote_error: self.remote_error.as_deref(),
                road_widths: &self.settings.sidewalk_road_widths,
                driving_side: &self.settings.driving_side,
            };
            let outs = self.settings_win.ui(&ctx, &mut self.keys, &st);
            for o in outs {
                match o {
                    settings_ui::Out::Call(c) => calls.push(c),
                    settings_ui::Out::InstallOntology(params) => self.install_ontology(params),
                    settings_ui::Out::ExportOntology(id) => {
                        if let Some(path) = rfd::FileDialog::new().set_file_name(format!("{id}.ttl")).add_filter(tr("Turtle (.ttl)"), &["ttl"]).save_file() {
                            calls.push(ActionCall::new("ontology.export", json!({ "id": id, "path": path.to_string_lossy() })));
                        }
                    }
                    settings_ui::Out::App(id) => app_cmds.push(id),
                    settings_ui::Out::KeymapChanged => self.apply_keys(),
                    settings_ui::Out::SetDragPans(on) => {
                        self.map.drag_pans = on;
                        self.settings.empty_drag = if on { "pan".into() } else { String::new() };
                        self.save_settings();
                    }
                    settings_ui::Out::SetPadPans(on) => {
                        self.map.pad_pans = on;
                        self.settings.trackpad_scroll = if on { "pan".into() } else { String::new() };
                        self.save_settings();
                    }
                    settings_ui::Out::SetKeymapPreset(p) => {
                        self.settings.keymap_preset = p.to_string();
                        self.keys = keymap::Keymap::new(&self.editor, self.settings.keymap.clone(), p);
                        self.apply_keys();
                    }
                    settings_ui::Out::SetAccent(c) => {
                        self.settings.accent_color = c.map(theme::to_hex).unwrap_or_default();
                        theme::set_colors(&ctx, c, theme::parse_hex(&self.settings.link_color));
                        self.save_settings();
                    }
                    settings_ui::Out::SetLink(c) => {
                        self.settings.link_color = c.map(theme::to_hex).unwrap_or_default();
                        theme::set_colors(&ctx, None, c);
                        self.save_settings();
                    }
                    settings_ui::Out::LightUi(light) => {
                        self.settings.ui_theme = if light { "light".into() } else { "dark".into() };
                        theme::set_light(&ctx, light);
                        self.save_settings();
                    }
                    settings_ui::Out::SetServer(key) => {
                        self.settings.server = key;
                        self.editor.server = self.settings.server();
                        // Place search follows the map (OpenGeofiction's places are its own).
                        mapache_io::geocode::set_endpoint(self.editor.server.nominatim());
                        // That server's account, if signed in there before.
                        self.sync_account();
                        self.editor.download_server = self.settings.download_server();
                        // The download bar follows the setting again.
                        self.download_from = None;
                        self.save_settings();
                    }
                    settings_ui::Out::SetOverpass(url) => {
                        mapache_io::overpass::set_endpoint(&url);
                        self.settings.overpass = url;
                        self.save_settings();
                    }
                    settings_ui::Out::SetOverpassFallback(on) => {
                        mapache_io::overpass::set_fallback(on);
                        self.settings.overpass_no_fallback = !on;
                        self.save_settings();
                    }
                    settings_ui::Out::SetTagHints(on) => {
                        self.settings.tag_hints_off = !on;
                        self.props.hints.on = on;
                        self.save_settings();
                    }
                    settings_ui::Out::SetRemote(on) => {
                        self.settings.remote_control_off = !on;
                        // Not listening yet (the port was taken): try again.
                        if on && self.remote.is_none() {
                            match remote::Remote::start(ctx.clone()) {
                                Ok(r) => {
                                    self.remote = Some(r);
                                    self.remote_error = None;
                                }
                                Err(e) => self.remote_error = Some(e),
                            }
                        }
                        if let Some(r) = &self.remote {
                            r.set_enabled(on);
                        }
                        self.save_settings();
                    }
                    settings_ui::Out::SetCheck(id, on) => {
                        self.run(ActionCall::new("validator.set_enabled", json!({ "id": id, "enabled": on })));
                        self.settings.disabled_checks = mapache_validator::disabled();
                        self.after_rules_change();
                    }
                    settings_ui::Out::SetMyRules(rules) => {
                        self.settings.my_rules = rules;
                        match mapache_editor::config::write_my_rules(&self.settings.my_rules) {
                            Ok(bad) if !bad.is_empty() => self.warn(bad.join("; ")),
                            Ok(_) => {}
                            Err(e) => self.warn(e),
                        }
                        mapache_editor::config::load_rule_files();
                        self.after_rules_change();
                    }
                    settings_ui::Out::TestRule(rule) => {
                        let r = self.editor.run(&ActionCall::new("validator.test_rule", json!({ "rule": rule })));
                        self.settings_win.rule_test = Some(r.map(|v| {
                            let ids = v["ids"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
                            (v["count"].as_u64().unwrap_or(0) as usize, ids)
                        }));
                    }
                    settings_ui::Out::RulesFromUrl(url) => self.queue_job(Job::RulesUrl(url)),
                    settings_ui::Out::RemoveRuleFile(name) => {
                        if let Err(e) = mapache_editor::config::remove_rule_file(&name) {
                            self.warn(e);
                        }
                        mapache_editor::config::load_rule_files();
                        self.after_rules_change();
                    }
                    settings_ui::Out::SaveCustomRules(text) => {
                        match mapache_editor::config::write_rule_file(mapache_editor::config::MY_MAPCSS, &text) {
                            Ok(()) => self.set_status(tr("Rules saved").into()),
                            Err(e) => self.warn(e),
                        }
                        mapache_editor::config::load_rule_files();
                        self.after_rules_change();
                    }
                    settings_ui::Out::SetStyleOptions(path, options) => {
                        if options.is_empty() {
                            self.settings.style_options.remove(&path);
                        } else {
                            self.settings.style_options.insert(path.clone(), options);
                        }
                        // Read it again with them.
                        self.styles.remove(&path);
                        self.restyle();
                        self.save_settings();
                    }
                    settings_ui::Out::SetStyleLayers(layers) => {
                        // Folders of removed layers go too.
                        for old in &self.settings.style_layers {
                            // Options changed: read it again with them.
                            if layers.iter().any(|l| l.id == old.id && l.options != old.options) {
                                self.styles.remove(&format!("layer:{}", old.id));
                            }
                            if !layers.iter().any(|l| l.id == old.id) {
                                if let Some(d) = mapache_editor::config::styles_dir() {
                                    let _ = std::fs::remove_dir_all(d.join(&old.id));
                                }
                                self.styles.remove(&format!("layer:{}", old.id));
                            }
                        }
                        self.settings.style_layers = layers;
                        self.restyle();
                        self.save_settings();
                    }
                    settings_ui::Out::SetIconRules(rules) => {
                        self.settings.icon_rules = rules;
                        self.apply_poi_settings();
                        self.save_settings();
                    }
                    settings_ui::Out::SetDrivingSide(side) => {
                        self.settings.driving_side = side;
                        self.editor.apply_settings(&self.settings);
                        self.props.refresh_inspectors();
                        self.settings_unsaved = true;
                    }
                    settings_ui::Out::SetRoadWidths(w) => {
                        self.settings.sidewalk_road_widths = w;
                        self.editor.apply_settings(&self.settings);
                        // Previews drawn with the old widths.
                        self.preview = None;
                        self.settings_unsaved = true;
                    }
                    settings_ui::Out::SetModule(id, on) => {
                        match self.editor.set_module_enabled(&id, on) {
                            Ok(()) => {
                                self.settings.disabled_modules.retain(|d| *d != id);
                                self.settings.enabled_modules.retain(|d| *d != id);
                                if on {
                                    self.settings.enabled_modules.push(id);
                                } else {
                                    self.settings.disabled_modules.push(id);
                                }
                                self.save_settings();
                                // Its tools come and go: menus, keys, palette.
                                self.keys = keymap::Keymap::new(&self.editor, self.settings.keymap.clone(), &self.settings.keymap_preset);
                                self.apply_keys();
                            }
                            Err(e) => self.set_status(e),
                        }
                    }
                    settings_ui::Out::SetLanguage(lang) => {
                        i18n::set(lang);
                        self.editor.set_language(lang);
                        self.settings.language = lang.to_string();
                        // Menus (also the macOS menu bar) are built with their texts.
                        self.apply_keys();
                        self.update_title();
                    }
                    settings_ui::Out::SetStartWindow(on) => {
                        self.settings.start_window_off = !on;
                        self.save_settings();
                    }
                    settings_ui::Out::SetStartLayer(on) => {
                        self.settings.start_layer_off = !on;
                        self.save_settings();
                    }
                    settings_ui::Out::SetStartImagery(id) => {
                        self.settings.start_imagery = Some(id.unwrap_or_default());
                        self.save_settings();
                    }
                    settings_ui::Out::SetImageryKey(provider, key) => {
                        if key.is_empty() {
                            self.settings.imagery_keys.remove(&provider);
                        } else {
                            self.settings.imagery_keys.insert(provider, key);
                        }
                        self.imagery.keys = self.settings.imagery_keys.clone();
                        self.save_settings();
                    }
                    settings_ui::Out::SetMapillaryToken(t) => {
                        self.settings.mapillary_token = t.clone();
                        self.photos.set_mapillary_token(t);
                        self.save_settings();
                    }
                    settings_ui::Out::SignIn(key) => {
                        if let Some(s) = mapache_io::osm_auth::Server::from_key(&key) {
                            self.sign_in(s);
                        }
                    }
                    settings_ui::Out::SignOut(key, user) => {
                        let web = mapache_io::osm_auth::Server::from_key(&key).map(|s| s.web).unwrap_or_default();
                        if let Some(a) = self.account_named(&web, &user) {
                            self.sign_out(&a);
                        }
                    }
                    settings_ui::Out::MakeDefault(key, user) => {
                        let web = mapache_io::osm_auth::Server::from_key(&key).map(|s| s.web).unwrap_or_default();
                        if let Some(a) = self.account_named(&web, &user) {
                            match mapache_editor::config::make_default_account(&a) {
                                Ok(()) => {
                                    self.accounts = mapache_editor::config::load_accounts();
                                    self.sync_account();
                                }
                                Err(e) => self.warn(e),
                            }
                        }
                    }
                }
            }
        }

        // ---------------- palette
        let (pick, palette_tool) = self.palette.ui(&ctx, &self.editor);
        if palette_tool.is_some() {
            hovered_tool = palette_tool;
        }
        let mut goto = false;
        match pick {
            Some(Pick::Action(c)) => {
                goto = c.action == "selection.set";
                calls.push(c);
            }
            Some(Pick::App(id)) => app_cmds.push(id),
            Some(Pick::GoTo(b)) => self.zoom_target = Some(b),
            None => {}
        }

        // Explain why a hovered tool cannot preview.
        if let (Some(_), Some((_, Err(e))), false) = (&hovered_tool, &self.preview, column_hover) {
            egui::Tooltip::always_open(ctx.clone(), egui::LayerId::background(), egui::Id::unique("preview_err"), egui::PopupAnchor::Pointer).show(|ui| {
                crate::theme::problem(ui, e);
            });
        }
        if self.debug.hover_tool.is_some() {
            hovered_tool = self.debug.hover_tool.clone();
        }
        if hovered_tool != self.hovered_tool {
            self.hovered_tool = hovered_tool;
            ctx.request_repaint();
        }

        // ---------------- run
        // After this frame was drawn: the next one shows what they did
        // (a selection, a tool's result, a menu closed) without waiting
        // for the pointer to move.
        if !calls.is_empty() || !app_cmds.is_empty() {
            ctx.request_repaint();
        }
        for c in calls {
            self.run(c);
        }
        for id in app_cmds {
            self.run_app_command(id);
        }
        if goto {
            self.zoom_to_selection();
        }
        self.handle_events();
        self.sync_look();
        self.sync_zoom();
        self.revalidate();
        let idle = self.data_changed_at.elapsed() > std::time::Duration::from_secs(3) && self.loading.is_none();
        if let Some(e) = self.autosave.tick(&self.editor, idle) {
            self.warn(e);
        }
        if self.editor.layers().iter().any(|l| l.is_dirty()) {
            // Wake up now and then so the autosave runs even when idle.
            ctx.request_repaint_after(std::time::Duration::from_secs(5));
        }
        // A preview asked for by the panels or the map this frame (or no
        // longer asked): drawn on the next one.
        let asked = self.props.preview_call.as_ref().or(self.map.click_preview.as_ref()).filter(|c| c.action.starts_with("tool.")).map(|c| format!("{}|{}", &c.action[5..], c.params));
        if asked != self.preview_asked {
            ctx.request_repaint();
        }
        self.had_focus = ctx.memory(|m| m.focused().is_some());
        self.start_window(&ctx);
        self.recovery_dialog(&ctx);
        self.quit_guard(&ctx);
        self.reset_guard(&ctx);
    }
}

impl App {
    /// Re-run the validator on the pending changes once edits pause, so
    /// the Issues tab follows the work without slowing down a drag.
    fn revalidate(&mut self) {
        if self.loading.is_some() || !self.editor.issues_stale() {
            return;
        }
        let quiet = std::time::Duration::from_millis(350);
        let since = self.data_changed_at.elapsed();
        if since < quiet {
            self.ctx.request_repaint_after(quiet - since);
            return;
        }
        let t = Instant::now();
        let n = self.editor.validate(mapache_validator::Scope::Changes).len();
        if std::env::var_os("MAPACHE_TIMING").is_some() {
            eprintln!("validate: {n} issues in {:.1} ms", t.elapsed().as_secs_f64() * 1000.0);
        }
        // Wikidata items of edited objects, looked up for its checks (off
        // with the other outside lookups); validated again on the answer.
        if self.wikidata_facts.is_none()
            && !self.settings.tag_hints_off
            && let Some(l) = self.editor.layer()
        {
            let ids = mapache_editor::wikidata_facts::wanted(&l.ds);
            if !ids.is_empty() {
                let (tx, rx) = std::sync::mpsc::channel();
                let ctx = self.ctx.clone();
                std::thread::spawn(move || {
                    if let Err(e) = mapache_editor::wikidata_facts::fetch(&ids) {
                        eprintln!("{e}");
                    }
                    let _ = tx.send(());
                    ctx.request_repaint();
                });
                self.wikidata_facts = Some(rx);
            }
        }
    }

    fn poll_wikidata_facts(&mut self) {
        if self.wikidata_facts.as_ref().is_some_and(|rx| rx.try_recv().is_ok()) {
            self.wikidata_facts = None;
            self.editor.invalidate_issues();
        }
    }

    fn handle_events(&mut self) {
        let ctx = self.ctx.clone();
        // The ignore list changed (Issues panel, a script): keep it.
        if self.editor.ignored.len() != self.settings.ignored_issues.len() || !self.settings.ignored_issues.iter().all(|k| self.editor.ignored.contains(k)) {
            self.settings.ignored_issues = self.editor.ignored.iter().cloned().collect();
            self.save_settings();
        }
        for e in self.editor.take_events() {
            match e {
                Event::Message(m) => self.set_status(m),
                Event::Show(action, v) if action.starts_with("view3d.") => {
                    let here = self.view3d_place();
                    self.view3d.apply(&action, &v, here);
                }
                Event::Show(action, v) if action.starts_with("shapes.") => {
                    // From the map (shapes.edit): where it goes back.
                    let frame = v["at"].as_array().and_then(|a| Some((LatLon::checked(a.first()?.as_f64()?, a.get(1)?.as_f64()?)?, v["rotation"].as_f64()?)));
                    self.shapes_win.show_design(serde_json::from_value(v["design"].clone()).ok(), frame);
                }
                Event::Show(..) => {}
                Event::LayersChanged => {
                    self.map.cancel_drawing();
                    self.update_title();
                }
                Event::DataChanged => {
                    self.data_changed_at = Instant::now();
                    self.preview = None;
                    // What modules say may change without the data changing
                    // (an ontology pack turned on or off).
                    self.props.refresh_inspectors();
                    // New objects get their real ids when uploaded.
                    self.update_title();
                    ctx.request_repaint();
                }
                Event::SelectionChanged => {
                    self.preview = None;
                    self.update_title();
                }
            }
        }
    }
}

/// A tool run that the Adjust panel can redo with other parameters.
struct LastTool {
    id: String,
    params: Value,
    /// Selection it ran on (ids), restored before running again.
    selection: Vec<String>,
    /// Layer uid and history length right after it, to know it's still
    /// the last step.
    layer: u64,
    step: usize,
    /// Where its Adjust panel stands: set when it first shows, kept while
    /// the values change (the selection, and the tools beside it, do).
    at: Option<egui::Pos2>,
}



/// How `p` was before the first step still in the history that changed
/// its shape, and what changed: vertices added, removed and moved (a
/// node: where it was). None when its shape didn't change.
fn before_after(l: &mapache_editor::Layer, p: Prim) -> Option<map::BeforeAfter> {
    let (h, ds) = (&l.history, &l.ds);
    let was = |n: mapache_core::NodeIdx| h.original_coord(n).unwrap_or_else(|| ds.coord(n));
    let mut ba = map::BeforeAfter::default();
    match p {
        Prim::Node(n) => ba.moved.push((h.original_coord(n)?, ds.coord(n))),
        Prim::Way(w) => {
            let now = &ds.way(w).nodes;
            let then = h.original_nodes(w).unwrap_or(now);
            ba.before = then.iter().map(|&n| was(n)).collect();
            let mut seen = rustc_hash::FxHashSet::default();
            for &n in now {
                if !seen.insert(n) {
                    continue;
                }
                if !then.contains(&n) {
                    ba.added.push(ds.coord(n));
                } else if let Some(from) = h.original_coord(n).filter(|&c| c != ds.coord(n)) {
                    ba.moved.push((from, ds.coord(n)));
                }
            }
            let mut gone = rustc_hash::FxHashSet::default();
            for &n in then {
                if !now.contains(&n) && gone.insert(n) {
                    ba.removed.push(was(n));
                }
            }
            if ba.added.is_empty() && ba.removed.is_empty() && ba.moved.is_empty() {
                return None;
            }
        }
        Prim::Relation(_) => return None,
    }
    Some(ba)
}

#[cfg(test)]
mod before_after_tests {
    use super::*;

    fn editor() -> Editor {
        let data = r#"<osm version="0.6">
          <node id="1" version="1" lat="0" lon="0"/><node id="2" version="1" lat="0" lon="0.001"/>
          <node id="3" version="1" lat="0.001" lon="0.001"/><node id="4" version="1" lat="0.001" lon="0"/>
          <way id="10" version="1"><nd ref="1"/><nd ref="2"/><nd ref="3"/><nd ref="4"/><nd ref="1"/><tag k="building" v="yes"/></way>
        </osm>"#;
        let (ds, _) = mapache_io::osm_xml::read(data.as_bytes()).unwrap();
        let mut ed = Editor::new();
        ed.add_layer(mapache_editor::Layer::new("work", ds, None));
        ed
    }

    #[test]
    fn a_scaled_way_shows_where_its_nodes_were() {
        let mut ed = editor();
        let w = ed.resolve("w10").unwrap();
        assert!(before_after(ed.layer().unwrap(), w).is_none(), "unchanged: nothing to show");
        ed.run(&ActionCall::new("selection.set", json!({ "ids": ["w10"] }))).unwrap();
        ed.run(&ActionCall::new("tool.scale", json!({ "percent": 150 }))).unwrap();
        let ba = before_after(ed.layer().unwrap(), w).expect("scaled: its old shape");
        assert_eq!(ba.moved.len(), 4, "its four corners moved");
        assert!(ba.added.is_empty() && ba.removed.is_empty());
        assert_eq!(ba.before.len(), 5);
        assert!(ba.moved.iter().any(|&(from, _)| from == LatLon::from_degrees(0.0, 0.001)), "from where n2 was");
    }

    #[test]
    fn a_removed_vertex_shows_where_it_was() {
        let mut ed = editor();
        let w = ed.resolve("w10").unwrap();
        // A vertex taken out, one put in.
        ed.run(&ActionCall::new("selection.set", json!({ "ids": ["n4"] }))).unwrap();
        ed.run(&ActionCall::new("tool.delete", json!({}))).unwrap();
        let ba = before_after(ed.layer().unwrap(), w).expect("a vertex went");
        assert_eq!(ba.removed, vec![LatLon::from_degrees(0.001, 0.0)], "where n4 was");
        assert_eq!(ba.before.len(), 5, "the old line keeps it");
    }
}
