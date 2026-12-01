//! Left panel: a vertical strip of icon tabs and, in the Layers tab, a
//! list where every layer — data, reference and background imagery — has
//! the same row: visibility eye, type icon, name (double-click to rename),
//! delete, and a right-click menu.

use eframe::egui::{self, Color32, RichText, Sense, Vec2};
use mapache_editor::{ActionCall, Editor};
use mapache_validator::Severity;
use serde_json::{json, Value};

use crate::icons;
use crate::imagery::{self, Imagery};
use crate::i18n::{tr, trc, trf};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Layers,
    View,
    Issues,
    History,
    Changes,
    /// The ontology module's conformance report (while the module is on).
    Ontologies,
    /// The analysis module's measures (while the module is on).
    Analysis,
}

impl Tab {
    /// Its name in a session file.
    pub fn name(self) -> &'static str {
        match self {
            Tab::Layers => "layers",
            Tab::View => "view",
            Tab::Issues => "issues",
            Tab::History => "history",
            Tab::Changes => "changes",
            Tab::Ontologies => "ontologies",
            Tab::Analysis => "analysis",
        }
    }

    pub fn from_name(s: &str) -> Option<Tab> {
        [Tab::Layers, Tab::View, Tab::Issues, Tab::History, Tab::Changes, Tab::Ontologies, Tab::Analysis].into_iter().find(|t| t.name() == s)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Data,
    Reference,
    Imagery,
    /// Street photos of a source, and OSM notes: fixed names.
    Photos,
    Notes,
}

/// The notes listed under their layer, apart: the user's own (open or
/// resolved), others' open ones, others' resolved ones.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum NoteGroup {
    Mine,
    Open,
    Resolved,
}

/// Photo and note layers, owned by the app, shown in the layer list.
pub struct Overlays<'a> {
    pub photos: &'a mut crate::photos::Photos,
    pub notes: &'a mut crate::notes_ui::Notes,
    /// Map scale (m/pt), to tell when a layer needs a closer zoom.
    pub scale: f64,
    /// Server the notes come from (its name, translated).
    pub notes_server: String,
    /// Who is signed in there: the notes they opened are theirs.
    pub me: Option<String>,
}

/// Quick view filters: (label, icon, query, invert).
pub(crate) const QUICK_FILTERS: &[(&str, &str, &str, bool)] = &[
    ("Buildings", "building", "building | building:part", false),
    ("Land", "trees", "landuse | natural | leisure", false),
    ("Paths", "footprints", "highway=footway | highway=path | highway=steps | highway=cycleway | highway=bridleway | highway=track", false),
    ("Points", "map-pin", "type:node", false),
    ("Only roads", "route", "highway", true),
    // What was edited (new, changed, ways whose nodes moved).
    ("Only changes", "file-diff", "modified", true),
    // What mappers marked as to be fixed (fixme=*, also written FIXME=*).
    ("Only fixme", "wrench", "fixme | FIXME", true),
];

pub struct Outliner {
    /// The levels the data has (layer, bridges, tunnels), for the layer
    /// and data generation they were found for.
    levels: Option<((u64, u64), Vec<i32>)>,
    /// The row being drawn is an imagery layer of the user's own source
    /// (its menu offers to edit it).
    row_editable: bool,
    pub tab: Tab,
    /// Whether the map shades what isn't downloaded (set by the app).
    pub show_bounds: bool,
    /// Whether selected ways show their direction (set by the app).
    pub show_direction: bool,
    pub show_oneway: bool,
    /// Whether ways not uploaded yet are marked (set by the app).
    pub highlight_new: bool,
    /// Whether sidewalks are colored by surface (set by the app).
    pub color_sidewalks: bool,
    pub show_lanes: bool,
    pub show_zebras: bool,
    new_filter: String,
    /// Imagery layer whose offset controls are open.
    offset_open: Option<usize>,
    /// Reference layer whose "copy to ways" form is open, and the form:
    /// property, which ways, meters, overwrite.
    transfer_open: Option<usize>,
    transfer: (String, String, f64, bool),
    new_filter_dim: bool,
    renaming: Option<(Kind, usize, String, bool)>,
    confirm_delete: Option<usize>,
    /// Data layers (by uid) whose relations are unfolded, and the text
    /// filtering them.
    rels_open: rustc_hash::FxHashSet<u64>,
    rels_filter: String,
    /// Each layer's relations as listed, per data generation and language.
    rels_cache: rustc_hash::FxHashMap<u64, RelTree>,
    /// Relations unfolded in the list (layer uid, relation).
    rels_unfolded: rustc_hash::FxHashSet<(u64, mapache_core::RelIdx)>,
    /// The relation row under the pointer (the map highlights it).
    pub hover: Vec<mapache_core::Prim>,
    /// The note row under the pointer, by id (the map lights its pin).
    pub note_hover: Option<i64>,
    /// Note groups unfolded under the notes layer (see `NoteGroup`).
    notes_open: rustc_hash::FxHashSet<NoteGroup>,
    /// A layer to frame on the map (the app takes it).
    pub zoom_to: Option<mapache_core::BBox>,
    /// The changed object whose row the pointer is on (taken each frame).
    pub change_hover: Option<mapache_core::Prim>,
    /// Point icons: on, groups hidden (set by the app); changed by the
    /// View tab (the app saves them).
    pub poi_on: bool,
    pub poi_hidden: Vec<String>,
    /// The map's view (set by the app), for the conformance report's area.
    pub view: mapache_core::BBox,
    /// The ontology pack and profile whose ratings colour the map.
    pub rating: Option<(String, String)>,
    onto: crate::ontology_ui::Conformance,
    pub analysis: crate::analysis_ui::AnalysisTab,
    pub poi_changed: bool,
    /// The Changes tab: (layer uid, data generation) it describes, the
    /// changes as the upload review lists them, the kind shown.
    /// The changes listed (worked out at most every `throttle::EVERY`:
    /// while a node is dragged the data changes every frame) and the kind
    /// shown.
    changes: (crate::throttle::Throttled<(u64, u64), mapache_editor::review::Review>, Option<mapache_editor::review::ChangeKind>),
    /// How many objects an upload would send (the Changes tab's bubble),
    /// for (layer, data generation).
    /// Counted again at most every quarter second (a whole scan of the
    /// layer, while a drag changes the data every frame).
    change_count: crate::throttle::Throttled<(u64, u64), usize>,
}

/// A layer's relations as a tree: those not inside another relation at
/// the top, member relations under their parent.
struct RelTree {
    generation: u64,
    lang: &'static str,
    rows: Vec<RelRow>,
    /// Per row, its member relations (rows), in member order.
    children: Vec<Vec<usize>>,
    /// The top rows, sorted by name.
    roots: Vec<usize>,
}

/// A relation in a layer's list.
struct RelRow {
    rel: mapache_core::RelIdx,
    icon: &'static str,
    /// Name (or ref, or id) and kind ("Bus Route").
    name: String,
    kind: String,
    /// Lowercase name and kind, for sorting and the filter.
    key: String,
    /// Members not downloaded (a route master's: also its routes').
    missing: usize,
}

impl Default for Outliner {
    fn default() -> Self {
        Outliner {
            levels: None,
            row_editable: false,
            tab: Tab::Layers,
            view: mapache_core::BBox::EMPTY,
            rating: None,
            onto: Default::default(),
            analysis: Default::default(),
            show_bounds: true,
            show_direction: true,
            show_oneway: true,
            highlight_new: true,
            color_sidewalks: false,
            show_lanes: true,
            show_zebras: true,
            new_filter: String::new(),
            new_filter_dim: false,
            offset_open: None,
            transfer_open: None,
            transfer: (String::new(), "footway=sidewalk".into(), 5.0, false),
            renaming: None,
            confirm_delete: None,
            rels_open: Default::default(),
            rels_filter: String::new(),
            rels_cache: Default::default(),
            rels_unfolded: Default::default(),
            hover: Vec::new(),
            note_hover: None,
            notes_open: Default::default(),
            zoom_to: None,
            change_hover: None,
            poi_on: true,
            poi_hidden: Vec::new(),
            poi_changed: false,
            changes: Default::default(),
            change_count: Default::default(),
        }
    }
}

/// What a row asks for.
#[derive(Default)]
struct RowOut {
    clicked: bool,
    toggle: bool,
    delete: bool,
    /// Zoom to the layer.
    fit: bool,
    rename: Option<String>,
    /// Merge this data layer into the active one.
    merge: bool,
    /// Edit the imagery source behind this row.
    edit: bool,
    /// Copy this reference layer into the data layer.
    convert: bool,
}

const ROW_H: f32 = crate::theme::ROW;

impl Outliner {
    /// The changes the tab lists.
    fn change_count(&mut self, editor: &Editor, ctx: &egui::Context) -> usize {
        let Some(l) = editor.layer() else { return 0 };
        // As the tab lists them (a way's new nodes go with it).
        let (&n, wait) = self.change_count.get((l.uid, l.ds.generation()), std::time::Instant::now(), crate::throttle::EVERY, || mapache_editor::review::listed_count(&l.ds, &l.ds.changes()));
        if let Some(wait) = wait {
            ctx.request_repaint_after(wait);
        }
        n
    }
}

/// Filters on in the view (and "show only" counted as one).
fn active_filters(editor: &Editor) -> usize {
    let f = &editor.view.filters;
    f.filters.iter().filter(|f| f.enabled).count() + usize::from(!f.only.is_empty())
}

impl Outliner {
    /// Draws the panel; returns editor actions and app command ids.
    pub fn ui(&mut self, ui: &mut egui::Ui, editor: &Editor, imagery: &mut Imagery, overlays: Overlays) -> (Vec<ActionCall>, Vec<&'static str>) {
        self.hover.clear();
        let mut calls = Vec::new();
        let mut cmds = Vec::new();
        ui.horizontal_top(|ui| {
            // Tab strip.
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                let issues = editor.issues();
                let onto = editor.modules().any(|(m, on)| m.id == "ontology" && on);
                let analysis = editor.modules().any(|(m, on)| m.id == "analysis" && on);
                if (!onto && self.tab == Tab::Ontologies) || (!analysis && self.tab == Tab::Analysis) {
                    self.tab = Tab::Layers;
                }
                // In groups: the data and how it shows; what to check it
                // against; what was done (the changes to upload, the edits).
                let tabs = [(Tab::Layers, "layers", tr("Layers")), (Tab::View, "eye", tr("View: filters")), (Tab::Issues, "triangle-alert", tr("Issues")), (Tab::Ontologies, "clipboard-check", tr("Conformance to ontologies")), (Tab::Analysis, "gauge", tr("Analysis")), (Tab::Changes, "file-diff", tr("Changes to upload")), (Tab::History, "history", tr("History"))];
                for (tab, icon, tip) in tabs.into_iter().filter(|(t, ..)| (*t != Tab::Ontologies || onto) && (*t != Tab::Analysis || analysis)) {
                    if matches!(tab, Tab::Issues | Tab::Changes) {
                        // A short rule, a button wide, between groups.
                        let (r, _) = ui.allocate_exact_size(Vec2::new(28.0, crate::theme::space::M), egui::Sense::hover());
                        let y = r.center().y;
                        ui.painter().line_segment([egui::pos2(r.left() + crate::theme::space::S, y), egui::pos2(r.right() - crate::theme::space::S, y)], ui.visuals().widgets.noninteractive.bg_stroke);
                    }
                    let on = self.tab == tab;
                    let b = egui::Button::new(RichText::new(icons::icon(icon)).size(crate::theme::size::ICON + 1.0))
                        .min_size(Vec2::splat(28.0))
                        .selected(on);
                    // Filters on: how many, in the View tab's tip and badge.
                    let filters = if tab == Tab::View { active_filters(editor) } else { 0 };
                    // Objects to upload, on the Changes tab (counted again
                    // only when the data changes).
                    let changed = if tab == Tab::Changes { self.change_count(editor, ui.ctx()) } else { 0 };
                    let tip = if changed > 0 { format!("{tip} · {}", crate::i18n::trnf("{n} change", "{n} changes", changed, &[("n", &changed)])) } else { tip.to_string() };
                    let tip = if filters > 0 { format!("{tip} · {}", crate::i18n::trnf("{n} filter on", "{n} filters on", filters, &[("n", &filters)])) } else { tip.to_string() };
                    let r = ui.add(b).on_hover_text(tip);
                    if r.clicked() {
                        self.tab = tab;
                    }
                    // A count on the corner (issues, filters on): black, white
                    // figures, all alike.
                    let badge = |n: usize| {
                        let (fill, ink) = (Color32::BLACK, Color32::WHITE);
                        let text = if n > 99 { "99+".to_string() } else { n.to_string() };
                        let font = egui::FontId::proportional(9.5);
                        let galley = ui.painter().layout_no_wrap(text, font, ink);
                        let w = (galley.size().x + 6.0).max(14.0);
                        let rect = egui::Rect::from_center_size(r.rect.right_top() + Vec2::new(-4.0, 4.0), Vec2::new(w, 14.0));
                        // A ring in the panel's color: apart from the button
                        // (black on a selected, black, button too).
                        ui.painter().rect(rect, 7.0, fill, egui::Stroke::new(1.5, ui.visuals().panel_fill), egui::StrokeKind::Outside);
                        ui.painter().galley(rect.center() - galley.size() / 2.0, galley, ink);
                    };
                    if tab == Tab::Issues && !issues.is_empty() {
                        badge(issues.len());
                    }
                    if filters > 0 {
                        badge(filters);
                    }
                    if changed > 0 {
                        badge(changed);
                    }
                }
            });
            ui.add(egui::Separator::default().vertical().spacing(crate::theme::space::L));
            ui.vertical(|ui| match self.tab {
                Tab::Layers => self.layers_tab(ui, editor, imagery, overlays, &mut calls, &mut cmds),
                Tab::View => self.view_tab(ui, editor, &mut calls, &mut cmds),
                Tab::Issues => issues_tab(ui, editor, &mut calls, &mut cmds),
                Tab::History => {
                    let o = crate::history_list::ui(ui, editor, &mut calls);
                    if !o.hover.is_empty() {
                        self.hover = o.hover;
                    }
                    if o.zoom_to.is_some() {
                        self.zoom_to = o.zoom_to;
                    }
                }
                Tab::Changes => self.changes_tab(ui, editor, &mut calls, &mut cmds),
                Tab::Ontologies => crate::ontology_ui::tab(ui, &mut self.onto, editor, self.view, &mut calls, &mut self.hover),
                Tab::Analysis => crate::analysis_ui::tab(ui, &mut self.analysis, editor, self.view, &mut calls, &mut self.hover),
            });
        });
        self.confirm_dialog(ui.ctx(), editor, &mut calls);
        (calls, cmds)
    }

    /// What an upload would send, listed as the review does: each changed
    /// object by kind (created, modified, deleted), a click frames it.
    fn changes_tab(&mut self, ui: &mut egui::Ui, editor: &Editor, calls: &mut Vec<ActionCall>, cmds: &mut Vec<&'static str>) {
        crate::theme::panel_title(ui, tr("Changes to upload"), |ui| {
            let dirty = editor.layer().is_some_and(|l| l.is_dirty());
            if crate::theme::icon_button_if(ui, dirty, "cloud-upload").on_hover_text(tr("Review & upload…")).clicked() {
                cmds.push("app.review");
            }
        });
        let Some(l) = editor.layer() else {
            ui.label(RichText::new(tr("No data layer")).weak());
            return;
        };
        // Another layer's list is never shown while waiting.
        if self.changes.0.key().is_some_and(|k| k.0 != l.uid) {
            self.changes.0 = Default::default();
        }
        let (throttled, filter) = (&mut self.changes.0, &mut self.changes.1);
        let (review, wait) = throttled.get((l.uid, l.ds.generation()), std::time::Instant::now(), crate::throttle::EVERY, || mapache_editor::review::review(&l.ds, &editor.presets, &l.ds.changes()));
        if let Some(wait) = wait {
            ui.ctx().request_repaint_after(wait);
        }
        let (c, m, d) = review.counts;
        if c + m + d == 0 {
            ui.label(RichText::new(tr("Nothing to upload: this layer has no changes.")).weak());
            return;
        }
        crate::review::kind_filters(ui, review.listed(), filter);
        ui.add_space(crate::theme::space::S);
        // A list kept while waiting may name objects a preview made and
        // then forgot: only those still there.
        let there = |p: mapache_core::Prim| match p {
            mapache_core::Prim::Node(n) => (n.0 as usize) < l.ds.node_count(),
            mapache_core::Prim::Way(w) => (w.0 as usize) < l.ds.way_count(),
            mapache_core::Prim::Relation(r) => (r.0 as usize) < l.ds.relation_count(),
        };
        let items: Vec<_> = review.items.iter().filter(|i| there(i.prim) && filter.is_none_or(|f| i.kind == f)).collect();
        let mut out = Vec::new();
        crate::review::change_rows(ui, l, &editor.data_server().web, &items, &mut out);
        for o in out {
            match o {
                crate::review::Out::Call(c) => calls.push(c),
                crate::review::Out::App(id) => cmds.push(id),
                crate::review::Out::Zoom(b) => self.zoom_to = Some(b),
                crate::review::Out::SignOut(_) => {}
                crate::review::Out::Hover(p) => self.change_hover = Some(p),
                // The agent's last steps, undone as the user would.
                crate::review::Out::UndoAgent(n) => calls.extend((0..n).map(|_| mapache_editor::ActionCall::new("edit.undo", serde_json::json!({})))),
            }
        }
    }

    /// What the map shows: view filters and the not-downloaded shading
    /// (the map style is in Settings → Map).
    fn view_tab(&mut self, ui: &mut egui::Ui, editor: &Editor, calls: &mut Vec<ActionCall>, cmds: &mut Vec<&'static str>) {
        let view = &editor.view;
        crate::theme::panel_title(ui, tr("View"), |_| {});
        let mut shade = self.show_bounds;
        if ui
            .checkbox(&mut shade, tr("Shade areas not downloaded"))
            .on_hover_text(tr("Outside the downloaded areas objects may be missing: drawing or connecting there can duplicate or miss what exists."))
            .changed()
        {
            cmds.push("ui.toggle_download_bounds");
        }
        let mut direction = self.show_direction;
        if ui
            .checkbox(&mut direction, tr("Show direction of selected ways"))
            .on_hover_text(tr("Arrows along a selected one-way street show where traffic goes; along other ways (not streets), the way's direction."))
            .changed()
        {
            cmds.push("ui.toggle_way_direction");
        }
        let mut oneway = self.show_oneway;
        if ui
            .checkbox(&mut oneway, tr("Show one-way streets"))
            .on_hover_text(tr("Solid arrows along one-way streets, in each street's color, pointing where traffic goes."))
            .changed()
        {
            cmds.push("ui.toggle_oneway_arrows");
        }
        let mut new = self.highlight_new;
        if ui
            .checkbox(&mut new, tr("Highlight new objects"))
            .on_hover_text(tr("A green halo under ways you added that aren't uploaded yet (pieces of a split way too); they keep their own color."))
            .changed()
        {
            cmds.push("ui.toggle_new_highlight");
        }
        // Sidewalks module: color them by surface, with the legend.
        if editor.modules().any(|(m, on)| on && m.id == "sidewalks") {
            let mut c = self.color_sidewalks;
            if ui.checkbox(&mut c, tr("Color sidewalks by surface")).on_hover_text(tr("Sidewalks and crossings drawn apart in their surface's color; magenta where it isn't mapped yet")).changed() {
                cmds.push("ui.toggle_sidewalk_colors");
            }
            if self.color_sidewalks {
                ui.indent("sidewalk_legend", |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(crate::theme::space::S, crate::theme::space::XS);
                        let small = crate::theme::size::SMALL;
                        let swatch = |ui: &mut egui::Ui, c: [u8; 3], label: String| {
                            ui.label(RichText::new("■").color(crate::theme::rgb(c)).size(small));
                            ui.label(RichText::new(label).size(small).weak());
                        };
                        for (s, c) in mapache_mod_sidewalks::SURFACES {
                            swatch(ui, *c, tr(&s.replace(':', " ").replace('_', " ")).to_string());
                        }
                        swatch(ui, [0xd0, 0x40, 0xc8], tr("no surface").to_string());
                    });
                });
            }
        }
        // Ontology module: objects coloured by how a profile rates them.
        if editor.modules().any(|(m, on)| on && m.id == "ontology") {
            crate::ontology_ui::rating_picker(ui, &mut self.rating);
        }
        // Lanes module: roads drawn with their lanes.
        if editor.modules().any(|(m, on)| on && m.id == "lanes") {
            let mut c = self.show_lanes;
            if ui.checkbox(&mut c, tr("Roads with their lanes")).on_hover_text(tr("Zoomed in, roads drawn as wide as their lanes, with markings, turn arrows, bus and bike lanes")).changed() {
                cmds.push("ui.toggle_lanes");
            }
            if self.show_lanes {
                ui.indent("lanes_options", |ui| {
                    let mut z = self.show_zebras;
                    if ui.checkbox(&mut z, tr("Zebra crossings")).on_hover_text(tr("Marked pedestrian crossings painted on roads drawn with lanes")).changed() {
                        cmds.push("ui.toggle_zebras");
                    }
                });
            }
        }
        // Point icons, and which kinds of points get them.
        if ui.checkbox(&mut self.poi_on, tr("Icons on points")).on_hover_text(tr("The preset's icon (or yours, Settings → Map) on tagged points when zoomed in")).changed() {
            self.poi_changed = true;
        }
        if self.poi_on {
            ui.indent("poi_groups", |ui| {
                ui.horizontal_wrapped(|ui| {
                    for (id, name, icon) in crate::poi::GROUPS {
                        let mut on = !self.poi_hidden.iter().any(|h| h == id);
                        if ui.checkbox(&mut on, icons::with(icon, tr(name))).changed() {
                            self.poi_hidden.retain(|h| h != id);
                            if !on {
                                self.poi_hidden.push(id.to_string());
                            }
                            self.poi_changed = true;
                        }
                    }
                });
            });
        }

        crate::theme::section_after_rule(ui, tr("Filters"), None, |ui| {
            if view.filters.is_active() && ui.small_button(tr("Clear")).on_hover_text(tr("Show everything")).clicked() {
                calls.push(ActionCall::new("filter.clear", Value::Null));
            }
        });
        // Levels: shown or hidden, those the data has (when more than one).
        if let Some(l) = editor.layer() {
            let key = (l.uid, l.ds.generation());
            if self.levels.as_ref().is_none_or(|c| c.0 != key) {
                let found: std::collections::BTreeSet<i32> = l.ds.way_indices().filter(|&w| l.ds.is_live(mapache_core::Prim::Way(w))).map(|w| mapache_core::filter::level(&l.ds, mapache_core::Prim::Way(w))).collect();
                self.levels = Some((key, found.into_iter().collect()));
            }
            let levels = self.levels.as_ref().map(|c| c.1.clone()).unwrap_or_default();
            if levels.len() > 1 {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::splat(crate::theme::space::S);
                    // TRANSLATORS: map levels (underground, ground, bridges), not floors.
                    ui.label(trc("map levels", "Levels"));
                    let hidden = &view.filters.hidden_levels;
                    for &lv in &levels {
                        let shown = !hidden.contains(&lv);
                        let (text, tip) = match lv {
                            0 => (tr("Ground").to_string(), tr("On the ground").to_string()),
                            l if l < 0 => (format!("−{}", -l), trf("Underground, level {n} (tunnels, the metro…)", &[("n", &l)])),
                            l => (format!("+{l}"), trf("Above the ground, level {n} (bridges…)", &[("n", &l)])),
                        };
                        if ui.add(egui::Button::selectable(shown, text)).on_hover_text(tip).clicked() {
                            let mut next: Vec<i32> = hidden.clone();
                            if shown {
                                next.push(lv);
                            } else {
                                next.retain(|&x| x != lv);
                            }
                            calls.push(ActionCall::new("filter.levels", json!({ "hidden": next })));
                        }
                    }
                });
            }
        }
        // Quick filters: click to add, again to turn off.
        const QUICK: &[(&str, &str, &str, bool)] = QUICK_FILTERS;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::splat(crate::theme::space::S);
            for (label, icon, query, invert) in QUICK {
                let existing = view.filters.filters.iter().position(|f| f.text == *query && f.invert == *invert);
                let on = existing.is_some_and(|i| view.filters.filters[i].enabled);
                let tip = if *invert { trf("Hide everything except: {query}", &[("query", query)]) } else { trf("Hide: {query}", &[("query", query)]) };
                if ui.add(egui::Button::new(icons::with(icon, tr(label))).selected(on)).on_hover_text(tip).clicked() {
                    calls.push(match existing {
                        Some(i) => ActionCall::new("filter.set", json!({ "index": i })),
                        None => ActionCall::new("filter.add", json!({ "query": query, "invert": invert })),
                    });
                }
            }
        });
        ui.add_space(crate::theme::space::M);
        for (i, f) in view.filters.filters.iter().enumerate() {
            ui.horizontal(|ui| {
                let mut on = f.enabled;
                if ui.checkbox(&mut on, tr("")).on_hover_text(tr("On / off")).changed() {
                    calls.push(ActionCall::new("filter.set", json!({ "index": i, "enabled": on })));
                }
                let (icon, tip, next) = match f.mode {
                    mapache_core::filter::FilterMode::Hide => ("eye-off", "Hides matches · click to dim instead", "dim"),
                    mapache_core::filter::FilterMode::Dim => ("eye-dashed", "Dims matches · click to hide instead", "hide"),
                };
                // Icons at the right edge, the query in what's left (never
                // wider: the panel would grow every frame).
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    // On: filled with the highlight, its icon in the
                    // highlight's ink (black and white: plain icons alone
                    // wouldn't tell on from off).
                    let icon_btn = |ui: &mut egui::Ui, name: &str, on: bool| {
                        let color = if on { ui.visuals().selection.stroke.color } else { ui.visuals().text_color() };
                        ui.add(egui::Button::new(RichText::new(icons::icon(name)).size(crate::theme::size::ROW_ICON).color(color)).frame(on).selected(on).min_size(Vec2::new(20.0, 20.0)))
                    };
                    if icon_btn(ui, "x", false).on_hover_text(tr("Remove")).clicked() {
                        calls.push(ActionCall::new("filter.remove", json!({ "index": i })));
                    }
                    if icon_btn(ui, "circle-off", f.invert).on_hover_text(tr("Invert: apply to everything that does NOT match")).clicked() {
                        calls.push(ActionCall::new("filter.set", json!({ "index": i, "invert": !f.invert, "enabled": true })));
                    }
                    if icon_btn(ui, icon, false).on_hover_text(tip).clicked() {
                        calls.push(ActionCall::new("filter.set", json!({ "index": i, "mode": next, "enabled": true })));
                    }
                    let w = ui.available_width().max(10.0);
                    let text = if f.invert { trf("not {query}", &[("query", &f.text)]) } else { f.text.clone() };
                    let color = if f.enabled { ui.visuals().text_color() } else { ui.visuals().weak_text_color() };
                    let mut job = egui::text::LayoutJob::simple_singleline(text, egui::FontId::monospace(11.5), color);
                    job.wrap = egui::text::TextWrapping::truncate_at_width(w);
                    let galley = ui.fonts_mut(|fo| fo.layout_job(job));
                    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 18.0), Sense::hover());
                    ui.painter().galley(egui::pos2(rect.left(), rect.center().y - galley.size().y / 2.0), galley, color);
                    resp.on_hover_text(&f.text);
                });
            });
        }
        ui.add_space(crate::theme::space::S);
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut self.new_filter).hint_text(tr("+ filter, e.g. landuse")).desired_width((ui.available_width() - 56.0).max(40.0)));
            let mode = if self.new_filter_dim { "dim" } else { "hide" };
            if ui.add(egui::Button::new(if self.new_filter_dim { tr("Dim") } else { tr("Hide") }).min_size(Vec2::new(48.0, 0.0))).on_hover_text(tr("What the new filter does")).clicked() {
                self.new_filter_dim = !self.new_filter_dim;
            }
            let submit = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if submit && !self.new_filter.trim().is_empty() {
                calls.push(ActionCall::new("filter.add", json!({ "query": self.new_filter.trim(), "mode": mode })));
                self.new_filter.clear();
            }
        });
        ui.label(crate::theme::hint(tr("key · key=value · key~text · -key · type:way · modified · new · a | b")));
    }

    fn layers_tab(&mut self, ui: &mut egui::Ui, editor: &Editor, imagery: &mut Imagery, overlays: Overlays, calls: &mut Vec<ActionCall>, cmds: &mut Vec<&'static str>) {
        crate::theme::panel_title(ui, tr("Layers"), |_| {});

        egui::ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
            // Data layers (active one highlighted, top of the list = last drawn).
            let n = editor.layers().len();
            if section_header(ui, tr("Data"), tr("Add data"), Some(n), |ui| {
                if ui.button(icons::with("folder-open", tr("Open file…"))).clicked() {
                    cmds.push("app.open_dialog");
                    ui.close();
                }
                if ui.button(icons::with("file-plus", tr("New data layer"))).clicked() {
                    calls.push(ActionCall::new("file.new", serde_json::Value::Null));
                    ui.close();
                }
                ui.separator();
                if ui.button(icons::with("cloud-download", tr("Download area…"))).clicked() {
                    cmds.push("app.download_area");
                    ui.close();
                }
                if ui.button(icons::with("cloud-download", tr("Download visible area"))).clicked() {
                    cmds.push("app.download_view");
                    ui.close();
                }
                if ui.button(icons::with("search", tr("Download with a query…"))).on_hover_text(tr("Objects matching a query, from Overpass (openstreetmap.org, or OpenGeofiction when it is the server in use)")).clicked() {
                    cmds.push("app.query_download");
                    ui.close();
                }
            }) {
                let active = editor.active_index();
                for (i, l) in editor.layers().iter().enumerate() {
                    // Data from a server other than the one uploads go to
                    // is marked: it can be edited but not uploaded.
                    let foreign = l.server().is_some_and(|s| s != editor.server.web);
                    let icon = if foreign { "globe" } else if l.is_dirty() { "file-pen" } else { "file" };
                    let tip = match (foreign, l.is_dirty()) {
                        (true, _) => trf("From {from} · can't be uploaded to the {server}", &[("from", &tr(&mapache_editor::server_label(l.server().unwrap_or_default()))), ("server", &tr(&editor.server.name))]),
                        (false, true) => tr("Unsaved changes").to_string(),
                        (false, false) => tr("Data layer").to_string(),
                    };
                    let r = self.row(ui, Kind::Data, i, icon, &l.name, l.visible, active == Some(i), &tip, None);
                    if r.clicked && active != Some(i) {
                        calls.push(ActionCall::new("layer.activate", json!({ "index": i })));
                    }
                    if r.toggle {
                        calls.push(ActionCall::new("layer.set_visible", json!({ "index": i, "visible": !l.visible })));
                    }
                    if let Some(name) = r.rename {
                        calls.push(ActionCall::new("layer.rename", json!({ "index": i, "name": name })));
                    }
                    if r.merge {
                        calls.push(ActionCall::new("layer.merge", json!({ "from": i })));
                    }
                    if r.delete {
                        if l.is_dirty() {
                            self.confirm_delete = Some(i);
                        } else {
                            calls.push(ActionCall::new("layer.close", json!({ "index": i })));
                        }
                    }
                    self.relations(ui, editor, i, active == Some(i), calls, cmds);
                }
            }
            let n = editor.references().len();
            if section_header(ui, tr("Reference"), tr("Add a reference layer"), Some(n), |ui| {
                if ui.button(icons::with("map", tr("Open reference layer…"))).on_hover_text(tr("GeoJSON, KML, KMZ, Shapefile or GPX")).clicked() {
                    cmds.push("app.open_reference");
                    ui.close();
                }
                if ui.button(icons::with("route", tr("Your GPS traces…"))).on_hover_text(tr("Your traces on OpenStreetMap: open one as a reference layer")).clicked() {
                    cmds.push("app.gpx_mine");
                    ui.close();
                }
                if ui.button(icons::with("footprints", tr("GPS traces in view"))).on_hover_text(tr("Every public trace on OpenStreetMap in the view, together as one reference layer")).clicked() {
                    cmds.push("app.gpx_area");
                    ui.close();
                }
            }) {
                for (i, r) in editor.references().iter().enumerate() {
                    let tip = crate::i18n::trn("{n} feature", "{n} features", r.data.features.len());
                    let o = self.row(ui, Kind::Reference, i, "map", &r.name, r.visible, false, &tip, None);
                    if o.fit {
                        self.zoom_to = Some(r.data.bbox());
                    }
                    if o.toggle {
                        calls.push(ActionCall::new("reference.set_visible", json!({ "index": i, "visible": !r.visible })));
                    }
                    if let Some(name) = o.rename {
                        calls.push(ActionCall::new("reference.rename", json!({ "index": i, "name": name })));
                    }
                    if o.delete {
                        calls.push(ActionCall::new("reference.close", json!({ "index": i })));
                    }
                    if o.convert {
                        calls.push(ActionCall::new("reference.to_data", json!({ "index": i })));
                    }
                    // A Tasking Manager task's boundary: which task, and its page.
                    if let Some(t) = &r.task {
                        ui.indent(("tm_task", i), |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(crate::theme::hint(trf("Task {tasks} of Tasking Manager project #{project}", &[("tasks", &t.task_list()), ("project", &t.project)])));
                                if let Some(page) = t.page()
                                    && ui.small_button(icons::icon("external-link")).on_hover_text(tr("The project's tasks in the Tasking Manager: lock, mark as mapped or validate them there")).clicked()
                                {
                                    ui.ctx().open_url(egui::OpenUrl::new_tab(page));
                                }
                            });
                        });
                    }
                    // Points with properties (e.g. surfaces an AI suggests):
                    // a click opens "copy a property to the ways nearby".
                    let mut props: Vec<&str> = r
                        .data
                        .features
                        .iter()
                        .filter(|f| f.parts.iter().any(|g| matches!(g, mapache_io::vector::Geometry::Point(_))))
                        .flat_map(|f| f.properties.iter().map(|(k, _)| k.as_str()))
                        .collect();
                    props.sort_unstable();
                    props.dedup();
                    if o.clicked && !props.is_empty() {
                        self.transfer_open = if self.transfer_open == Some(i) { None } else { Some(i) };
                    }
                    if self.transfer_open == Some(i) && !props.is_empty() {
                        let (prop, query, meters, overwrite) = &mut self.transfer;
                        if !props.contains(&prop.as_str()) {
                            *prop = props.iter().find(|p| **p == "surface").unwrap_or(&props[0]).to_string();
                        }
                        ui.indent(("transfer", i), |ui| {
                            ui.label(crate::theme::hint(tr("Copy a property of its points to the ways nearby (most common value)")));
                            egui::ComboBox::from_id_salt(("transfer_prop", i)).selected_text(prop.as_str()).show_ui(ui, |ui| {
                                for p in &props {
                                    ui.selectable_value(prop, p.to_string(), *p);
                                }
                            });
                            ui.horizontal(|ui| {
                                ui.label(crate::theme::hint(tr("to")));
                                ui.add(egui::TextEdit::singleline(query).desired_width(130.0).font(egui::TextStyle::Monospace));
                            });
                            ui.horizontal(|ui| {
                                ui.add(egui::DragValue::new(meters).range(0.5..=100.0).speed(0.5).suffix(" m"));
                                ui.checkbox(overwrite, tr("replace values"));
                            });
                            if ui.button(icons::with("arrow-right-left", tr("Copy to the ways"))).clicked() {
                                calls.push(ActionCall::new("reference.transfer_tag", json!({ "layer": i, "property": prop, "match": query, "meters": meters, "overwrite": overwrite })));
                            }
                        });
                    }
                }
            }
            // Imagery: listed top to bottom like the others (top = drawn last).
            let n = imagery.layers.len();
            let mut delete = None;
            let mut add_custom = None;
            let mut ask_offsets = None;
            let imagery_n = imagery.layers.len();
            if section_header(ui, tr("Imagery"), tr("Add imagery"), Some(imagery_n), |ui| {
                for s in imagery::builtin() {
                    if ui.button(icons::with("image", &s.name)).clicked() {
                        imagery.add(s);
                        ui.close();
                    }
                }
                // The user's own, added by their address.
                let (mut forget, mut edit) = (None, None);
                for (i, c) in imagery.custom.iter().enumerate() {
                    ui.horizontal(|ui| {
                        if ui.button(icons::with("image", &c.name)).on_hover_text(&c.url).clicked() {
                            add_custom = Some(i);
                        }
                        if crate::theme::icon_button(ui, "pencil").on_hover_text(tr("Edit this imagery")).clicked() {
                            edit = Some(i);
                        }
                        if crate::theme::icon_button(ui, "trash-2").on_hover_text(tr("Forget this imagery")).clicked() {
                            forget = Some(i);
                        }
                    });
                }
                if let Some(i) = forget {
                    imagery.forget_custom(i);
                }
                if let Some(i) = edit {
                    imagery.edit_custom(i);
                    ui.close();
                }
                if add_custom.is_some() {
                    ui.close();
                }
                ui.separator();
                if ui.button(icons::with("library", tr("Imagery for this area…"))).on_hover_text(tr("Aerial photos and maps from the editor-layer-index")).clicked() {
                    imagery.browser.open = true;
                    ui.close();
                }
                if ui.button(icons::with("link", tr("From an address…"))).on_hover_text(tr("Tiles or a WMS of your own, by their address")).clicked() {
                    imagery.address.open = true;
                    ui.close();
                }
            }) {
                for i in (0..n).rev() {
                    let (name, visible, mut opacity) = {
                        let l = &imagery.layers[i];
                        (l.name.clone(), l.visible, l.opacity)
                    };
                    let tip = trf("{name} · click to adjust the offset", &[("name", &imagery.layers[i].source.name)]);
                    // One of the user's own sources: its menu can edit it.
                    let source_id = imagery.layers[i].source.id.clone();
                    let saved = imagery.custom.iter().position(|c| imagery::Source::custom(c).id == source_id);
                    self.row_editable = saved.is_some();
                    let o = self.row(ui, Kind::Imagery, i, "image", &name, visible, false, &tip, Some(&mut opacity));
                    self.row_editable = false;
                    if let (true, Some(s)) = (o.edit, saved) {
                        imagery.edit_custom(s);
                    }
                    let l = &mut imagery.layers[i];
                    l.opacity = opacity;
                    if o.clicked {
                        self.offset_open = if self.offset_open == Some(i) { None } else { Some(i) };
                    }
                    if self.offset_open == Some(i) || l.offset != [0.0, 0.0] {
                        ui.horizontal(|ui| {
                            ui.add_space(crate::theme::space::XL + crate::theme::space::L);
                            ui.label(RichText::new(icons::icon("move")).weak()).on_hover_text(tr("Offset: shift the imagery to line it up with GPS traces or other imagery"));
                            ui.add(egui::DragValue::new(&mut l.offset[0]).speed(0.1).suffix(" m E").range(-500.0..=500.0));
                            ui.add(egui::DragValue::new(&mut l.offset[1]).speed(0.1).suffix(" m N").range(-500.0..=500.0));
                            if l.offset != [0.0, 0.0] && ui.small_button(icons::icon("rotate-ccw")).on_hover_text(tr("No offset")).clicked() {
                                l.offset = [0.0, 0.0];
                            }
                            if ui.small_button(icons::icon("users")).on_hover_text(tr("Offsets others measured for this imagery near here (Imagery Offset Database)")).clicked() {
                                ask_offsets = Some(i);
                            }
                        });
                    }
                    if o.toggle {
                        l.visible = !l.visible;
                    }
                    if let Some(name) = o.rename {
                        l.name = name;
                    }
                    if o.delete {
                        delete = Some(i);
                    }
                }
                if let Some(e) = &imagery.last_error {
                    let c = crate::theme::warning(ui);
                    ui.label(RichText::new(crate::i18n::tr_msg(e)).small().color(c));
                }
            }
            if let Some(i) = delete {
                imagery.layers.remove(i);
            }
            if let Some(i) = ask_offsets {
                imagery.ask_offsets(i, ui.ctx());
            }
            if let Some(c) = add_custom.and_then(|i| imagery.custom.get(i)) {
                let s = std::sync::Arc::new(imagery::Source::custom(c));
                imagery.add(s);
            }

            // Street photos and notes: one layer per source.
            let Overlays { photos, notes, scale, notes_server, me } = overlays;
            let n = photos.layers.len() + notes.added as usize;
            let (mut toggle_photo, mut remove_photo) = (None, None);
            if section_header(ui, tr("Photos and notes"), tr("Add photos or notes"), Some(n), |ui| {
                if ui.button(icons::with("camera", tr("Panoramax photos"))).on_hover_text(tr("Street-level photos from Panoramax, shown when zoomed in")).clicked() {
                    cmds.push("app.add_panoramax");
                    ui.close();
                }
                if ui.button(icons::with("camera", tr("Mapillary photos"))).on_hover_text(tr("Street-level photos from Mapillary (needs a client token, Settings → Map)")).clicked() {
                    cmds.push("app.add_mapillary");
                    ui.close();
                }
                if ui.button(icons::with("folder-open", tr("Your photos…"))).on_hover_text(tr("Geotagged photos (JPEG) from a folder, placed by their GPS position")).clicked() {
                    cmds.push("app.add_photo_folder");
                    ui.close();
                }
                ui.separator();
                if ui.button(icons::with("message-square", tr("OSM notes"))).on_hover_text(tr("The notes of the area: read, comment, resolve")).clicked() {
                    cmds.push("app.add_notes");
                    ui.close();
                }
            }) {
                for (i, &(source, visible)) in photos.layers.iter().enumerate() {
                    let tip = if source == crate::photos::Source::Local {
                        crate::i18n::trnf("{n} photo from {dirs}", "{n} photos from {dirs}", photos.local.len(), &[("dirs", &photos.local_dirs.iter().map(|d| d.display().to_string()).collect::<Vec<_>>().join(", "))])
                    } else if source == crate::photos::Source::Mapillary && photos.mapillary_token.trim().is_empty() {
                        tr("Needs a client token (Settings → Map)").to_string()
                    } else if scale > source.max_scale() {
                        trf("Zoom in (under {scale} m/pt) to see them", &[("scale", &source.max_scale())])
                    } else {
                        trf("Street-level photos from {source}", &[("source", &source.name())])
                    };
                    let o = self.row(ui, Kind::Photos, i, if source == crate::photos::Source::Local { "folder-open" } else { "camera" }, tr(source.name()), visible, false, &tip, None);
                    if o.toggle {
                        toggle_photo = Some((source, !visible));
                    }
                    if o.delete {
                        remove_photo = Some(source);
                    }
                }
                if notes.added {
                    let tip = if scale > crate::notes_ui::MAX_SCALE { tr("Zoom in to see notes").to_string() } else { trf("Notes from {server}", &[("server", &notes_server)]) };
                    let o = self.row(ui, Kind::Notes, 0, "message-square", tr("OSM notes"), notes.enabled, false, &tip, None);
                    if o.toggle {
                        notes.enabled = !notes.enabled;
                    }
                    if o.delete {
                        notes.added = false;
                        notes.enabled = false;
                    }
                    self.notes_tree(ui, notes, me.as_deref());
                }
            }
            if let Some((source, on)) = toggle_photo {
                photos.set_visible(source, on);
            }
            if let Some(source) = remove_photo {
                photos.remove(source);
            }
        });
    }

    /// The notes of the area under their layer, as a data layer's
    /// relations: three foldable groups (the user's own, open, resolved),
    /// each listing its notes. A click opens one and zooms the map to it;
    /// pointing at one lights its pin on the map.
    fn notes_tree(&mut self, ui: &mut egui::Ui, notes: &mut crate::notes_ui::Notes, me: Option<&str>) {
        self.note_hover = None;
        if !notes.enabled || notes.notes.is_empty() {
            return;
        }
        // Theirs: they opened it.
        let mine = |n: &mapache_io::notes::Note| me.is_some_and(|u| n.comments.first().is_some_and(|c| c.action == "opened" && c.user == u));
        let mut groups: [(NoteGroup, &str, String, Vec<usize>); 3] = [
            (NoteGroup::Mine, "user-round", tr("My notes").to_string(), Vec::new()),
            // TRANSLATORS: notes not resolved yet (a group in the layer list).
            (NoteGroup::Open, "message-square", crate::i18n::trc("notes", "Open").to_string(), Vec::new()),
            // TRANSLATORS: notes resolved (a group in the layer list).
            (NoteGroup::Resolved, "message-square-check", crate::i18n::trc("notes", "Resolved").to_string(), Vec::new()),
        ];
        for (i, n) in notes.notes.iter().enumerate() {
            let g = if mine(n) { 0 } else if n.open { 1 } else { 2 };
            groups[g].3.push(i);
        }
        let plain = |ui: &mut egui::Ui, t: RichText| ui.add(egui::Label::new(t).selectable(false));
        let open_color = Color32::from_rgb(0xe0, 0x45, 0x45);
        let resolved_color = Color32::from_rgb(0x4c, 0xb8, 0x5e);
        for (group, icon, title, rows) in groups {
            if rows.is_empty() {
                continue;
            }
            // The group's row: unfold to list its notes.
            let open = self.notes_open.contains(&group);
            let (rect, resp) = crate::theme::row(ui, ROW_H, false);
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(Vec2::new(crate::theme::space::S, 0.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
            child.spacing_mut().item_spacing.x = 6.0;
            child.add_space(crate::theme::space::L);
            plain(&mut child, RichText::new(icons::icon(if open { "chevron-down" } else { "chevron-right" })).weak().size(crate::theme::size::ROW_ICON));
            // Open and resolved: the status, in the pins' colours, on the
            // group (its notes don't repeat it).
            let icon = RichText::new(icons::icon(icon));
            plain(&mut child, match group {
                NoteGroup::Mine => icon.weak(),
                NoteGroup::Open => icon.color(open_color),
                NoteGroup::Resolved => icon.color(resolved_color),
            });
            plain(&mut child, RichText::new(&title));
            plain(&mut child, crate::theme::hint(rows.len().to_string()));
            if resp.clicked() {
                if open {
                    self.notes_open.remove(&group);
                } else {
                    self.notes_open.insert(group);
                }
            }
            if !open {
                continue;
            }
            crate::theme::virtual_rows(ui, ROW_H, rows.len(), |ui, k| {
                let n = &notes.notes[rows[k]];
                let selected = notes.open == Some(n.id);
                let (rect, resp) = crate::theme::row(ui, ROW_H, selected);
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(Vec2::new(crate::theme::space::S, 0.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
                child.spacing_mut().item_spacing.x = 6.0;
                if selected {
                    crate::theme::on_accent(&mut child);
                }
                // Under the group's icon, then its title (as its row: the
                // margin, the chevron).
                child.add_space(crate::theme::space::L + crate::theme::size::ROW_ICON + 6.0);
                // My notes mix both: each says whether it's open or
                // resolved, in the colors of the pins on the map.
                if group == NoteGroup::Mine {
                    let (status, color) = if n.open { ("message-square", open_color) } else { ("message-square-check", resolved_color) };
                    plain(&mut child, RichText::new(icons::icon(status)).color(color));
                } else {
                    child.add_space(crate::theme::size::ICON + 6.0);
                }
                // What it says (its first comment's first line), then its number.
                let text = n.comments.first().map(|c| c.text.lines().next().unwrap_or("").trim().to_string()).filter(|t| !t.is_empty()).unwrap_or_else(|| trf("Note {id}", &[("id", &n.id)]));
                let mut job = egui::text::LayoutJob::default();
                let font = egui::TextStyle::Body.resolve(child.style());
                job.append(&text, 0.0, egui::TextFormat::simple(font.clone(), child.visuals().text_color()));
                job.append(&format!("#{}", n.id), 6.0, egui::TextFormat::simple(font, child.visuals().weak_text_color()));
                child.add(egui::Label::new(job).truncate().selectable(false));
                if resp.hovered() {
                    self.note_hover = Some(n.id);
                }
                let resp = resp.on_hover_text(format!("{text}\n{}", tr("Click: open it and zoom the map to it")));
                if resp.clicked() {
                    notes.open = Some(n.id);
                    notes.new_at = None;
                    // Close enough to tell the street and the building.
                    let d = 0.0006;
                    self.zoom_to = Some(mapache_core::BBox::from_degrees(n.at.lat() - d, n.at.lon() - d, n.at.lat() + d, n.at.lon() + d));
                }
            });
        }
    }

    /// One Outliner row.
    #[allow(clippy::too_many_arguments)]
    /// A data layer's relations, as a foldable sublayer under it: click
    /// selects one (activating the layer), double-click also frames it.
    fn relations(&mut self, ui: &mut egui::Ui, editor: &Editor, index: usize, active: bool, calls: &mut Vec<ActionCall>, cmds: &mut Vec<&'static str>) {
        let l = &editor.layers()[index];
        let ds = &l.ds;
        let lang = crate::i18n::current();
        let fresh = self.rels_cache.get(&l.uid).is_some_and(|c| c.generation == ds.generation() && c.lang == lang);
        if !fresh {
            let mut rows: Vec<RelRow> = ds
                .relation_indices()
                .filter(|&r| ds.is_live(mapache_core::Prim::Relation(r)))
                .map(|r| {
                    let p = mapache_core::Prim::Relation(r);
                    let kind = crate::props::relation_kind(editor, ds, p);
                    let name = ds.label(p);
                    let icon = icons::relation(ds, p);
                    let key = format!("{name} {kind}");
                    let missing = ds.members_to_download(r).0.len();
                    RelRow { rel: r, icon, name, kind, key, missing }
                })
                .collect();
            rows.sort_by(|a, b| a.key.cmp(&b.key));
            let at: rustc_hash::FxHashMap<mapache_core::RelIdx, usize> = rows.iter().enumerate().map(|(i, r)| (r.rel, i)).collect();
            let mut children: Vec<Vec<usize>> = vec![Vec::new(); rows.len()];
            let mut has_parent = vec![false; rows.len()];
            for (i, row) in rows.iter().enumerate() {
                for m in &ds.relation(row.rel).members {
                    if let mapache_core::Prim::Relation(c) = m.prim {
                        if let Some(&j) = at.get(&c) {
                            if j != i && !children[i].contains(&j) {
                                children[i].push(j);
                                has_parent[j] = true;
                            }
                        }
                    }
                }
            }
            let mut roots: Vec<usize> = (0..rows.len()).filter(|&i| !has_parent[i]).collect();
            // Relations only reachable through a cycle go at the top too.
            let mut seen = vec![false; rows.len()];
            let mut stack = roots.clone();
            while let Some(i) = stack.pop() {
                if !std::mem::replace(&mut seen[i], true) {
                    stack.extend(children[i].iter().copied());
                }
            }
            roots.extend((0..rows.len()).filter(|&i| !seen[i]));
            roots.sort_unstable();
            self.rels_cache.insert(l.uid, RelTree { generation: ds.generation(), lang, rows, children, roots });
        }
        let tree = &self.rels_cache[&l.uid];
        let rows = &tree.rows;
        if rows.is_empty() {
            return;
        }
        // The sublayer row: unfold to list them.
        let open = self.rels_open.contains(&l.uid);
        let (rect, resp) = crate::theme::row(ui, ROW_H, false);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(Vec2::new(crate::theme::space::S, 0.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
        child.spacing_mut().item_spacing.x = 6.0;
        child.add_space(crate::theme::space::L);
        // Plain text: selectable labels would take the pointer from the row.
        let plain = |ui: &mut egui::Ui, t: RichText| ui.add(egui::Label::new(t).selectable(false));
        plain(&mut child, RichText::new(icons::icon(if open { "chevron-down" } else { "chevron-right" })).weak().size(crate::theme::size::ROW_ICON));
        plain(&mut child, RichText::new(icons::icon("network")).weak());
        plain(&mut child, RichText::new(tr("Relations")));
        plain(&mut child, crate::theme::hint(rows.len().to_string()));
        if resp.on_hover_text(tr("This layer's relations")).clicked() {
            if open {
                self.rels_open.remove(&l.uid);
            } else {
                self.rels_open.insert(l.uid);
            }
        }
        if !open {
            return;
        }
        let indent = crate::theme::space::XL + crate::theme::space::L;
        if rows.len() > 12 {
            ui.horizontal(|ui| {
                ui.add_space(indent);
                ui.add(egui::TextEdit::singleline(&mut self.rels_filter).hint_text(icons::with("search", tr("Filter relations"))).desired_width(ui.available_width()));
            });
        }
        let q = crate::i18n::Search::new(&self.rels_filter);
        // What to show: (row, depth, has children, unfolded). Filtering
        // lists the matches flat; otherwise the tree, as far as unfolded.
        let mut shown: Vec<(usize, usize, bool, bool)> = Vec::new();
        if !q.is_empty() {
            shown.extend((0..rows.len()).filter(|&i| q.finds(&rows[i].key)).map(|i| (i, 0, false, false)));
        } else {
            let mut stack: Vec<(usize, usize, Vec<usize>)> = tree.roots.iter().rev().map(|&i| (i, 0, Vec::new())).collect();
            while let Some((i, depth, path)) = stack.pop() {
                let kids: Vec<usize> = tree.children[i].iter().copied().filter(|c| !path.contains(c) && *c != i).collect();
                let unfolded = self.rels_unfolded.contains(&(l.uid, rows[i].rel));
                shown.push((i, depth, !kids.is_empty(), unfolded));
                if unfolded && depth < 8 {
                    let mut p = path.clone();
                    p.push(i);
                    stack.extend(kids.iter().rev().map(|&c| (c, depth + 1, p.clone())));
                }
            }
        }
        if shown.is_empty() {
            ui.horizontal(|ui| {
                ui.add_space(indent);
                ui.label(crate::theme::hint(tr("No relation matches")));
            });
            return;
        }
        let selection = if active { l.selection.as_slice() } else { &[] };
        let only = editor.view.filters.only.clone();
        // Where the layer's data came from (the right-click menu opens
        // relations there).
        let web = l.server().map_or_else(|| editor.download_server.web.clone(), |w| w.to_string());
        let mut hover = None;
        let mut fold: Option<mapache_core::RelIdx> = None;
        crate::theme::virtual_rows(ui, ROW_H, shown.len(), |ui, k| {
            let (i, depth, has_kids, unfolded) = shown[k];
            let row = &rows[i];
            let p = mapache_core::Prim::Relation(row.rel);
            let selected = selection.contains(&p);
            let (rect, resp) = crate::theme::row(ui, ROW_H, selected);
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(Vec2::new(crate::theme::space::S, 0.0))).layout(egui::Layout::right_to_left(egui::Align::Center)));
            child.spacing_mut().item_spacing.x = 6.0;
            if selected {
                crate::theme::on_accent(&mut child);
            }
            // Show only this one (again: everything).
            let id = ds.osm_id(p);
            let solo = only == [id] && active;
            let icon = RichText::new(icons::icon("focus")).size(crate::theme::size::ROW_ICON);
            let icon = if solo { icon.color(child.visuals().selection.stroke.color) } else { icon.weak() };
            let b = child.add(egui::Button::new(icon).frame(false)).on_hover_text(if solo { tr("Show everything again") } else { tr("Show only this relation") });
            if b.clicked() {
                if !active {
                    calls.push(ActionCall::new("layer.activate", json!({ "index": index })));
                }
                calls.push(ActionCall::new("filter.only", if solo { json!({}) } else { json!({ "id": id.to_string() }) }));
            }
            // Not whole: how many members are missing, a click fetches them.
            if row.missing > 0 {
                // On the selected row's accent, in its ink.
                let color = if selected { child.visuals().selection.stroke.color } else { crate::theme::warning(&child) };
                let text = RichText::new(icons::with("cloud-download", &row.missing.to_string())).size(crate::theme::size::SMALL).color(color);
                let tip = crate::i18n::trn("{n} member not downloaded: download it (ways with their nodes; a route master's routes whole)", "{n} members not downloaded: download them (ways with their nodes; a route master's routes whole)", row.missing);
                if child.add(egui::Button::new(text).frame(false)).on_hover_text(tip).clicked() {
                    if !active {
                        calls.push(ActionCall::new("layer.activate", json!({ "index": index })));
                    }
                    calls.push(ActionCall::new("relation.download_members", json!({ "ids": [id.to_string()] })));
                }
            }
            let mut child = child.new_child(egui::UiBuilder::new().max_rect(child.available_rect_before_wrap()).layout(egui::Layout::left_to_right(egui::Align::Center)));
            child.spacing_mut().item_spacing.x = 6.0;
            // Indented by depth; a chevron folds the member relations.
            child.add_space(indent - crate::theme::space::L - crate::theme::space::S + depth as f32 * crate::theme::space::L);
            let chevron = RichText::new(icons::icon(if unfolded { "chevron-down" } else { "chevron-right" })).size(crate::theme::size::ROW_ICON).weak();
            if has_kids {
                let n = tree.children[i].len();
                let tip = crate::i18n::trn("{n} member relation", "{n} member relations", n);
                if child.add(egui::Button::new(chevron).frame(false)).on_hover_text(tip).clicked() {
                    fold = Some(row.rel);
                }
            } else {
                child.add_space(crate::theme::size::ROW_ICON);
            }
            child.add(egui::Label::new(RichText::new(icons::icon(row.icon)).weak().size(crate::theme::size::ROW_ICON)).selectable(false));
            // The name, then its kind dimmed (cut first when narrow).
            let mut job = egui::text::LayoutJob::default();
            let font = egui::TextStyle::Body.resolve(child.style());
            job.append(&row.name, 0.0, egui::TextFormat::simple(font.clone(), child.visuals().text_color()));
            job.append(&row.kind, 6.0, egui::TextFormat::simple(font, child.visuals().weak_text_color()));
            child.add(egui::Label::new(job).truncate().selectable(false));
            if resp.hovered() && active {
                hover = Some(p);
            }
            let resp = resp.on_hover_text(format!("{} · {}\n{}", row.name, row.kind, tr("Click: select · double-click: select and frame")));
            if let Some(c) = crate::object_menu::show(&resp, ds, &web, p) {
                if !active {
                    calls.push(ActionCall::new("layer.activate", json!({ "index": index })));
                }
                calls.push(c);
            }
            if resp.clicked() || resp.double_clicked() {
                if !active {
                    calls.push(ActionCall::new("layer.activate", json!({ "index": index })));
                }
                calls.push(ActionCall::new("selection.set", json!({ "ids": [ds.osm_id(p).to_string()] })));
                if resp.double_clicked() {
                    cmds.push("view.zoom_selection");
                }
            }
        });
        if let Some(p) = hover {
            self.hover = vec![p];
        }
        if let Some(r) = fold {
            let key = (l.uid, r);
            if !self.rels_unfolded.remove(&key) {
                self.rels_unfolded.insert(key);
            }
        }
    }

    fn row(
        &mut self,
        ui: &mut egui::Ui,
        kind: Kind,
        index: usize,
        icon: &str,
        name: &str,
        visible: bool,
        active: bool,
        tip: &str,
        opacity: Option<&mut f32>,
    ) -> RowOut {
        let mut out = RowOut::default();
        let width = ui.available_width();
        let (rect, resp) = crate::theme::row_sized(ui, Vec2::new(width, ROW_H), active, false);
        let visuals = ui.visuals().clone();
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(Vec2::new(crate::theme::space::S, 0.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
        let ui = &mut child;
        ui.spacing_mut().item_spacing.x = 6.0;
        if active {
            crate::theme::on_accent(ui);
        }
        let eye = ui
            .add(egui::Button::new(RichText::new(icons::icon(if visible { "eye" } else { "eye-off" })).size(crate::theme::size::ROW_ICON)).frame(false))
            .on_hover_text(if visible { "Hide" } else { "Show" });
        out.toggle = eye.clicked();
        let ink = visuals.selection.stroke.color;
        let dim = match (active, visible) {
            (true, true) => ink,
            (true, false) => ink.gamma_multiply(0.6),
            (false, true) => visuals.text_color(),
            (false, false) => visuals.weak_text_color(),
        };
        ui.add(egui::Label::new(RichText::new(icons::icon(icon)).color(dim)).selectable(false));

        // Controls on the right get their space first; the name takes the rest.
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let del = ui
                .add(egui::Button::new(RichText::new(icons::icon("trash-2")).size(crate::theme::size::ROW_ICON)).frame(false))
                .on_hover_text(tr("Delete"));
            out.delete |= del.clicked();
            // Reference layers: frame them on the map.
            if kind == Kind::Reference {
                let fit = ui.add(egui::Button::new(RichText::new(icons::icon("scan")).size(crate::theme::size::ROW_ICON)).frame(false)).on_hover_text(tr("Zoom to the layer"));
                out.fit |= fit.clicked();
            }
            // Opacity only while the pointer is on the row (or when it's
            // not 100%), so the name has room the rest of the time.
            let opacity = opacity.filter(|op| **op < 1.0 || ui.rect_contains_pointer(rect));
            if let Some(op) = opacity {
                let mut pct = (*op * 100.0).round();
                ui.add(egui::DragValue::new(&mut pct).range(0.0..=100.0).suffix("%").speed(1.0))
                    .on_hover_text(tr("Opacity"));
                *op = pct / 100.0;
            }
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let editing = matches!(&self.renaming, Some((k, i, _, _)) if *k == kind && *i == index);
                if editing {
                    let Some((_, _, text, focused)) = &mut self.renaming else { unreachable!() };
                    let r = ui
                        .scope(|ui| {
                            crate::theme::text_selection(ui);
                            ui.add(egui::TextEdit::singleline(text).desired_width(ui.available_width()))
                        })
                        .inner;
                    if !*focused {
                        r.request_focus();
                        *focused = true;
                    }
                    let (enter, esc) = ui.input(|i| (i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Escape)));
                    if esc {
                        self.renaming = None;
                    } else if enter || r.lost_focus() {
                        out.rename = Some(text.trim().to_string()).filter(|t| !t.is_empty() && t != name);
                        self.renaming = None;
                    }
                } else {
                    let label = ui.add(egui::Label::new(RichText::new(name).color(dim)).truncate().sense(Sense::click()));
                    // The whole name first: the row may cut it.
                    let label = label.on_hover_text(if tip.is_empty() { name.to_string() } else { format!("{name}\n{tip}") });
                    let fixed_name = matches!(kind, Kind::Photos | Kind::Notes);
                    if (label.double_clicked() || resp.double_clicked()) && !fixed_name {
                        self.renaming = Some((kind, index, name.to_string(), false));
                    } else if label.clicked() {
                        out.clicked = true;
                    }
                }
            });
        });
        out.clicked |= resp.clicked();
        resp.context_menu(|ui| {
            if !matches!(kind, Kind::Photos | Kind::Notes) && ui.button(icons::with("pencil", tr("Rename"))).clicked() {
                self.renaming = Some((kind, index, name.to_string(), false));
                ui.close();
            }
            if ui.button(icons::with(if visible { "eye-off" } else { "eye" }, if visible { tr("Hide") } else { tr("Show") })).clicked() {
                out.toggle = true;
                ui.close();
            }
            if kind == Kind::Reference && ui.button(icons::with("file-input", tr("Convert to data"))).on_hover_text(tr("Its lines, areas and points into the data layer (simplified), to tag and upload; only from sources whose license allows it in OSM")).clicked() {
                out.convert = true;
                ui.close();
            }
            if kind == Kind::Imagery && self.row_editable && ui.button(icons::with("pencil", tr("Edit source…"))).clicked() {
                out.edit = true;
                ui.close();
            }
            if kind == Kind::Data && !active && ui.button(icons::with("merge", tr("Merge into the active layer"))).on_hover_text(tr("Its data and edits join the active layer, and this one goes")).clicked() {
                out.merge = true;
                ui.close();
            }
            ui.separator();
            if ui.button(icons::with("trash-2", tr("Delete"))).clicked() {
                out.delete = true;
                ui.close();
            }
        });
        out
    }

    fn confirm_dialog(&mut self, ctx: &egui::Context, editor: &Editor, calls: &mut Vec<ActionCall>) {
        let Some(i) = self.confirm_delete else { return };
        let Some(layer) = editor.layers().get(i) else {
            self.confirm_delete = None;
            return;
        };
        let title = trf("Delete “{name}”?", &[("name", &layer.name)]);
        match crate::theme::confirm(ctx, "delete_layer", &title, &icons::with("trash-2", tr("Delete")), true, |ui| {
            ui.label(tr("It has unsaved changes that will be lost."));
        }) {
            Some(true) => {
                calls.push(ActionCall::new("layer.close", json!({ "index": i })));
                self.confirm_delete = None;
            }
            Some(false) => self.confirm_delete = None,
            None => {}
        }
    }
}

/// A group of layers: a section bar as the selected object's panel has
/// (theme::collapsible_with: chevron, title, how many, folding kept in
/// the settings) with a + menu at the right of what can be added to it.
/// Whether it's open: the caller draws the layers.
fn section_header(ui: &mut egui::Ui, title: &str, add_tip: &str, count: Option<usize>, add: impl FnOnce(&mut egui::Ui)) -> bool {
    crate::theme::collapsible_with(ui, &format!("layers.{title}"), title, count, true, |ui| {
        let button = egui::Button::new(RichText::new(icons::icon("plus")).size(crate::theme::size::ROW_ICON)).frame(false);
        egui::containers::menu::MenuButton::from_button(button).ui(ui, add).0.on_hover_text(add_tip);
    })
}


/// Problems in what was created or modified, refreshed while editing.
/// Click selects and frames the objects; Fix applies the suggestion.
fn issues_tab(ui: &mut egui::Ui, editor: &Editor, calls: &mut Vec<ActionCall>, cmds: &mut Vec<&'static str>) {
    // Rule files in use, and getting JOSM's.
    let sets = mapache_validator::rule_sets();
    crate::theme::panel_title(ui, tr("Issues"), |_| {});
    // Rule sets in use, with the button to get JOSM's on the same line.
    let n: usize = sets.iter().map(|s| s.len()).sum();
    ui.horizontal_wrapped(|ui| {
        ui.label(crate::theme::hint(if sets.is_empty() { tr("Built-in checks").to_string() } else { crate::i18n::trnf("Built-in + {n} rule from {files}", "Built-in + {n} rules from {files}", n, &[("files", &crate::i18n::trn("{n} file", "{n} files", sets.len()))]) }));
        if sets.is_empty() && ui.small_button(icons::with("download", tr("JOSM rules"))).on_hover_text(tr("Download JOSM's tag-checker rules (about 500 checks; GPL, from the JOSM project)")).clicked() {
            cmds.push("app.josm_rules");
        }
    });
    let Some(l) = editor.layer() else {
        ui.label(RichText::new(tr("No data")).weak());
        return;
    };
    let issues = editor.issues();
    // Warnings and notes set aside: how many, and bring them back.
    let ignored_line = |ui: &mut egui::Ui, calls: &mut Vec<ActionCall>| {
        if editor.ignored.is_empty() {
            return;
        }
        ui.horizontal_wrapped(|ui| {
            let n = editor.ignored_hidden;
            ui.label(crate::theme::hint(crate::i18n::trn("{n} ignored here", "{n} ignored here", n)));
            if ui.small_button(icons::with("eye", tr("Show them again"))).on_hover_text(trf("Empty the ignore list ({n} kept)", &[("n", &editor.ignored.len())])).clicked() {
                calls.push(ActionCall::new("issue.unignore", json!({})));
            }
        });
    };
    if issues.is_empty() {
        ui.label(RichText::new(icons::with("circle-check", tr("No problems in your changes"))).weak());
        ignored_line(ui, calls);
        return;
    }
    let count = |s| issues.iter().filter(|i| i.severity == s).count();
    let parts: Vec<String> = [
        (Severity::Error, crate::i18n::trn("{n} error", "{n} errors", count(Severity::Error))),
        (Severity::Warning, crate::i18n::trn("{n} warning", "{n} warnings", count(Severity::Warning))),
        (Severity::Info, crate::i18n::trn("{n} note", "{n} notes", count(Severity::Info))),
    ]
    .into_iter()
    .filter(|(s, _)| count(*s) > 0)
    .map(|(_, text)| text)
    .collect();
    ui.label(crate::theme::hint(parts.join(" · ")));
    ignored_line(ui, calls);
    ui.add_space(crate::theme::space::S);
    let selected = &l.selection;
    // Ontology packs' issues ("Pack: …") in a folding group per pack,
    // after the rest; each keeps its index for Fix and Ignore.
    let pack_of = |i: &mapache_validator::Issue| -> Option<String> { i.code.starts_with("onto_").then(|| i.message.split_once(": ").map(|(p, _)| p.to_string())).flatten() };
    let mut order: Vec<Option<usize>> = Vec::new();
    let mut groups: std::collections::BTreeMap<String, Vec<usize>> = Default::default();
    for (idx, issue) in issues.iter().enumerate() {
        match pack_of(issue) {
            Some(p) => groups.entry(p).or_default().push(idx),
            None => order.push(Some(idx)),
        }
    }
    let mut heads: Vec<(String, usize)> = Vec::new();
    for (pack, idxs) in groups {
        order.push(None);
        heads.push((pack, idxs.len()));
        order.extend(idxs.into_iter().map(Some));
    }
    egui::ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
        let mut heads = heads.into_iter();
        let mut group: Option<String> = None;
        let mut open = true;
        for entry in order {
            let Some(idx) = entry else {
                let (pack, n) = heads.next().expect("a head per group");
                open = crate::theme::collapsible_with(ui, &format!("issues.pack.{pack}"), pack.clone(), Some(n), true, |_| {});
                group = Some(pack);
                continue;
            };
            if !open {
                continue;
            }
            let issue = &issues[idx];
            let on = !issue.prims.is_empty() && issue.prims.iter().all(|p| selected.contains(p));
            let ids: Vec<String> = l.ds.id_strings(issue.prims.iter().copied());
            let (rect, resp) = crate::theme::row_sized(ui, Vec2::new(ui.available_width(), 38.0), on, true);
            let painter = ui.painter_at(rect);
            let (sev_icon, color) = crate::theme::severity(ui, issue.severity);
            painter.text(
                rect.left_center() + Vec2::new(6.0, 0.0),
                egui::Align2::LEFT_CENTER,
                icons::icon(sev_icon),
                egui::FontId::proportional(14.0),
                color,
            );
            // The Fix button as wide as its word needs (in any language),
            // and before it the ignore button (not for errors).
            // A choice to make says so on the button ("Choose a type…").
            let fix_text = match &issue.fix {
                Some(f) if f.action == mapache_validator::CHOOSE_TYPE => tr(&f.label).to_string(),
                _ => tr("Fix").to_string(),
            };
            let fix_w = match issue.fix {
                Some(_) => ui.painter().layout_no_wrap(fix_text.clone(), egui::FontId::proportional(crate::theme::size::BODY), Color32::WHITE).size().x + 2.0 * crate::theme::space::M + crate::theme::space::S,
                None => 0.0,
            };
            let can_ignore = issue.severity != Severity::Error;
            let ignore_w = if can_ignore { crate::theme::ROW } else { 0.0 };
            let text_x = rect.left() + 28.0;
            let text_w = rect.width() - 28.0 - fix_w - ignore_w - 4.0;
            let text_color = ui.visuals().text_color();
            let line = |text: String, font: egui::FontId, color: Color32| {
                let mut job = egui::text::LayoutJob::simple_singleline(text, font, color);
                job.wrap = egui::text::TextWrapping::truncate_at_width(text_w);
                ui.fonts_mut(|f| f.layout_job(job))
            };
            // Under its pack's head, without the pack's name again.
            let message = crate::i18n::tr_msg(&issue.message);
            let message = match &group {
                Some(pack) => message.strip_prefix(&format!("{pack}: ")).map(str::to_string).unwrap_or(message),
                None => message,
            };
            let msg = line(message, egui::FontId::proportional(12.5), text_color);
            let msg_h = msg.size().y;
            painter.galley(egui::pos2(text_x, rect.top() + 3.0), msg, text_color);
            let what = if issue.detail.is_empty() { ids.join(", ") } else { format!("{} · {}", ids.join(", "), crate::i18n::tr_msg(&issue.detail)) };
            let what = line(what, egui::FontId::proportional(11.0), ui.visuals().weak_text_color());
            painter.galley(egui::pos2(text_x, rect.top() + 4.0 + msg_h), what, text_color);
            let mut fixed = false;
            if can_ignore {
                let b = egui::Rect::from_min_size(egui::pos2(rect.right() - fix_w - ignore_w, rect.center().y - 11.0), Vec2::new(ignore_w - 2.0, 22.0));
                let r = ui.put(b, egui::Button::new(RichText::new(icons::icon("eye-off")).weak()).frame(false)).on_hover_text(tr("Ignore this one (right-click: every one like it)"));
                if r.clicked() {
                    calls.push(ActionCall::new("issue.ignore", json!({ "index": idx })));
                    fixed = true;
                }
                if r.secondary_clicked() {
                    calls.push(ActionCall::new("issue.ignore", json!({ "index": idx, "all": true })));
                    fixed = true;
                }
            }
            if let Some(fix) = &issue.fix {
                let b = egui::Rect::from_min_size(egui::pos2(rect.right() - fix_w, rect.center().y - 11.0), Vec2::new(fix_w - 4.0, 22.0));
                let r = ui.put(b, egui::Button::new(fix_text)).on_hover_text(tr(&fix.label));
                if r.clicked() {
                    calls.push(ActionCall::new("issue.fix", json!({ "index": idx })));
                    fixed = true;
                }
            }
            let full = crate::i18n::tr_msg(&issue.message);
            let resp = resp.on_hover_text(if issue.detail.is_empty() { full } else { format!("{full}\n{}", crate::i18n::tr_msg(&issue.detail)) });
            if can_ignore {
                resp.context_menu(|ui| {
                    if ui.button(icons::with("eye-off", tr("Ignore this one"))).clicked() {
                        calls.push(ActionCall::new("issue.ignore", json!({ "index": idx })));
                        ui.close();
                    }
                    if ui.button(icons::with("eye-off", tr("Ignore every one like it"))).clicked() {
                        calls.push(ActionCall::new("issue.ignore", json!({ "index": idx, "all": true })));
                        ui.close();
                    }
                });
            }
            if resp.clicked() && !fixed {
                calls.push(ActionCall::new("selection.set", json!({ "ids": ids })));
                cmds.push("view.zoom_selection");
            }
        }
    });
}

