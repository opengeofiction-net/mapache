//! The editing session and the action registry.
//!
//! Everything a user can do is an action with a stable id and JSON
//! parameters. The UI, the CLI and (later) scripts and remote control call
//! the same `Editor::run`. Successful mutating calls are journaled, so a
//! session can be replayed or turned into a script.
//!
//! Where things are: actions, their specs and param types (`actions`,
//! `param_schema`), layers and the session (here), settings and config
//! (`config`), the review before upload (`review`), conflicts
//! (`conflict`), what agents may reach (`grants`, `Editor::run_with`) and
//! the `Module` interface (`module`: tools, checks, inspectors, a module's
//! own actions, 3D layers and meshes).

mod actions;
pub mod clipboard;
pub mod module;
pub mod config;
pub mod conflict;
pub mod download;
pub mod grants;
pub use mapache_core::query;
pub mod preset_packs;
pub mod replace;
pub mod review;
pub mod tasking;
pub mod upload;
pub mod wikidata_facts;

use std::path::PathBuf;

use mapache_core::{Command, DataSet, Edit, History, OsmId, Prim};
use mapache_presets::PresetIndex;
use mapache_tools::Tool;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use actions::{tag_wiki, ActionSpec, Detached, Param};
pub use mapache_tools::{bbox, bbox_param, bool_param, lat_lon_params, latlon, latlon_param, num_param, str_param, u64_param};
pub use grants::Grants;

/// One action invocation: what the journal stores and scripts send.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ActionCall {
    pub action: String,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub params: Value,
}

impl ActionCall {
    pub fn new(action: impl Into<String>, params: Value) -> Self {
        ActionCall { action: action.into(), params }
    }
}

/// One loaded data set (JOSM: `OsmDataLayer`).
pub struct Layer {
    /// Unique for the process; lets views tell layers apart across
    /// closes and reopens.
    pub uid: u64,
    pub name: String,
    pub path: Option<PathBuf>,
    pub ds: DataSet,
    pub history: History,
    /// Selected primitives, in the order they were selected.
    pub selection: Vec<Prim>,
    /// Drawn on the map (hidden layers keep their data).
    pub visible: bool,
    /// `history.len_done()` when last saved.
    saved_at: Option<usize>,
    /// The queries that brought data into it (`osm.download_query`: the
    /// text and its area), asked again by `osm.update_areas`. Not saved
    /// with the layer.
    pub queries: Vec<(String, mapache_core::BBox)>,
}

impl Layer {
    pub fn new(name: impl Into<String>, ds: DataSet, path: Option<PathBuf>) -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let saved = path.is_some();
        Layer {
            uid: NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            name: name.into(),
            path,
            ds,
            history: History::default(),
            selection: Vec::new(),
            visible: true,
            saved_at: saved.then_some(0),
            queries: Vec::new(),
        }
    }

    /// The server its objects came from (see `DataSet::server`).
    pub fn server(&self) -> Option<&str> {
        self.ds.server.as_deref()
    }

    /// Why this layer can't be uploaded to `target`, if it can't: its
    /// existing objects (positive ids) must come from that same server.
    pub fn upload_blocker(&self, target: &mapache_io::osm_auth::Server) -> Option<String> {
        // A part of an earlier upload may have gone through: until it is
        // checked, uploading again may create objects twice.
        if let Some(u) = config::unsure_uploads().into_iter().find(|u| u.server == target.web) {
            return Some(format!(
                "an earlier upload may have reached changeset {} on the {}, and it isn't known whether it did; check it first (Review → Check the changeset again), or new objects may be created twice",
                u.changeset, target.name
            ));
        }
        if self.ds.upload_never {
            return Some("this layer is marked never to be uploaded (reference data, such as a task's boundary)".into());
        }
        if !self.ds.has_server_objects() || self.ds.server.as_deref() == Some(target.web.as_str()) {
            return None;
        }
        Some(match &self.ds.server {
            Some(from) => format!(
                "this layer's data comes from {}; it can't be uploaded to the {} (its ids don't exist there)",
                server_label(from),
                target.name
            ),
            None => format!("this layer's data comes from a file, not from the {}; only data downloaded from it can be uploaded there", target.name),
        })
    }
    /// Make the steps since `since` one, named `name` (a batch). A save
    /// in between no longer matches a step: the layer counts as unsaved.
    pub fn squash_history(&mut self, since: usize, name: &str) -> bool {
        let squashed = self.history.squash(since, name);
        if squashed && self.saved_at.is_some_and(|s| s > since) {
            self.saved_at = None;
        }
        squashed
    }

    /// Unsaved changes since opening or the last save.
    pub fn is_dirty(&self) -> bool {
        self.saved_at != Some(self.history.len_done())
    }
    /// Treat the current state as unsaved (e.g. recovered from an
    /// autosave).
    pub fn mark_unsaved(&mut self) {
        self.saved_at = None;
    }
}

/// A read-only reference layer (GeoJSON, KML, Shapefile) used to show
/// context and to pick areas to download.
pub struct ReferenceLayer {
    pub uid: u64,
    pub name: String,
    pub path: std::path::PathBuf,
    pub data: mapache_io::vector::VectorLayer,
    pub visible: bool,
    /// The Tasking Manager task whose boundary this is.
    pub task: Option<tasking::TaskArea>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    LayersChanged,
    DataChanged,
    SelectionChanged,
    /// Something the user should read (status bar / toast).
    Message(String),
    /// A module's action asks the app to show something (`ActionOutput::show`):
    /// the action's id and what it returned.
    Show(String, serde_json::Value),
}

pub struct Editor {
    /// The last preview's objects (allocated, never created): forgotten
    /// at the next preview, so previews don't pile up in the data.
    preview_allocs: Option<(u64, mapache_core::AllocMark, mapache_core::AllocMark)>,
    /// The agent whose call is running (`run_as`): its steps are marked
    /// as its own.
    acting: Option<String>,
    layers: Vec<Layer>,
    active: Option<usize>,
    tools: Vec<Box<dyn Tool>>,
    /// The tools in sections ([`Editor::tool_sections`]), worked out
    /// again when the tools change (a module turned on or off).
    tool_sections: Vec<(&'static str, Vec<mapache_tools::ToolInfo>)>,
    /// Whether an enabled module draws in 3D ([`Editor::has_3d`]).
    has_3d: bool,
    /// Registered modules and whether each is on.
    modules: Vec<(Box<dyn module::Module>, bool)>,
    pub presets: PresetIndex,
    /// Load the user's preset packs (config folder) with the built-in
    /// ones: set by the app and the CLI, not by tests.
    user_presets: bool,
    events: Vec<Event>,
    journal: Vec<ActionCall>,
    references: Vec<ReferenceLayer>,
    /// Selected reference feature: (layer index, feature index).
    ref_selection: Option<(usize, usize)>,
    /// Last validation: issues and the (layer uid, data generation) they
    /// describe.
    issues: Vec<mapache_validator::Issue>,
    issues_for: Option<(u64, u64)>,
    /// Warnings and notes the user ignores (JOSM's ignore list): a kind
    /// (`code|message`) or one issue (`code|message|ids`). Errors can't be.
    pub ignored: std::collections::BTreeSet<String>,
    /// How many issues the last validation left out as ignored.
    pub ignored_hidden: usize,
    /// The OSM accounts signed in, on every server, in the order added;
    /// on each one is the default ([`Editor::account`] picks).
    pub accounts: Vec<Account>,
    /// Where uploads go (settings.json "server"; the development server
    /// unless it says "live" or "ogf").
    pub server: mapache_io::osm_auth::Server,
    /// Where downloads come from by default ("download_server").
    pub download_server: mapache_io::osm_auth::Server,
    /// Objects copied with data.copy, for edit.paste (any layer).
    pub clipboard: Option<clipboard::Clip>,
    /// How the map looks: style and view filters.
    pub view: View,
    /// Upload conflicts waiting for a decision, and the layer they're in.
    pub conflicts: Vec<conflict::Conflict>,
    conflicts_layer: Option<u64>,
    /// Inside `edit.batch`: the layers closed so far, kept until the batch
    /// ends (put back if it fails).
    batch_closed: Option<Vec<Layer>>,
}

/// Map style and filters. `version` grows on every change so views know
/// when to redraw.
#[derive(Clone, Debug, Default)]
pub struct View {
    /// "dark", "light" or the path of a MapCSS file.
    pub style: String,
    pub filters: mapache_core::filter::FilterSet,
    pub version: u64,
}

/// An OSM account the editor can upload with.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Account {
    pub server: String,
    /// The user's id on the server: who it is for good (0: not known, an
    /// account kept before ids were).
    #[serde(default)]
    pub uid: u64,
    /// Their display name when signed in (they may change it).
    pub user: String,
    pub token: String,
    /// What the token allows (allow_write_api, allow_write_notes…), as
    /// the server reported at sign-in.
    #[serde(default)]
    pub permissions: Vec<String>,
    /// Its server's default account (else the first of the server's is):
    /// marked apart so the list keeps the order they were added in.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub default: bool,
}

/// The default of the accounts on the server at `web`: the one marked,
/// else the first added.
pub fn default_account<'a>(all: &'a [Account], web: &str) -> Option<&'a Account> {
    all.iter().filter(|a| a.server == web).nth(default_index(all, web))
}

/// Where the default is among the accounts on the server at `web`, in
/// the order they were added (0 when none is marked).
pub fn default_index(all: &[Account], web: &str) -> usize {
    all.iter().filter(|a| a.server == web).position(|a| a.default).unwrap_or(0)
}

impl Account {
    /// The account a token is on `server`: who (asked of the server, which
    /// also checks the token works) and what it may do.
    pub fn from_token(server: &mapache_io::osm_auth::Server, token: String) -> Result<Account, String> {
        let (uid, user) = mapache_io::osm_auth::user_details(server, &token)?;
        let permissions = mapache_io::osm_auth::permissions(server, &token).unwrap_or_default();
        Ok(Account { server: server.web.clone(), uid, user, token, permissions, default: false })
    }

    /// Whether `other` is the same account (same server and person).
    pub fn same_as(&self, other: &Account) -> bool {
        self.server == other.server && self.is(other.uid, &other.user)
    }

    /// Whether `uid`/`user` (a changeset's, a note's) is this account:
    /// by id when both are known, else by name.
    pub fn is(&self, uid: u64, user: &str) -> bool {
        if self.uid != 0 && uid != 0 { self.uid == uid } else { self.user == user }
    }

    pub fn can(&self, permission: &str) -> bool {
        self.permissions.iter().any(|p| p == permission)
    }
}

impl Account {
    pub fn server(&self) -> mapache_io::osm_auth::Server {
        server_by_web(&self.server)
    }
}

/// [`Editor::tool_sections`] for these tools and modules.
fn sections_of(tools: &[Box<dyn Tool>], modules: &[(Box<dyn module::Module>, bool)]) -> Vec<(&'static str, Vec<mapache_tools::ToolInfo>)> {
    use mapache_tools::Category;
    let by_module: Vec<(&'static str, Vec<&'static str>)> = modules
        .iter()
        .filter(|(_, on)| *on)
        .map(|(m, _)| (m.info().name, m.tools().iter().map(|t| t.info().id).collect()))
        .collect();
    let infos: Vec<mapache_tools::ToolInfo> = tools.iter().map(|t| t.info()).filter(|i| i.category != Category::Panel).collect();
    let of_module = |id: &str| by_module.iter().any(|(_, ids)| ids.contains(&id));
    let mut sections: Vec<(&'static str, Vec<mapache_tools::ToolInfo>)> = [Category::Edit, Category::Transform, Category::Geometry, Category::Topology, Category::Relations, Category::Transit]
        .into_iter()
        .map(|c| (c.label(), infos.iter().filter(|i| i.category == c && !of_module(i.id)).cloned().collect()))
        .collect();
    sections.extend(by_module.iter().map(|(name, ids)| (*name, infos.iter().filter(|i| ids.contains(&i.id)).cloned().collect())));
    sections.retain(|(_, list)| !list.is_empty());
    sections
}

impl Editor {
    /// The account to reach the configured server with: of those signed
    /// in there, the one `name` names (display name or id), else the
    /// default ([`default_account`]). A name that isn't signed in is an
    /// error, never another account.
    pub fn account(&self, name: Option<&str>) -> Result<Account, String> {
        let mut here = self.accounts.iter().filter(|a| a.server == self.server.web);
        match name.map(str::trim).filter(|n| !n.is_empty()) {
            None => default_account(&self.accounts, &self.server.web).cloned().ok_or_else(|| "sign in to OpenStreetMap first".into()),
            Some(n) => here.find(|a| a.user == n || a.uid.to_string() == n).cloned().ok_or_else(|| format!("no account \"{n}\" signed in on the {}", self.server.name)),
        }
    }

    /// [`Editor::account`] by an action's `"account"` param (a name or an
    /// id).
    pub fn account_param(&self, p: &serde_json::Value) -> Result<Account, String> {
        let name = p.get("account").filter(|v| !v.is_null()).map(|v| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string()));
        self.account(name.as_deref())
    }
}

/// Validation errors that block uploading `changes`: those about the
/// objects sent (an upload of the selection isn't held back by errors
/// elsewhere).
pub fn upload_errors(ds: &DataSet, changes: &mapache_core::Changes) -> usize {
    let sent: std::collections::HashSet<Prim> = changes.created.iter().chain(&changes.modified).chain(&changes.deleted).copied().collect();
    mapache_validator::validate(ds, mapache_validator::Scope::Changes)
        .iter()
        .filter(|i| i.severity == mapache_validator::Severity::Error && (i.prims.is_empty() || i.prims.iter().any(|p| sent.contains(p))))
        .count()
}

/// A name for the layer of a download of `area`: the named place
/// (neighbourhood, suburb, town…) closest to its middle, else the suburb
/// or city its addresses name most, else its coordinates.
pub fn download_name(ds: &DataSet, area: &mapache_core::BBox) -> String {
    let flat = mapache_core::geodesy::Flat::new(area.center());
    const PLACES: &[&str] = &["neighbourhood", "quarter", "suburb", "hamlet", "village", "town", "city"];
    let place = ds
        .nodes_in(area)
        .into_iter()
        .filter(|&n| ds.tag(Prim::Node(n), "place").is_some_and(|p| PLACES.contains(&p)))
        .filter_map(|n| {
            let name = ds.tag(Prim::Node(n), "name")?;
            let [x, y] = flat.to_xy(ds.coord(n));
            Some((x.hypot(y), name.to_string()))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0));
    if let Some((_, name)) = place {
        return name;
    }
    for key in ["addr:suburb", "addr:city"] {
        let mut counts: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
        let prims = ds.node_indices().map(Prim::Node).chain(ds.way_indices().map(Prim::Way));
        for p in prims.filter(|&p| ds.is_live(p)) {
            if let Some(v) = ds.tag(p, key) {
                *counts.entry(v).or_default() += 1;
            }
        }
        if let Some((v, _)) = counts.into_iter().max_by_key(|&(v, n)| (n, std::cmp::Reverse(v))) {
            return v.to_string();
        }
    }
    format!("Download {:.4}, {:.4}", area.center().lat(), area.center().lon())
}

/// How an issue is remembered when ignored: its kind (check and message),
/// or that and the objects it is about (`all` false), by their OSM ids so
/// it holds across sessions.
pub fn issue_key(ds: &DataSet, issue: &mapache_validator::Issue, all: bool) -> String {
    let kind = format!("{}|{}", issue.code, issue.message);
    if all {
        return kind;
    }
    let mut ids: Vec<String> = ds.id_strings(issue.prims.iter().copied());
    ids.sort();
    format!("{kind}|{}", ids.join(","))
}

pub use mapache_core::text::{trn, trnf};

/// "openstreetmap.org", "the OSM development server", "OpenGeofiction"…
/// for messages.
pub fn server_label(web: &str) -> String {
    if web == mapache_io::osm_auth::Server::live().web {
        "openstreetmap.org".into()
    } else if web == mapache_io::osm_auth::Server::dev().web {
        "the OSM development server".into()
    } else if web == mapache_io::osm_auth::OGF_WEB {
        "OpenGeofiction".into()
    } else {
        web.trim_start_matches("https://").to_string()
    }
}

/// A server by its web URL.
pub fn server_by_web(web: &str) -> mapache_io::osm_auth::Server {
    mapache_io::osm_auth::Server::by_web(web)
}

impl Default for Editor {
    fn default() -> Self {
        Self::new()
    }
}

impl Editor {
    pub fn new() -> Self {
        let settings = crate::config::Settings::load();
        mapache_io::overpass::set_endpoint(&settings.overpass);
        mapache_io::overpass::set_fallback(!settings.overpass_no_fallback);
        // Places come from the map in use (OpenGeofiction's are its own).
        mapache_io::geocode::set_endpoint(settings.server().nominatim());
        Editor {
            preview_allocs: None,
            acting: None,
            layers: Vec::new(),
            active: None,
            tools: mapache_tools::builtin(),
            tool_sections: sections_of(&mapache_tools::builtin(), &[]),
            has_3d: false,
            modules: Vec::new(),
            presets: PresetIndex::builtin(),
            user_presets: false,
            events: Vec::new(),
            journal: Vec::new(),
            references: Vec::new(),
            ref_selection: None,
            issues: Vec::new(),
            issues_for: None,
            ignored: Default::default(),
            ignored_hidden: 0,
            accounts: Vec::new(),
            server: settings.server(),
            download_server: settings.download_server(),
            clipboard: None,
            view: View { style: "dark".into(), ..Default::default() },
            conflicts: Vec::new(),
            conflicts_layer: None,
            batch_closed: None,
        }
    }

    // ---------- layers ----------

    pub fn layers(&self) -> &[Layer] {
        &self.layers
    }
    pub fn active_index(&self) -> Option<usize> {
        self.active
    }
    pub fn layer(&self) -> Option<&Layer> {
        self.active.map(|i| &self.layers[i])
    }
    pub fn layers_mut(&mut self) -> &mut [Layer] {
        &mut self.layers
    }
    pub fn layer_mut(&mut self) -> Option<&mut Layer> {
        self.active.map(|i| &mut self.layers[i])
    }
    /// Run `f` with the layer `uid` as the active one, then the one
    /// active before again: for results of background work asked for on
    /// that layer (an update, conflicts, members), which must not land in
    /// whichever layer is active when they arrive. None (and `f` not run)
    /// when that layer is closed.
    pub fn with_layer<R>(&mut self, uid: u64, f: impl FnOnce(&mut Editor) -> R) -> Option<R> {
        let i = self.layers.iter().position(|l| l.uid == uid)?;
        let before = self.layer().map(|l| l.uid);
        self.active = Some(i);
        let r = f(self);
        if let Some(j) = before.and_then(|u| self.layers.iter().position(|l| l.uid == u)) {
            self.active = Some(j);
        }
        Some(r)
    }
    pub fn add_layer(&mut self, layer: Layer) -> usize {
        self.layers.push(layer);
        self.active = Some(self.layers.len() - 1);
        self.events.push(Event::LayersChanged);
        self.events.push(Event::DataChanged);
        self.events.push(Event::SelectionChanged);
        self.layers.len() - 1
    }

    pub fn references(&self) -> &[ReferenceLayer] {
        &self.references
    }
    pub fn references_mut(&mut self) -> &mut [ReferenceLayer] {
        &mut self.references
    }
    pub fn reference_selection(&self) -> Option<(usize, usize)> {
        self.ref_selection
    }
    /// The selected reference feature, if any.
    pub fn selected_feature(&self) -> Option<&mapache_io::vector::Feature> {
        let (l, f) = self.ref_selection?;
        self.references.get(l)?.data.features.get(f)
    }

    // ---------- modules ----------

    /// Make a module available (on unless `enabled` is false).
    pub fn add_module(&mut self, m: Box<dyn module::Module>, enabled: bool) {
        self.modules.push((m, enabled));
        self.rebuild_modules();
    }

    pub fn modules(&self) -> impl Iterator<Item = (module::ModuleInfo, bool)> + '_ {
        self.modules.iter().map(|(m, on)| (m.info(), *on))
    }

    pub fn set_module_enabled(&mut self, id: &str, on: bool) -> Result<(), String> {
        let m = self.modules.iter_mut().find(|(m, _)| m.info().id == id).ok_or(format!("no module {id}"))?;
        m.1 = on;
        self.rebuild_modules();
        Ok(())
    }

    /// The 3D view's layers from the modules on, each once: a module's
    /// own before another's fallback (ADR 0015).
    pub fn layers_3d(&self) -> Vec<module::Layer3d> {
        let mut out: Vec<module::Layer3d> = Vec::new();
        for l in self.modules.iter().filter(|(_, on)| *on).flat_map(|(m, _)| m.layers_3d()) {
            match out.iter_mut().find(|o| o.id == l.id) {
                Some(o) if o.fallback && !l.fallback => *o = l,
                Some(_) => {}
                None => out.push(l),
            }
        }
        out
    }

    /// The jobs that make the active layer's meshes in `area`, for the 3D
    /// layers `on` says: each layer asked of the module that gives it
    /// (`layers_3d`), the data copied now.
    pub fn mesh_jobs(&self, area: &module::Area3d, on: impl Fn(&str) -> bool) -> Vec<module::MeshJob> {
        let Some(l) = self.layer() else { return Vec::new() };
        let chosen = self.layers_3d();
        self.modules
            .iter()
            .filter(|(_, on)| *on)
            .filter_map(|(m, _)| {
                let mine: Vec<&'static str> = m.layers_3d().into_iter().filter(|x| on(x.id) && chosen.contains(x)).map(|x| x.id).collect();
                if mine.is_empty() {
                    return None;
                }
                m.meshes(&l.ds, area, &mine)
            })
            .collect()
    }

    /// The enabled module that has this action of its own.
    fn module_with_action(&self, id: &str) -> Option<usize> {
        self.modules.iter().position(|(m, on)| *on && m.actions().iter().any(|s| s.id == id))
    }

    /// Tools and checks follow the enabled modules.
    fn rebuild_modules(&mut self) {
        self.tools = mapache_tools::builtin();
        let mut checks = Vec::new();
        let mut catalog = Vec::new();
        let mut quiet = Vec::new();
        for (m, on) in &self.modules {
            if *on {
                self.tools.extend(m.tools());
                checks.extend(m.checks());
                catalog.extend(m.check_catalog());
                quiet.extend(m.off_by_default());
            }
        }
        self.tool_sections = sections_of(&self.tools, &self.modules);
        self.has_3d = self.modules.iter().any(|(m, on)| *on && !m.layers_3d().is_empty());
        mapache_validator::set_checks(checks, catalog);
        mapache_validator::set_off_by_default(quiet);
        self.issues_for = None;
    }

    /// Panels the enabled modules have for the selection.
    pub fn inspectors(&self) -> Vec<module::Inspector> {
        let Some(l) = self.layer() else { return Vec::new() };
        if l.selection.is_empty() {
            return Vec::new();
        }
        self.modules.iter().filter(|(_, on)| *on).filter_map(|(m, _)| m.inspect(&l.ds, &l.selection)).collect()
    }

    pub fn tools(&self) -> &[Box<dyn Tool>] {
        &self.tools
    }
    /// The tools in sections, as the Tools menu, the tool column and the
    /// radial menu show them: the built-in ones by category (Edit,
    /// Transform, Geometry, Topology, Relations), then each enabled
    /// module's under its name; the section's title (English) and its
    /// tools. Panel tools are left out, and so are empty sections.
    pub fn tool_sections(&self) -> &[(&'static str, Vec<mapache_tools::ToolInfo>)] {
        &self.tool_sections
    }

    /// Whether an enabled module draws in 3D (3D view, Buildings): without
    /// one the 3D view has nothing to show.
    pub fn has_3d(&self) -> bool {
        self.has_3d
    }
    pub fn tool(&self, id: &str) -> Option<&dyn Tool> {
        self.tools.iter().find(|t| t.info().id == id).map(|t| t.as_ref())
    }

    // ---------- selection ----------

    pub fn selection(&self) -> &[Prim] {
        self.layer().map_or(&[], |l| l.selection.as_slice())
    }
    pub fn set_selection(&mut self, sel: Vec<Prim>) {
        if let Some(l) = self.layer_mut() {
            if l.selection != sel {
                l.selection = sel;
                self.events.push(Event::SelectionChanged);
            }
        }
    }

    // ---------- commands ----------

    /// Apply a command to the active layer as one undo step.
    pub fn commit(&mut self, cmd: Command, select: Option<Vec<Prim>>) -> bool {
        // A preview's command committed: its objects stay.
        self.preview_allocs = None;
        let by = self.acting.clone();
        let Some(l) = self.layer_mut() else { return false };
        let name = cmd.name.clone();
        if !l.history.commit_by(&mut l.ds, cmd, by) {
            return false;
        }
        if let Some(sel) = select {
            l.selection = sel;
        }
        Self::prune_selection(l);
        self.events.push(Event::DataChanged);
        self.events.push(Event::SelectionChanged);
        self.events.push(Event::Message(name));
        true
    }

    fn prune_selection(l: &mut Layer) {
        let ds = &l.ds;
        l.selection.retain(|&p| ds.is_live(p));
    }

    /// Preset names, fields and options in `lang` ("en", "es").
    pub fn set_language(&mut self, lang: &str) {
        self.presets.lang = lang.to_string();
        self.rebuild_presets();
        for (m, _) in &self.modules {
            m.set_language(lang);
        }
        self.emit(Event::DataChanged);
    }

    /// The user's settings that the session's parts read: the checks
    /// turned off, and every module's own (on or off: turned on later,
    /// it already has them). At start, and when they change.
    pub fn apply_settings(&mut self, s: &config::Settings) {
        mapache_validator::set_disabled(s.disabled_checks.clone());
        for (m, _) in &self.modules {
            m.apply_settings(s);
        }
    }

    /// From now on, the user's preset packs (JOSM XML or Mapache JSON in
    /// the config folder) come with the built-in ones.
    pub fn load_user_presets(&mut self) {
        self.user_presets = true;
        self.rebuild_presets();
    }

    /// The built-in packs (and the user's) in the current language, with
    /// the ones turned off, off.
    fn rebuild_presets(&mut self) {
        let lang = if self.presets.lang.is_empty() { "en".to_string() } else { self.presets.lang.clone() };
        self.presets = PresetIndex::builtin_in(&lang);
        if self.user_presets {
            for p in preset_packs::load(&lang) {
                self.presets.add_pack(p);
            }
            for id in preset_packs::off() {
                self.presets.set_enabled(&id, false);
            }
        }
    }

    /// Compute what a tool would do without applying it (for previews).
    /// The returned command can later be passed to `commit`.

    pub fn preview_tool(&mut self, id: &str, params: &Value) -> Result<(Command, Option<Vec<Prim>>), String> {
        let ti = self.tools.iter().position(|t| t.info().id == id).ok_or("unknown tool")?;
        mapache_tools::check_params(&self.tools[ti].info(), params)?;
        let l = self.active.ok_or("no data open")?;
        // The previous preview's new objects go (unless used since).
        if let Some((uid, from, to)) = self.preview_allocs.take() {
            if let Some(layer) = self.layers.iter_mut().find(|x| x.uid == uid) {
                layer.ds.forget_allocs(&from, &to);
            }
        }
        let sel = self.layers[l].selection.clone();
        let from = self.layers[l].ds.alloc_mark();
        let out = self.tools[ti].run(&mut self.layers[l].ds, &sel, params);
        let to = self.layers[l].ds.alloc_mark();
        self.preview_allocs = Some((self.layers[l].uid, from, to));
        let out = out?;
        Ok((out.command, out.select))
    }

    // ---------- events & journal ----------

    pub fn take_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }
    pub fn journal(&self) -> &[ActionCall] {
        &self.journal
    }
    /// Journal an action the UI carried out itself (e.g. a download run on
    /// a background thread), so exported sessions replay it.
    pub fn record(&mut self, call: ActionCall) {
        self.journal.push(call);
    }
    /// Take the active layer back to `done` applied steps, leaving
    /// nothing to redo (an agent's change the user hasn't allowed yet).
    pub fn take_back_to(&mut self, done: usize) {
        if let Some(l) = self.layer_mut() {
            l.history.go_to(&mut l.ds, done);
            l.history.discard_redo();
            Self::prune_selection(l);
            self.emit(Event::DataChanged);
            self.emit(Event::SelectionChanged);
        }
    }

    pub(crate) fn emit(&mut self, e: Event) {
        self.events.push(e);
    }

    // ---------- validation ----------

    /// Issues of the last validation, if it still describes the active
    /// layer's data.
    pub fn issues(&self) -> &[mapache_validator::Issue] {
        match (self.layer(), self.issues_for) {
            (Some(l), Some((uid, _))) if l.uid == uid => &self.issues,
            _ => &[],
        }
    }

    /// The checks changed (rules, what is on): validate again.
    pub fn invalidate_issues(&mut self) {
        self.issues_for = None;
    }

    /// True when the active layer changed since the last validation.
    pub fn issues_stale(&self) -> bool {
        match self.layer() {
            Some(l) => self.issues_for != Some((l.uid, l.ds.generation())),
            None => false,
        }
    }

    /// Validate the active layer's pending changes and keep the result.
    pub fn validate(&mut self, scope: mapache_validator::Scope) -> &[mapache_validator::Issue] {
        let (issues, hidden, key) = match self.layer() {
            Some(l) => {
                let mut found = mapache_validator::validate(&l.ds, scope);
                let before = found.len();
                found.retain(|i| i.severity == mapache_validator::Severity::Error || !(self.ignored.contains(&issue_key(&l.ds, i, true)) || self.ignored.contains(&issue_key(&l.ds, i, false))));
                let hidden = before - found.len();
                (found, hidden, Some((l.uid, l.ds.generation())))
            }
            None => (Vec::new(), 0, None),
        };
        self.ignored_hidden = hidden;
        self.issues = issues;
        self.issues_for = key;
        &self.issues
    }

    // ---------- upload ----------

    /// Apply a finished upload to the active layer: real ids and versions,
    /// nothing pending. The undo history is cleared, since undoing would
    /// now mean new edits to uploaded data.
    /// An upload that stopped halfway passes what went through: that much
    /// is applied the same way, and the rest stays pending.
    pub fn finish_upload(&mut self, changesets: &[u64], results: &[mapache_core::UploadResult]) {
        // Nothing went through (a part whose fate isn't known): the data
        // and its history stay as they are.
        if results.is_empty() {
            return;
        }
        let Some(l) = self.layer_mut() else { return };
        l.ds.apply_upload(results);
        l.history = mapache_core::History::default();
        l.selection.retain(|&p| l.ds.is_live(p));
        let n = results.len();
        self.issues_for = None;
        self.emit(Event::DataChanged);
        self.emit(Event::SelectionChanged);
        let msg = match changesets {
            [one] => format!("Uploaded {n} changes in changeset {one}"),
            many => {
                let k = many.len();
                format!("Uploaded {n} changes in {k} changesets")
            }
        };
        self.emit(Event::Message(msg));
    }

    // ---------- conflicts ----------

    /// The server API and the objects to check after a refused upload:
    /// everything modified or deleted locally that exists on the server.
    pub fn conflict_query(&self) -> Option<(String, Vec<(mapache_core::OsmType, i64, u32)>)> {
        let l = self.layer()?;
        // Where its objects came from, else where uploads go.
        let api = l.ds.server.as_deref().map(server_by_web).unwrap_or_else(|| self.server.clone()).api();
        let c = l.ds.changes();
        let objs = c
            .modified
            .iter()
            .chain(&c.deleted)
            .map(|&p| (l.ds.osm_id(p), l.ds.meta(p).version))
            .filter(|(id, _)| id.id > 0)
            .map(|(id, v)| (id.kind, id.id, v))
            .collect();
        Some((api, objs))
    }

    /// Merge what the server returned. Objects changed on one side only are
    /// merged right away (one undo step); real clashes wait in
    /// `conflicts`. Returns (merged automatically, waiting).
    pub fn load_conflicts(&mut self, fetched: mapache_io::conflicts::Fetched) -> (usize, usize) {
        let Some(l) = self.layer_mut() else { return (0, 0) };
        let uid = l.uid;
        let found = conflict::find(&mut l.ds, &fetched.current, &fetched.base);
        let (clean, open): (Vec<_>, Vec<_>) = found.into_iter().partition(|c| c.clashes.is_empty());
        let n = clean.len();
        self.apply_resolutions(clean);
        self.conflicts = open;
        self.conflicts_layer = Some(uid);
        self.emit(Event::DataChanged);
        (n, self.conflicts.len())
    }

    /// Apply finished resolutions as one undoable step that also rebases
    /// each object on the server's version: undoing it puts back the
    /// version the local content was based on, so a later upload meets
    /// the conflict again instead of overwriting the server's change.
    fn apply_resolutions(&mut self, done: Vec<conflict::Conflict>) {
        if done.is_empty() {
            return;
        }
        let Some(l) = self.layer_mut() else { return };
        let since = l.history.len_done();
        let mut cmd = mapache_core::Command::new("Merge server changes");
        let mut gone = Vec::new();
        for c in &done {
            let target = conflict::resolved(c);
            if !target.exists {
                gone.push(c.prim);
            }
            let (edits, ours_left) = conflict::edits_for(&mut l.ds, c.prim, &target, &c.theirs);
            // The flags once resolved: deleted or not as the edits say,
            // modified only if something of ours is left to upload.
            let base = edits.iter().rev().find_map(|e| match e {
                Edit::Flags { prim, flags } if *prim == c.prim => Some(*flags),
                _ => None,
            });
            let modified = mapache_core::flags::MODIFIED;
            let base = base.unwrap_or(l.ds.meta(c.prim).flags);
            let flags = if ours_left { base | modified } else { base & !modified };
            cmd.edits.extend(edits);
            cmd.push(Edit::Version { prim: c.prim, version: c.theirs.version });
            cmd.push(Edit::Flags { prim: c.prim, flags });
        }
        self.commit(cmd, None);
        // What is deleted now goes from the local ways and relations that
        // still hold it (worked out on the merged state, so a parent merged
        // above keeps its merge), in the same undo step.
        let by = self.acting.clone();
        if let Some(l) = self.layer_mut().filter(|_| !gone.is_empty()) {
            let mut out = mapache_core::Command::new("Merge server changes");
            out.edits = conflict::detach(&l.ds, &gone);
            if l.history.commit_by(&mut l.ds, out, by) {
                l.history.squash(since, "Merge server changes");
            }
        }
        self.issues_for = None;
    }

    /// Apply the conflicts that have every clash decided.
    pub fn apply_conflicts(&mut self) -> usize {
        if self.layer().map(|l| l.uid) != self.conflicts_layer {
            self.conflicts.clear();
            return 0;
        }
        let (done, open): (Vec<_>, Vec<_>) = std::mem::take(&mut self.conflicts).into_iter().partition(|c| c.decided());
        let n = done.len();
        self.apply_resolutions(done);
        self.conflicts = open;
        self.emit(Event::DataChanged);
        n
    }

    // ---------- ids ----------

    pub fn osm_id(&self, p: Prim) -> Option<OsmId> {
        self.layer().map(|l| l.ds.osm_id(p))
    }
    pub fn resolve(&self, id: &str) -> Result<Prim, String> {
        let l = self.layer().ok_or("no data open")?;
        let oid: OsmId = id.parse()?;
        l.ds.find(oid).filter(|&p| l.ds.is_live(p)).ok_or_else(|| format!("{id} does not exist"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data(xml: &str) -> DataSet {
        mapache_io::osm_xml::read(xml.as_bytes()).unwrap().0
    }

    #[test]
    fn background_results_go_to_the_layer_they_were_asked_for() {
        let mut ed = Editor::new();
        ed.add_layer(Layer::new("asked", data(r#"<osm><node id="1" version="1" lat="1" lon="1"/></osm>"#), None));
        let asked = ed.layer().unwrap().uid;
        // The user went on to another layer meanwhile.
        ed.add_layer(Layer::new("other", data(r#"<osm><node id="1" version="3" lat="2" lon="2"/></osm>"#), None));
        let other = ed.layer().unwrap().uid;
        let fresh = data(r#"<osm><node id="1" version="2" lat="1" lon="1"><tag k="name" v="New"/></node></osm>"#);
        assert!(ed.with_layer(asked, |ed| ed.apply_update(fresh, &[])).is_some());
        let name = |ed: &Editor, uid: u64| {
            let l = ed.layers().iter().find(|l| l.uid == uid).unwrap();
            l.ds.tag(l.ds.find(OsmId { kind: mapache_core::OsmType::Node, id: 1 }).unwrap(), "name").map(str::to_string)
        };
        assert_eq!(name(&ed, asked).as_deref(), Some("New"));
        assert_eq!(name(&ed, other), None);
        assert_eq!(ed.layer().unwrap().uid, other);
        // Its layer closed: nothing is applied anywhere.
        assert!(ed.with_layer(u64::MAX, |_| unreachable!()).is_none());
    }
}
