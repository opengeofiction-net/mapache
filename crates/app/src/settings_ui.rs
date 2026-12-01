//! Settings window: sections on the left,
//! their options on the right. Changes apply at once and are saved.

use eframe::egui::{self, Color32, Event, Key, RichText, Sense, Vec2};
use mapache_editor::config::MyRule;
use mapache_editor::{ActionCall, Editor};
use serde_json::json;

use crate::icons;
use crate::keymap::{self, Keymap};
use crate::i18n::{tr, trf, trn};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Interface,
    Map,
    Keymap,
    Modules,
    Presets,
    Validation,
    Account,
}

#[derive(Default)]
pub struct SettingsWindow {
    pub open: bool,
    section: Option<Section>,
    search: String,
    /// Command waiting for a key press.
    capturing: Option<String>,
    note: Option<String>,
    /// The client id fields while edited (development, openstreetmap.org).
    mapillary: Option<String>,
    /// The address typed to add a preset pack from.
    preset_url: String,
    /// "Other…" picked for Overpass: the address field shown; and what
    /// was typed there isn't an address.
    overpass_other: bool,
    overpass_bad: bool,
    /// Instances being tried (endpoint, and its answer once in: how long
    /// it took and when its data is from, or why not).
    overpass_probes: Vec<(String, crate::loader::Pending<mapache_io::overpass::Probe>, Option<mapache_io::overpass::Probe>)>,
    /// A choice that moves to a real map (openstreetmap.org,
    /// OpenGeofiction), waiting for confirmation: the server's key and the
    /// account picked there (None: none, downloads only).
    confirm_real: Option<(String, Option<String>)>,
    /// A rule of the user's being made or edited (its position when edited).
    rule_form: Option<(Option<usize>, MyRule)>,
    /// What trying the rule on the data gave: count and ids, or why not.
    pub rule_test: Option<Result<(usize, Vec<String>), String>>,
    /// The rule file whose rules are listed, its rules (cached) and filter.
    open_set: Option<(String, Vec<mapache_validator::mapcss::RuleInfo>)>,
    rule_filter: String,
    /// Hand-written MapCSS being edited.
    custom: Option<String>,
    url: String,
    /// An icon rule being made: which points, icon, picker search.
    icon_form: Option<(String, String, String)>,
    /// Imagery keys being typed, by provider.
    imagery_keys: Option<std::collections::BTreeMap<String, String>>,
    /// The ontology catalog entry whose licence is being confirmed, the
    /// address typed to install from, and whether its licence is accepted.
    onto_confirm: Option<String>,
    onto_url: String,
    onto_accept_url: bool,
}

/// What the window asks the app to do.
pub enum Out {
    Call(ActionCall),
    App(&'static str),
    /// The keymap changed: rebind keys and menus, save.
    KeymapChanged,
    /// Whose default shortcuts: "mapache" or "josm".
    SetKeymapPreset(&'static str),
    /// Settings > Map > Mouse and trackpad: a left drag on empty map
    /// moves it.
    SetDragPans(bool),
    /// Settings > Map > Mouse and trackpad: two fingers move the map.
    SetPadPans(bool),
    LightUi(bool),
    /// The accent color (None: the default).
    SetAccent(Option<Color32>),
    /// Links' color (None: the theme's).
    SetLink(Option<Color32>),
    /// The server downloads come from and uploads go to, by its key
    /// ("dev", "live": openstreetmap.org, "ogf": OpenGeofiction).
    SetServer(String),
    /// Answer "Edit in JOSM" links (remote control) or not.
    SetRemote(bool),
    /// Interface language ("en", "es").
    SetLanguage(&'static str),
    /// Ask taginfo and the OSM wiki while tagging.
    SetTagHints(bool),
    /// The Overpass instance asked first (its endpoint; empty: the
    /// default).
    SetOverpass(String),
    /// Follow a busy Overpass instance with the other public ones.
    SetOverpassFallback(bool),
    /// Turn a module on or off.
    SetModule(String, bool),
    /// Sidewalks module: road widths by kind (only the changed ones).
    SetRoadWidths(std::collections::BTreeMap<String, f64>),
    /// Lanes module: "", "right" or "left".
    SetDrivingSide(String),
    /// Turn a check, rule file or rule on or off (validator id).
    SetCheck(String, bool),
    /// The user's rules changed.
    SetMyRules(Vec<MyRule>),
    /// Try a rule on the data (the answer goes to rule_test).
    TestRule(MyRule),
    /// Download a rule file from this address.
    RulesFromUrl(String),
    RemoveRuleFile(String),
    /// The hand-written MapCSS rules.
    SaveCustomRules(String),
    /// The style layers changed (on/off, order, removed).
    SetStyleLayers(Vec<mapache_editor::config::StyleLayer>),
    /// The options of the map style read from this file.
    SetStyleOptions(String, std::collections::BTreeMap<String, bool>),
    /// The user's point icon rules changed.
    SetIconRules(Vec<mapache_editor::config::IconRule>),
    /// Sign in to a server (its key): an account more.
    SignIn(String),
    /// Sign out of an account (its display name) on a server (its key).
    SignOut(String, String),
    /// Make an account (its display name) its server's (its key) default.
    MakeDefault(String, String),
    SetMapillaryToken(String),
    /// Imagery to show when the app opens (a built-in source id), or none.
    SetStartImagery(Option<String>),
    /// An empty data layer when the app opens with nothing else.
    SetStartLayer(bool),
    /// The start window when the app opens.
    SetStartWindow(bool),
    /// A provider's imagery key ("" forgets it).
    SetImageryKey(String, String),
    /// Save an ontology pack as Turtle (asks where).
    ExportOntology(String),
    /// Install an ontology (`ontology.install` params) in the background.
    InstallOntology(serde_json::Value),
}

/// A server's account, as Settings → Account shows it.
pub struct ServerAccount {
    /// The server's key: "dev", "live" or "ogf".
    pub key: String,
    /// A map people use (openstreetmap.org, OpenGeofiction): moving to it
    /// asks first.
    pub real: bool,
    /// The server's site, for the user's profile link.
    pub web: String,
    /// Who is signed in there, in the order added.
    pub users: Vec<String>,
    /// Which of them is the default.
    pub default: usize,
    /// This build has an app registration there to sign in with.
    pub can_sign_in: bool,
}

/// What the window shows about the app.
pub struct State<'a> {
    pub editor: &'a Editor,
    /// The user's rules (from the settings).
    pub my_rules: &'a [MyRule],
    pub icon_rules: &'a [mapache_editor::config::IconRule],
    pub style_layers: &'a [mapache_editor::config::StyleLayer],
    /// Rules drawn and skipped per installed style.
    pub style_stats: &'a rustc_hash::FxHashMap<String, (usize, usize)>,
    /// The options each installed style offers.
    pub style_options: &'a rustc_hash::FxHashMap<String, Vec<mapache_render::mapcss::StyleSetting>>,
    /// The user's options for map styles from files, by path.
    pub main_style_options: &'a std::collections::BTreeMap<String, std::collections::BTreeMap<String, bool>>,
    pub light_ui: bool,
    /// Colors chosen in the settings (None: the defaults).
    pub accent: Option<Color32>,
    pub link: Option<Color32>,
    /// The account on each server: development, openstreetmap.org,
    /// OpenGeofiction.
    pub accounts: Vec<ServerAccount>,
    pub mapillary_token: &'a str,
    /// Whose default shortcuts ("josm", else Mapache's).
    pub keymap_preset: &'a str,
    /// A left drag on empty map moves it (else it selects with a box).
    pub drag_pans: bool,
    /// Two fingers on a trackpad move the map (else they zoom).
    pub pad_pans: bool,
    /// The Overpass endpoint chosen (empty: the default), and whether the
    /// others follow it when it is busy.
    pub overpass: &'a str,
    pub overpass_fallback: bool,
    pub start_imagery: Option<&'a str>,
    /// An empty data layer at start.
    pub start_layer: bool,
    /// The start window when the app opens.
    pub start_window: bool,
    /// The user's imagery keys by provider.
    pub imagery_keys: &'a std::collections::BTreeMap<String, String>,
    /// The key of the server downloads and uploads use ("dev", "live",
    /// "ogf").
    pub server_key: String,
    /// Remote control: wanted, and why it isn't listening (port taken).
    pub remote_on: bool,
    pub remote_error: Option<&'a str>,
    /// Suggestions from taginfo and outdated tags from the wiki.
    pub tag_hints: bool,
    /// Sidewalks module: the user's road widths by kind.
    pub road_widths: &'a std::collections::BTreeMap<String, f64>,
    pub driving_side: &'a str,
}

impl SettingsWindow {
    pub fn show(&mut self) {
        self.open = true;
        self.capturing = None;
    }

    /// Open at a section by name ("interface", "map", "keymap", "account").
    pub fn show_section(&mut self, name: &str) {
        self.show();
        self.section = Some(match name {
            "map" => Section::Map,
            "keymap" => Section::Keymap,
            "modules" => Section::Modules,
            "presets" => Section::Presets,
            "validation" => Section::Validation,
            "account" => Section::Account,
            _ => Section::Interface,
        });
    }

    /// While recording a shortcut, keys must not run commands.
    pub fn capturing(&self) -> bool {
        self.open && self.capturing.is_some()
    }

    /// A native menu shortcut fired while recording (macOS delivers Cmd
    /// combinations to the menu, not the window): record that combination.
    // Only the macOS native menu sends shortcuts here.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub fn captured_from_menu(&mut self, keys: &mut Keymap, menu_id: &str) -> bool {
        let Some(id) = self.capturing.clone() else { return false };
        if let Some(acc) = keys.menu_accelerator(menu_id) {
            self.assign(keys, &id, Some(acc));
        }
        true
    }

    fn assign(&mut self, keys: &mut Keymap, id: &str, shortcut: Option<String>) {
        self.note = keys.set(id, shortcut.clone()).map(|other| {
            trf("{key} was used by \"{other}\", which now has no shortcut", &[("key", &icons::shortcut(shortcut.as_deref().unwrap_or(""))), ("other", &tr(&other))])
        });
        self.capturing = None;
    }

    pub fn ui(&mut self, ctx: &egui::Context, keys: &mut Keymap, st: &State) -> Vec<Out> {
        let mut out = Vec::new();
        if !self.open {
            return out;
        }
        // Record a key press before anything else sees it.
        if let Some(id) = self.capturing.clone() {
            let pressed = ctx.input_mut(|i| {
                let found = i.events.iter().find_map(|e| match e {
                    Event::Key { key, pressed: true, modifiers, .. } => Some((*key, *modifiers)),
                    _ => None,
                });
                if found.is_some() {
                    i.events.retain(|e| !matches!(e, Event::Key { .. } | Event::Text(_)));
                }
                found
            });
            if let Some((key, mods)) = pressed {
                if key == Key::Escape && mods.is_none() {
                    self.capturing = None;
                } else {
                    self.assign(keys, &id, Some(keymap::format(mods, key)));
                    out.push(Out::KeymapChanged);
                }
            }
        }
        let mut open = self.open;
        egui::Window::new(tr("Settings")).id(egui::Id::unique("settings_window"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_size([760.0, 540.0])
            .min_size([600.0, 360.0])
            .show(ctx, |ui| {
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(150.0);
                        ui.spacing_mut().item_spacing.y = crate::theme::space::XS;
                        for (s, icon, label) in [
                            (Section::Interface, "panels-top-left", tr("Interface")),
                            (Section::Map, "map", tr("Map")),
                            (Section::Keymap, "keyboard", tr("Keymap")),
                            (Section::Modules, "puzzle", tr("Modules")),
                            (Section::Presets, "shapes", tr("Presets")),
                            (Section::Validation, "list-checks", tr("Validation")),
                            (Section::Account, "user", tr("Account")),
                        ] {
                            let on = self.section.unwrap_or(Section::Interface) == s;
                            if crate::theme::list_row(ui, on, &icons::with(icon, label), false).clicked() {
                                self.section = Some(s);
                                self.capturing = None;
                            }
                        }
                    });
                    ui.add(egui::Separator::default().vertical().spacing(crate::theme::space::L));
                    ui.vertical(|ui| match self.section.unwrap_or(Section::Interface) {
                        Section::Interface => interface(ui, st, &mut out),
                        Section::Map => {
                            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                                mouse(ui, st, &mut out);
                                crate::theme::group_gap(ui);
                                map(ui, st, &mut out);
                                crate::theme::group_gap(ui);
                                self.imagery_keys(ui, st, &mut out);
                                crate::theme::group_gap(ui);
                                crate::theme::group_title(ui, tr("Street photos"), Some(tr("Mapillary, paste a client token (mapillary.com → Developers → register an app).")));
                                let token = self.mapillary.get_or_insert_with(|| st.mapillary_token.to_string());
                                ui.horizontal(|ui| {
                                    ui.add(egui::TextEdit::singleline(token).password(true).hint_text(tr("Mapillary client token (MLY|…)")).desired_width(320.0).font(egui::TextStyle::Monospace));
                                    if ui.add_enabled(token.trim() != st.mapillary_token, egui::Button::new(tr("Save"))).clicked() {
                                        out.push(Out::SetMapillaryToken(token.trim().to_string()));
                                    }
                                });
                                crate::theme::group_gap(ui);
                                self.icon_rules(ui, st, &mut out);
                            });
                        }
                        Section::Keymap => self.keymap(ui, keys, st, &mut out),
                        Section::Modules => {
                            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| modules(ui, st, &mut out, &mut self.onto_confirm, &mut self.onto_url, &mut self.onto_accept_url));
                        }
                        Section::Presets => self.presets(ui, st, &mut out),
                        Section::Validation => {
                            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| self.validation(ui, st, &mut out));
                        }
                        Section::Account => self.account(ui, st, &mut out),
                    });
                });
            });
        if !open {
            self.open = false;
            self.capturing = None;
        }
        out
    }

    /// Keys for imagery that needs one of the user's (Mapbox, Bing…).
    fn imagery_keys(&mut self, ui: &mut egui::Ui, st: &State, out: &mut Vec<Out>) {
        crate::theme::group_title(ui, tr("Imagery keys"), Some(tr("Some imagery needs a key of yours. With one, it shows in Layers → Add → Imagery for this area. Keys stay in your settings on this computer.")));
        let typed = self.imagery_keys.get_or_insert_with(|| st.imagery_keys.clone());
        egui::Grid::new("imagery_keys").num_columns(3).spacing([crate::theme::space::M, crate::theme::space::S]).show(ui, |ui| {
            for (id, label, link) in crate::imagery::KEY_PROVIDERS {
                ui.hyperlink_to(tr(label), *link).on_hover_text(tr("Where to get one"));
                let saved = st.imagery_keys.get(*id).map(String::as_str).unwrap_or("");
                let k = typed.entry(id.to_string()).or_default();
                ui.add_sized([260.0, crate::theme::ROW], egui::TextEdit::singleline(k).password(true).font(egui::TextStyle::Monospace));
                if ui.add_enabled(k.trim() != saved, egui::Button::new(tr("Save"))).clicked() {
                    out.push(Out::SetImageryKey(id.to_string(), k.trim().to_string()));
                }
                ui.end_row();
            }
        });
    }

    /// The user's point icons: which points (search syntax) get which icon.
    fn icon_rules(&mut self, ui: &mut egui::Ui, st: &State, out: &mut Vec<Out>) {
        crate::theme::group_title(ui, tr("Point icons"), Some(tr("Points show their preset's icon. Give some points another icon (or none): the first rule that matches wins.")));
        let atlas = crate::poi::atlas(ui.ctx());
        let ink = ui.visuals().text_color();
        let icon_image = move |name: &str, side: f32| atlas.find(name).map(|i| egui::Image::new((atlas.tex.id(), egui::vec2(side, side))).uv(atlas.uv(i)).tint(ink));
        let mut rules = st.icon_rules.to_vec();
        let mut remove = None;
        for (i, r) in rules.iter().enumerate() {
            ui.horizontal(|ui| {
                match icon_image(&r.icon, 16.0) {
                    Some(img) => {
                        ui.add(img);
                    }
                    None => {
                        ui.label(RichText::new(icons::icon("circle-off")).weak());
                    }
                }
                ui.label(RichText::new(&r.when).monospace());
                ui.label(crate::theme::hint(if r.icon.is_empty() { tr("no icon").to_string() } else { r.icon.clone() }));
                if crate::theme::icon_button(ui, "x").on_hover_text(tr("Delete")).clicked() {
                    remove = Some(i);
                }
            });
        }
        if let Some(i) = remove {
            rules.remove(i);
            out.push(Out::SetIconRules(rules.clone()));
        }
        if self.icon_form.is_none() && ui.button(icons::with("plus", tr("New icon rule"))).clicked() {
            self.icon_form = Some((String::new(), String::new(), String::new()));
        }
        let mut done = None;
        if let Some((when, icon, search)) = &mut self.icon_form {
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(tr("Points"));
                    ui.add(egui::TextEdit::singleline(when).hint_text("amenity=bench").desired_width(220.0)).on_hover_text(tr("Search syntax: key, key=value, -key, key~text, a | b"));
                });
                ui.horizontal(|ui| {
                    ui.label(tr("Icon"));
                    match icon_image(icon, 20.0) {
                        Some(img) => {
                            ui.add(img);
                            ui.label(RichText::new(icon.as_str()).monospace().weak());
                        }
                        None => {
                            ui.label(crate::theme::hint(tr("none: the points show no icon")));
                        }
                    }
                });
                ui.add(egui::TextEdit::singleline(search).hint_text(icons::with("search", tr("Find an icon: bench, bus, cafe…"))).desired_width(f32::INFINITY));
                let q = crate::i18n::Search::new(search);
                let names: Vec<&str> = atlas.names().into_iter().filter(|n| q.finds(n)).take(160).collect();
                egui::ScrollArea::vertical().id_salt("icon_picker").max_height(150.0).show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(2.0, 2.0);
                        if ui.selectable_label(icon.is_empty(), RichText::new(icons::icon("circle-off"))).on_hover_text(tr("No icon")).clicked() {
                            icon.clear();
                        }
                        for n in names {
                            let Some(i) = atlas.find(n) else { continue };
                            let img = egui::Image::new((atlas.tex.id(), egui::vec2(18.0, 18.0))).uv(atlas.uv(i)).tint(ui.visuals().text_color());
                            if ui.add(egui::Button::image(img).selected(*icon == n)).on_hover_text(n).clicked() {
                                *icon = n.to_string();
                            }
                        }
                    });
                });
                let valid = mapache_core::query::Query::parse(when.trim());
                if let (Err(e), false) = (&valid, when.trim().is_empty()) {
                    crate::theme::problem(ui, e);
                }
                ui.horizontal(|ui| {
                    if ui.add_enabled(valid.is_ok(), egui::Button::new(tr("Save"))).clicked() {
                        done = Some(true);
                    }
                    if ui.button(tr("Cancel")).clicked() {
                        done = Some(false);
                    }
                });
            });
        }
        match done {
            Some(true) => {
                if let Some((when, icon, _)) = self.icon_form.take() {
                    rules.push(mapache_editor::config::IconRule { when: when.trim().to_string(), icon });
                    out.push(Out::SetIconRules(rules));
                }
            }
            Some(false) => self.icon_form = None,
            None => {}
        }
    }

    /// Checks, rule files and the user's own rules.
    fn validation(&mut self, ui: &mut egui::Ui, st: &State, out: &mut Vec<Out>) {
        let toggle = |ui: &mut egui::Ui, id: &str, label: &str, out: &mut Vec<Out>| {
            let mut on = mapache_validator::is_enabled(id);
            if ui.checkbox(&mut on, label).changed() {
                out.push(Out::SetCheck(id.to_string(), on));
            }
        };
        // ---- built-in checks and those of modules
        crate::theme::group_title(ui, tr("Checks"), Some(tr("Turn off what doesn't apply to your mapping. Changes apply at once.")));
        // Two columns: the list is long.
        let columns = |ui: &mut egui::Ui, id: &str, list: &[(&str, &str)], out: &mut Vec<Out>| {
            egui::Grid::new(id).num_columns(2).spacing([crate::theme::space::L, crate::theme::space::XS]).show(ui, |ui| {
                for pair in list.chunks(2) {
                    for (code, title) in pair {
                        toggle(ui, code, tr(title), out);
                    }
                    ui.end_row();
                }
            });
        };
        columns(ui, "builtin_checks", mapache_validator::BUILTIN, out);
        let modules = mapache_validator::module_catalog();
        if !modules.is_empty() {
            ui.add_space(crate::theme::space::S);
            ui.label(crate::theme::strong(tr("Modules"), crate::theme::size::SECTION));
            columns(ui, "module_checks", &modules, out);
        }
        // ---- rule files
        crate::theme::group_gap(ui);
        crate::theme::group_title(ui, tr("Rule files"), Some(tr("MapCSS rules as JOSM's validator uses them (tag checker). JOSM's are GPL: they are downloaded on request, not shipped.")));
        let sets = mapache_validator::rule_sets();
        for set in &sets {
            let name = set.name.clone();
            let label = match name.as_str() {
                mapache_editor::config::MY_RULES => tr("My rules").to_string(),
                mapache_editor::config::MY_MAPCSS => tr("My MapCSS").to_string(),
                n => n.strip_prefix("josm-").map(|s| format!("JOSM: {s}")).unwrap_or_else(|| n.to_string()),
            };
            ui.horizontal(|ui| {
                toggle(ui, &format!("set:{name}"), &label, out);
                let counts = if set.skipped > 0 { crate::i18n::trnf("{n} rule ({m} not supported)", "{n} rules ({m} not supported)", set.len(), &[("m", &set.skipped)]) } else { crate::i18n::trn("{n} rule", "{n} rules", set.len()) };
                ui.label(crate::theme::hint(counts));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let managed = name == mapache_editor::config::MY_RULES;
                    if !managed && crate::theme::icon_button(ui, "trash-2").on_hover_text(tr("Delete this rule file")).clicked() {
                        out.push(Out::RemoveRuleFile(name.clone()));
                    }
                    let open = self.open_set.as_ref().is_some_and(|(n, _)| *n == name);
                    if ui.add(egui::Button::new(icons::icon(if open { "chevron-down" } else { "chevron-right" })).frame(false)).on_hover_text(tr("Its rules")).clicked() {
                        self.open_set = if open { None } else { Some((name.clone(), set.rules())) };
                        self.rule_filter.clear();
                    }
                });
            });
            if let Some((_, rules)) = self.open_set.as_ref().filter(|(n, _)| *n == name) {
                ui.indent(("rules", &name), |ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.rule_filter).hint_text(icons::with("search", tr("Filter rules"))).desired_width(f32::INFINITY));
                    let q = crate::i18n::Search::new(&self.rule_filter);
                    let shown: Vec<&mapache_validator::mapcss::RuleInfo> = rules.iter().filter(|r| q.finds(&r.message) || q.finds(&r.selector) || r.group.as_deref().is_some_and(|g| q.finds(g))).collect();
                    egui::ScrollArea::vertical().id_salt(("rules_list", &name)).max_height(260.0).show_rows(ui, crate::theme::ROW, shown.len(), |ui, range| {
                        for r in &shown[range] {
                            ui.horizontal(|ui| {
                                toggle(ui, &format!("rule:{name}:{}", r.id), "", out);
                                let text = if r.message.is_empty() { r.selector.clone() } else { r.message.clone() };
                                ui.add(egui::Label::new(text).truncate()).on_hover_text(format!("{}\n{}", r.selector, r.group.clone().unwrap_or_default()));
                            });
                        }
                    });
                });
            }
        }
        if sets.is_empty() {
            ui.label(crate::theme::hint(tr("No rule files yet.")));
        }
        ui.add_space(crate::theme::space::S);
        ui.horizontal_wrapped(|ui| {
            if ui.button(icons::with("cloud-download", tr("Get JOSM's rules"))).clicked() {
                out.push(Out::App("app.josm_rules"));
            }
            if ui.button(icons::with("file-plus", tr("Add a rule file…"))).clicked() {
                out.push(Out::App("app.load_rule_file"));
            }
        });
        // A step between a row of buttons and a field (a row's spacing
        // alone sets them touching).
        ui.add_space(crate::theme::space::M);
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.url).hint_text(tr("…or its web address (https://…/rules.validator.mapcss)")).desired_width(ui.available_width() - 90.0));
            if ui.add_enabled(self.url.trim().starts_with("http"), egui::Button::new(icons::with("cloud-download", tr("Add")))).clicked() {
                out.push(Out::RulesFromUrl(self.url.trim().to_string()));
                self.url.clear();
            }
        });
        // ---- the user's own rules
        crate::theme::group_gap(ui);
        crate::theme::group_title(ui, tr("My rules"), Some(tr("Rules of your own, without writing MapCSS: which objects, and what they must (or must not) have. They are saved as a rule file JOSM can use too.")));
        let mut rules = st.my_rules.to_vec();
        let mut changed = false;
        let mut edit = None;
        let mut remove = None;
        for (i, r) in rules.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                changed |= ui.checkbox(&mut r.enabled, "").changed();
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if crate::theme::icon_button(ui, "x").on_hover_text(tr("Delete")).clicked() {
                        remove = Some(i);
                    }
                    if crate::theme::icon_button(ui, "pencil").on_hover_text(tr("Edit")).clicked() {
                        edit = Some(i);
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add(egui::Label::new(r.summary()).truncate());
                    });
                });
            });
        }
        if let Some(i) = remove {
            rules.remove(i);
            changed = true;
        }
        if let Some(i) = edit {
            self.rule_form = Some((Some(i), rules[i].clone()));
            self.rule_test = None;
        }
        if self.rule_form.is_none() && ui.button(icons::with("plus", tr("New rule"))).clicked() {
            self.rule_form = Some((None, MyRule::new()));
            self.rule_test = None;
        }
        if let Some((at, rule)) = &mut self.rule_form {
            let mut done = None;
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.set_width(ui.available_width());
                egui::Grid::new("rule_form").num_columns(2).spacing([crate::theme::space::M, crate::theme::space::S]).show(ui, |ui| {
                    ui.label(tr("Objects"));
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut rule.when).hint_text("highway").desired_width(200.0)).on_hover_text(tr("Search syntax: key, key=value, -key, key~text, a | b"));
                        egui::ComboBox::from_id_salt("rule_on").selected_text(on_label(&rule.on)).show_ui(ui, |ui| {
                            for o in ["", "node", "way", "area", "relation"] {
                                ui.selectable_value(&mut rule.on, o.to_string(), on_label(o));
                            }
                        });
                    });
                    ui.end_row();
                    ui.label(tr("Must"));
                    egui::ComboBox::from_id_salt("rule_must").selected_text(must_label(&rule.must)).show_ui(ui, |ui| {
                        for m in ["have", "not_have", "one_of", "match", "not_with"] {
                            ui.selectable_value(&mut rule.must, m.to_string(), must_label(m));
                        }
                    });
                    ui.end_row();
                    ui.label(tr("Key"));
                    ui.add(egui::TextEdit::singleline(&mut rule.key).hint_text("surface").desired_width(200.0));
                    ui.end_row();
                    let arg = match rule.must.as_str() {
                        "one_of" => Some((tr("Values"), "paved; unpaved; asphalt")),
                        "match" => Some((tr("Pattern"), "^[0-9]+$")),
                        "not_with" => Some((tr("Other key"), "area")),
                        _ => None,
                    };
                    if let Some((label, hint)) = arg {
                        ui.label(label);
                        ui.add(egui::TextEdit::singleline(&mut rule.arg).hint_text(hint).desired_width(200.0));
                        ui.end_row();
                    }
                    ui.label(tr("Severity"));
                    egui::ComboBox::from_id_salt("rule_sev").selected_text(sev_label(&rule.severity)).show_ui(ui, |ui| {
                        for s in ["warning", "error", "info"] {
                            ui.selectable_value(&mut rule.severity, s.to_string(), sev_label(s));
                        }
                    });
                    ui.end_row();
                    ui.label(tr("Message"));
                    let made_up = rule.default_message();
                    ui.add(egui::TextEdit::singleline(&mut rule.message).hint_text(made_up).desired_width(260.0));
                    ui.end_row();
                    if rule.must == "have" {
                        ui.label(tr("Fix"));
                        ui.add(egui::TextEdit::singleline(&mut rule.fix).hint_text(tr("key=value to add (optional)")).desired_width(200.0));
                        ui.end_row();
                    }
                });
                let mapcss = rule.to_mapcss();
                match &mapcss {
                    Ok(m) => {
                        egui::CollapsingHeader::new(tr("As MapCSS")).id_salt("rule_mapcss").show(ui, |ui| {
                            ui.label(crate::theme::hint(m).monospace());
                        });
                    }
                    Err(e) if !rule.when.trim().is_empty() || !rule.key.trim().is_empty() => {
                        ui.label(RichText::new(icons::with("triangle-alert", &crate::i18n::tr_msg(e))).color(crate::theme::warning(ui)));
                    }
                    Err(_) => {}
                }
                match &self.rule_test {
                    Some(Ok((n, ids))) => {
                        ui.horizontal(|ui| {
                            ui.label(crate::i18n::trn("{n} object of the data would be flagged", "{n} objects of the data would be flagged", *n));
                            if *n > 0 && ui.small_button(tr("Select them")).clicked() {
                                out.push(Out::Call(ActionCall::new("selection.set", json!({ "ids": ids }))));
                            }
                        });
                    }
                    Some(Err(e)) => {
                        crate::theme::problem(ui, e);
                    }
                    None => {}
                }
                ui.horizontal(|ui| {
                    if ui.add_enabled(mapcss.is_ok() && st.editor.layer().is_some(), egui::Button::new(icons::with("flask-conical", tr("Try on the data")))).clicked() {
                        out.push(Out::TestRule(rule.clone()));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.add_enabled(mapcss.is_ok(), egui::Button::new(tr("Save"))).clicked() {
                            done = Some(true);
                        }
                        if ui.button(tr("Cancel")).clicked() {
                            done = Some(false);
                        }
                    });
                });
            });
            match done {
                Some(true) => {
                    match *at {
                        Some(i) if i < rules.len() => rules[i] = rule.clone(),
                        _ => rules.push(rule.clone()),
                    }
                    changed = true;
                    self.rule_form = None;
                }
                Some(false) => self.rule_form = None,
                None => {}
            }
        }
        if changed {
            out.push(Out::SetMyRules(rules));
        }
        // ---- hand-written MapCSS
        ui.add_space(crate::theme::space::M);
        egui::CollapsingHeader::new(tr("My MapCSS")).id_salt("custom_mapcss").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(crate::theme::hint(tr("JOSM tag checker MapCSS")));
                crate::theme::info(ui, tr("Rules written by hand, in JOSM's tag checker MapCSS (throwWarning, fixAdd…)."));
            });
            let text = self.custom.get_or_insert_with(|| mapache_editor::config::read_rule_file(mapache_editor::config::MY_MAPCSS));
            ui.add(egui::TextEdit::multiline(text).font(egui::TextStyle::Monospace).desired_rows(8).desired_width(f32::INFINITY).hint_text("way[highway][!surface] {\n  throwWarning: tr(\"highway without surface\");\n}"));
            let parsed = mapache_validator::mapcss::RuleSet::parse("check", text);
            ui.horizontal(|ui| {
                ui.label(crate::theme::hint(crate::i18n::trnf("{n} rule ({m} not supported)", "{n} rules ({m} not supported)", parsed.len(), &[("m", &parsed.skipped)])));
                if ui.button(tr("Save")).clicked() {
                    out.push(Out::SaveCustomRules(text.clone()));
                }
            });
        });
    }

    fn keymap(&mut self, ui: &mut egui::Ui, keys: &mut Keymap, st: &State, out: &mut Vec<Out>) {
        // Whose keys to start from: Mapache's or JOSM's (changes below go
        // over either).
        ui.horizontal(|ui| {
            ui.label(tr("Shortcuts like"));
            let mut josm = st.keymap_preset == "josm";
            if crate::theme::switch(ui, &mut josm, "Mapache", "JOSM").on_hover_text(crate::i18n::trf("JOSM: its keys for the commands both editors have ({multipolygon} multipolygon, 1 and 3 zoom, {download} download…). Your own changes stay on top", &[("multipolygon", &icons::shortcut("Cmd+B")), ("download", &icons::shortcut("Cmd+Shift+Down"))])).changed() {
                out.push(Out::SetKeymapPreset(if josm { "josm" } else { "mapache" }));
            }
        });
        ui.add_space(crate::theme::space::M);
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.search).hint_text(icons::with("search", tr("Search commands or keys"))).desired_width(260.0));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add_enabled(!keys.overrides().is_empty(), egui::Button::new(tr("Reset all"))).on_hover_text(tr("Back to the default shortcuts")).clicked() {
                    keys.reset_all();
                    self.note = None;
                    out.push(Out::KeymapChanged);
                }
            });
        });
        if let Some(n) = &self.note {
            ui.label(RichText::new(icons::with("info", n)).color(crate::theme::warning(ui)).size(crate::theme::size::SMALL));
        }
        ui.add_space(crate::theme::space::S);
        let q = crate::i18n::Search::new(&self.search);
        let mut cats: Vec<String> = Vec::new();
        for b in &keys.bindings {
            if !cats.contains(&b.category) {
                cats.push(b.category.clone());
            }
        }
        let bindings = keys.bindings.clone();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for cat in cats {
                let rows: Vec<_> = bindings
                    .iter()
                    .filter(|b| b.category == cat)
                    .filter(|b| {
                        q.finds(&b.name) || q.finds(tr(&b.name)) || q.finds(&b.id)
                            || keys.get(&b.id).is_some_and(|s| q.finds(&s) || q.finds(&icons::shortcut(&s)))
                    })
                    .collect();
                if rows.is_empty() {
                    continue;
                }
                ui.add_space(crate::theme::space::M);
                ui.label(crate::theme::strong(tr(&cat), crate::theme::size::SECTION));
                for b in rows {
                    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 26.0), Sense::hover());
                    let mut row = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::left_to_right(egui::Align::Center)));
                    row.add_sized([20.0, 20.0], egui::Label::new(RichText::new(icons::icon(&b.icon)).weak()));
                    row.label(tr(&b.name));
                    row.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let current = keys.get(&b.id);
                        let modified = !keys.is_default(&b.id);
                        ui.add_enabled_ui(modified, |ui| {
                            let tip = match &b.default {
                                Some(d) => trf("Reset to {key}", &[("key", &icons::shortcut(d))]),
                                None => "Reset (no shortcut)".into(),
                            };
                            if crate::theme::icon_button(ui, "rotate-ccw").on_hover_text(tip).clicked() {
                                keys.reset(&b.id);
                                out.push(Out::KeymapChanged);
                            }
                        });
                        if crate::theme::icon_button_if(ui, current.is_some(), "x").on_hover_text(tr("Remove the shortcut")).clicked() {
                            self.assign(keys, &b.id, None);
                            out.push(Out::KeymapChanged);
                        }
                        let recording = self.capturing.as_deref() == Some(b.id.as_str());
                        let text = if recording {
                            RichText::new(tr("Press a key…")).italics()
                        } else {
                            match &current {
                                Some(s) => RichText::new(icons::shortcut(s)).monospace().strong(),
                                None => RichText::new(tr("—")).weak(),
                            }
                        };
                        let btn = egui::Button::new(text).min_size(Vec2::new(120.0, 22.0)).selected(recording);
                        if ui.add(btn).on_hover_text(if recording { "Press the new shortcut · Esc cancels" } else { "Click, then press the new shortcut" }).clicked() {
                            self.capturing = if recording { None } else { Some(b.id.clone()) };
                            self.note = None;
                        }
                        if modified {
                            ui.label(RichText::new(tr("●")).color(ui.visuals().selection.bg_fill).size(9.0)).on_hover_text(tr("Changed from the default"));
                        }
                    });
                }
            }
        });
    }

    fn account(&mut self, ui: &mut egui::Ui, st: &State, out: &mut Vec<Out>) {
        // The account in use picks the server too: one choice among every
        // account of every server. Moving to a real map asks first.
        if let Some((key, pick)) = self.confirm_real.clone() {
            let ogf = key == "ogf";
            let (title, yes, body) = if ogf {
                (tr("Upload to OpenGeofiction?"), tr("Upload to OpenGeofiction"), tr("Your uploads will change opengeofiction.net, the shared fictional world, under your account. Its data is its own: never copy OpenStreetMap's into it."))
            } else {
                (tr("Upload to the real OpenStreetMap?"), tr("Upload to OpenStreetMap"), tr("Your uploads will change openstreetmap.org, the map everyone uses, under your account."))
            };
            let answer = crate::theme::confirm(ui.ctx(), &format!("{key}_uploads"), title, yes, false, |ui| {
                ui.label(body);
            });
            match answer {
                Some(true) => {
                    out.push(Out::SetServer(key.clone()));
                    if let Some(u) = pick {
                        out.push(Out::MakeDefault(key, u));
                    }
                    self.confirm_real = None;
                }
                Some(false) => self.confirm_real = None,
                None => {}
            }
        }
        let mut choose = |a: &ServerAccount, user: Option<String>, out: &mut Vec<Out>| {
            if a.real && a.key != st.server_key {
                self.confirm_real = Some((a.key.clone(), user));
                return;
            }
            if a.key != st.server_key {
                out.push(Out::SetServer(a.key.clone()));
            }
            if let Some(u) = user {
                out.push(Out::MakeDefault(a.key.clone(), u));
            }
        };

        // ---- each server's accounts, kept apart
        crate::theme::group_title(ui, tr("Accounts"), Some(tr("To add another account, sign out of the site in your browser first, or it signs in the same account again.")));
        for (i, a) in st.accounts.iter().enumerate() {
            if i > 0 {
                ui.add_space(crate::theme::space::M);
            }
            // Each server in a box of its own.
            crate::theme::block_frame(ui).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let (icon, name) = match a.key.as_str() {
                        "live" => ("globe", tr("OpenStreetMap Server")),
                        "ogf" => ("map", tr("OpenGeofiction Server")),
                        _ => ("flask-conical", tr("Development Server")),
                    };
                    ui.label(crate::theme::strong(icons::with(icon, name), crate::theme::size::SECTION));
                    if a.key == st.server_key {
                        // TRANSLATORS: the server Mapache downloads from and uploads to.
                        ui.label(RichText::new(tr("in use")).weak());
                    }
                });
                ui.add_space(crate::theme::space::M);
                let in_use = a.key == st.server_key;
                let line = || egui::Separator::default().spacing(0.0).horizontal();
                let row_h = crate::theme::ROW + crate::theme::space::M * 2.0;
                if a.users.is_empty() {
                    // The server without an account: it can still be the
                    // one downloads come from.
                    ui.add(line());
                    let w = ui.available_width();
                    ui.allocate_ui_with_layout(egui::vec2(w, row_h), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.set_min_size(egui::vec2(w, row_h));
                        if ui.radio(in_use, RichText::new(tr("Not signed in")).weak()).clicked() && !in_use {
                            choose(a, None, out);
                        }
                    });
                    ui.add(line());
                    ui.add_space(crate::theme::space::L);
                }
                // One account a row, as a table: lines between them and
                // around; the radio picks the account in use, and with it
                // the server.
                for (i, u) in a.users.iter().enumerate() {
                    if i == 0 {
                        ui.add(line());
                    }
                    let active = in_use && i == a.default;
                    let w = ui.available_width();
                    ui.allocate_ui_with_layout(egui::vec2(w, row_h), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.set_min_size(egui::vec2(w, row_h));
                        if ui.radio(active, "").on_hover_text(tr("Use this account (and its server)")).clicked() && !active {
                            choose(a, Some(u.clone()), out);
                        }
                        crate::theme::user_link(ui, &a.web, u);
                        if active {
                            // TRANSLATORS: the account uploads and notes go as unless another is picked.
                            crate::theme::pill(ui, crate::i18n::trc("account", "Active")).on_hover_text(tr("Uploads and notes go as this account unless you pick another when uploading or writing a note"));
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button(tr("Sign out")).on_hover_text(trf("Sign out of {user}", &[("user", u)])).clicked() {
                                out.push(Out::SignOut(a.key.clone(), u.clone()));
                            }
                        });
                    });
                    ui.add(line());
                }
                if !a.users.is_empty() {
                    ui.add_space(crate::theme::space::L);
                }
                let label = if a.users.is_empty() { tr("Sign in…") } else { tr("Add an account…") };
                if !a.can_sign_in {
                    ui.label(crate::theme::hint(tr("This build can't sign in to this server: it was built without an app registration there.")));
                    return;
                }
                if ui.button(icons::with("log-in", label)).on_hover_text(tr("Opens the server's sign-in page in your browser")).clicked() {
                    out.push(Out::SignIn(a.key.clone()));
                }
            });
        }
        self.overpass(ui, st, out);
    }

    /// Which Overpass instance openstreetmap.org's data comes from for
    /// queries, large areas, polygons and lines: a public one, or another
    /// address (one's own). On OpenGeofiction, its own instance: there is
    /// no other with its data, so nothing to choose.
    fn overpass(&mut self, ui: &mut egui::Ui, st: &State, out: &mut Vec<Out>) {
        use crate::theme::space;
        crate::theme::group_gap(ui);
        if st.server_key == "ogf" {
            let ogf = mapache_io::overpass::OGF;
            crate::theme::group_title(ui, "Overpass", Some(tr("Where queries, large areas, polygons and lines come from on OpenGeofiction: its own instance, the only one with its data. The public instances listed for openstreetmap.org have OpenStreetMap's data, so they are never used here.")));
            ui.label(icons::with("map", "overpass.opengeofiction.net")).on_hover_text(ogf);
            self.overpass_probes(ui, ogf, out);
            return;
        }
        let public = mapache_io::overpass::PUBLIC;
        let current = mapache_io::overpass::endpoint();
        let picked = public.iter().position(|(_, e)| *e == current);
        crate::theme::group_title(ui, "Overpass", Some(tr("Where queries, large areas, polygons and lines come from on openstreetmap.org. The public instances are run by volunteers and are often busy: if one is slow, pick another. OpenGeofiction always uses its own.")));
        let other = picked.is_none() || self.overpass_other;
        let shown = match picked {
            Some(i) if !self.overpass_other => public[i].0.to_string(),
            _ => tr("Other…").to_string(),
        };
        egui::ComboBox::from_id_salt("overpass_instance").selected_text(shown).width(crate::theme::ROW * 12.0).show_ui(ui, |ui| {
            for (i, (name, endpoint)) in public.iter().enumerate() {
                let on = picked == Some(i) && !self.overpass_other;
                if ui.selectable_label(on, *name).on_hover_text(*endpoint).clicked() {
                    self.overpass_other = false;
                    if !on {
                        // The default stays empty in the settings: it follows Mapache's.
                        out.push(Out::SetOverpass(if i == 0 { String::new() } else { endpoint.to_string() }));
                    }
                }
            }
            if ui.selectable_label(other, tr("Other…")).on_hover_text(tr("Another address, such as your own instance")).clicked() {
                self.overpass_other = true;
            }
        });
        if other {
            ui.add_space(space::S);
            let now = if picked.is_none() { st.overpass } else { "" };
            let id = ui.make_persistent_id("overpass_url");
            let typed = crate::theme::commit_field(ui, id, now, |ui, buf| {
                ui.add(egui::TextEdit::singleline(buf).id(id.with("edit")).hint_text("https://…/api/interpreter").desired_width(f32::INFINITY))
            });
            if let Some(url) = typed {
                self.overpass_bad = !(url.is_empty() || url.starts_with("https://") || url.starts_with("http://"));
                if !self.overpass_bad {
                    self.overpass_other = !url.is_empty();
                    out.push(Out::SetOverpass(url));
                }
            }
            if self.overpass_bad {
                ui.label(RichText::new(icons::with("triangle-alert", tr("An Overpass address starts with https:// (or http://)"))).color(crate::theme::error(ui)));
            }
        }
        ui.add_space(space::M);
        let mut fallback = st.overpass_fallback;
        if ui.checkbox(&mut fallback, tr("If it's busy, try the other public instances")).on_hover_text(tr("Off, queries go only to the instance chosen here (Try another instance still asks the next one)")).changed() {
            out.push(Out::SetOverpassFallback(fallback));
        }
        self.overpass_probes(ui, &current, out);
    }

    /// Try every instance (the public ones and the chosen one): how long
    /// each takes and how fresh its data is, with Use next to each.
    /// On OpenGeofiction (`current` is its instance) only that one is
    /// tried, and there is nothing to switch to.
    fn overpass_probes(&mut self, ui: &mut egui::Ui, current: &str, out: &mut Vec<Out>) {
        use crate::theme::space;
        let public = mapache_io::overpass::PUBLIC;
        let ogf = current == mapache_io::overpass::OGF;
        // Answers from the other map's instances (the server changed since).
        if self.overpass_probes.iter().any(|(e, _, _)| (e == mapache_io::overpass::OGF) != ogf) {
            self.overpass_probes.clear();
        }
        for (_, pending, answer) in &mut self.overpass_probes {
            if answer.is_none()
                && let Some(a) = pending.take()
            {
                *answer = Some(a);
            }
        }
        let busy = self.overpass_probes.iter().any(|(_, _, a)| a.is_none());
        ui.add_space(space::M);
        let test = if ogf {
            ui.add_enabled(!busy, egui::Button::new(icons::with("gauge", tr("Test the instance")))).on_hover_text(tr("Asks it a tiny query: how long it takes, and how recent its data is"))
        } else {
            ui.add_enabled(!busy, egui::Button::new(icons::with("gauge", tr("Test the instances")))).on_hover_text(tr("Asks each one a tiny query: how long it takes, and how recent its data is"))
        };
        if test.clicked() {
            let mut endpoints: Vec<String> = if ogf { Vec::new() } else { public.iter().map(|(_, e)| e.to_string()).collect() };
            if !endpoints.iter().any(|e| e == current) {
                endpoints.push(current.to_string());
            }
            self.overpass_probes = endpoints
                .into_iter()
                .map(|e| {
                    let to = e.clone();
                    (e, crate::loader::Pending::spawn(ui.ctx(), move || mapache_io::overpass::probe(&to)), None)
                })
                .collect();
        }
        if self.overpass_probes.is_empty() {
            return;
        }
        if busy {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
        }
        ui.add_space(space::S);
        let now = mapache_core::timestamp::now();
        egui::Grid::new("overpass_probes").num_columns(3).spacing([space::L, space::S]).show(ui, |ui| {
            for (endpoint, _, answer) in &self.overpass_probes {
                let name = if ogf { "overpass.opengeofiction.net" } else { public.iter().find(|(_, e)| e == endpoint).map_or(endpoint.as_str(), |(n, _)| n) };
                ui.label(name).on_hover_text(endpoint);
                match answer {
                    None => {
                        ui.horizontal(|ui| {
                            ui.add(egui::Spinner::new());
                            ui.label(RichText::new(tr("Asking…")).weak());
                        });
                    }
                    Some(Ok((took, base))) => {
                        let secs = took.as_secs_f32();
                        let speed = trf("{s} s", &[("s", &format!("{secs:.1}"))]);
                        let color = if secs < 3.0 { crate::theme::good(ui) } else if secs < 10.0 { crate::theme::warning(ui) } else { crate::theme::error(ui) };
                        let age = base.map(|b| crate::i18n::trnf("data {n} minute old", "data {n} minutes old", ((now - b).max(0) / 60) as usize, &[]));
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(speed).color(color));
                            if let Some(a) = age {
                                ui.label(RichText::new(format!("· {a}")).weak());
                            }
                        });
                    }
                    Some(Err(e)) => {
                        ui.label(RichText::new(crate::i18n::tr_msg(e)).color(crate::theme::error(ui)));
                    }
                }
                if endpoint == current {
                    ui.label(RichText::new(tr("in use")).weak());
                } else if ui.small_button(tr("Use")).clicked() {
                    self.overpass_other = false;
                    let default = public.first().is_some_and(|(_, e)| e == endpoint);
                    out.push(Out::SetOverpass(if default { String::new() } else { endpoint.clone() }));
                }
                ui.end_row();
            }
        });
    }
}

/// Accent and link colors: a picker, a few ready ones, and back to the
/// default.
/// Whether the highlight's color can be chosen (hidden for now: black).
const SHOW_ACCENT: bool = false;

fn colors(ui: &mut egui::Ui, st: &State, out: &mut Vec<Out>) {
    crate::theme::group_title(ui, tr("Colors"), None);
    // Ready accents: the logo's yellow, mustard, teal, orange, blue,
    // grey.
    const READY: [[u8; 3]; 6] = [[0xff, 0xdc, 0x00], [0xc9, 0x9a, 0x2e], [0x2a, 0x9d, 0x8f], [0xe0, 0x7a, 0x2f], [0x47, 0x72, 0xb3], [0x8a, 0x8a, 0x90]];
    let swatch = |ui: &mut egui::Ui, c: Color32, on: bool| -> bool {
        let (rect, resp) = ui.allocate_exact_size(Vec2::splat(crate::theme::ROW - 4.0), egui::Sense::click());
        ui.painter().rect_filled(rect, 4.0, c);
        if on || resp.hovered() {
            ui.painter().rect_stroke(rect.expand(2.0), 5.0, egui::Stroke::new(1.5, ui.visuals().strong_text_color()), egui::StrokeKind::Outside);
        }
        resp.on_hover_text(crate::theme::to_hex(c)).clicked()
    };
    let accent = st.accent.unwrap_or(crate::theme::ACCENT);
    let link = st.link.unwrap_or_else(|| crate::theme::default_link(st.light_ui));
    egui::Grid::new("ui_colors").num_columns(2).spacing([crate::theme::space::L, crate::theme::space::S]).show(ui, |ui| {
        // The highlight is black for now: its choice hidden.
        if SHOW_ACCENT {
        ui.label(tr("Highlight"));
        ui.horizontal(|ui| {
            let mut c = accent;
            if egui::widgets::color_picker::color_edit_button_srgba(ui, &mut c, egui::widgets::color_picker::Alpha::Opaque).changed() {
                out.push(Out::SetAccent(Some(c)));
            }
            ui.add_space(crate::theme::space::S);
            for rgb in READY {
                let c = crate::theme::rgb(rgb);
                if swatch(ui, c, c == accent) && c != accent {
                    out.push(Out::SetAccent(Some(c)));
                }
            }
            if ui.add_enabled(st.accent.is_some(), egui::Button::new(tr("Default"))).on_hover_text(tr("The logo's yellow")).clicked() {
                out.push(Out::SetAccent(None));
            }
        });
        ui.end_row();
        }
        ui.label(tr("Links"));
        ui.horizontal(|ui| {
            let mut c = link;
            if egui::widgets::color_picker::color_edit_button_srgba(ui, &mut c, egui::widgets::color_picker::Alpha::Opaque).changed() {
                out.push(Out::SetLink(Some(c)));
            }
            ui.add_space(crate::theme::space::S);
            ui.hyperlink_to(tr("Example link"), "https://www.openstreetmap.org");
            if ui.add_enabled(st.link.is_some(), egui::Button::new(tr("Default"))).on_hover_text(tr("Each theme's own blue")).clicked() {
                out.push(Out::SetLink(None));
            }
        });
        ui.end_row();
    });
    if SHOW_ACCENT {
        ui.label(crate::theme::hint(tr("The highlight marks what is selected or on; text over it turns dark or white to stay readable.")));
    }
}

fn interface(ui: &mut egui::Ui, st: &State, out: &mut Vec<Out>) {
    crate::theme::group_title(ui, tr("Theme"), Some(tr("The map has its own style (Map section).")));
    ui.horizontal(|ui| {
        if ui.add(egui::Button::selectable(!st.light_ui, icons::with("moon", tr("Dark")))).clicked() {
            out.push(Out::LightUi(false));
        }
        if ui.add(egui::Button::selectable(st.light_ui, icons::with("sun", tr("Light")))).clicked() {
            out.push(Out::LightUi(true));
        }
    });
    crate::theme::group_gap(ui);
    colors(ui, st, out);
    crate::theme::group_gap(ui);
    crate::theme::group_title(ui, tr("Language"), Some(tr("Menus, panels, tools, presets and messages. Rules downloaded from JOSM keep their own wording.")));
    ui.horizontal_wrapped(|ui| {
        // Each language by its own name, so it can be found in any; the
        // ones still being translated say how far along they are.
        for l in crate::i18n::languages() {
            let text = if l.percent < 100 { format!("{} · {} %", l.name, l.percent) } else { l.name.clone() };
            if ui.add(egui::Button::selectable(crate::i18n::current() == l.code, text)).clicked() {
                out.push(Out::SetLanguage(&l.code));
            }
        }
    });
    crate::theme::group_gap(ui);
    crate::theme::group_title(ui, tr("Tagging help"), None);
    let mut on = st.tag_hints;
    ui.horizontal(|ui| {
        if ui.checkbox(&mut on, tr("Suggest what all of OSM uses (taginfo) and warn about outdated tags (OSM wiki)")).changed() {
            out.push(Out::SetTagHints(on));
        }
        crate::theme::info(ui, tr("Only the keys and values you type are sent; names, addresses and other free text never are. Without it, suggestions come from the open data and the presets."));
    });
    ui.add_space(crate::theme::space::M);
    // The wiki on this computer.
    let off = crate::tag_hints::offline_status();
    ui.horizontal_wrapped(|ui| {
        match (&off.working, &off.data_until) {
            (Some(w), _) => {
                ui.spinner();
                ui.label(w.as_str());
            }
            (None, Some(d)) => {
                ui.label(icons::with("circle-check", &trf("Wiki saved for offline use (as of {date})", &[("date", d)])));
                if ui.small_button(tr("Update")).clicked() {
                    out.push(Out::Call(ActionCall::new("tag.wiki_offline", serde_json::json!({}))));
                }
                if ui.small_button(tr("Delete")).clicked() {
                    out.push(Out::Call(ActionCall::new("tag.wiki_offline", serde_json::json!({ "remove": true }))));
                }
            }
            (None, None) if off.stale => {
                ui.label(RichText::new(icons::with("triangle-alert", tr("The wiki saved for offline use comes from an older Mapache: update it to use it"))).color(crate::theme::warning(ui)));
                if ui.small_button(tr("Update")).clicked() {
                    out.push(Out::Call(ActionCall::new("tag.wiki_offline", serde_json::json!({}))));
                }
            }
            (None, None) => {
                if ui.button(icons::with("download", tr("Download the wiki for offline use"))).clicked() {
                    out.push(Out::Call(ActionCall::new("tag.wiki_offline", serde_json::json!({}))));
                }
            }
        }
    });
    if let Some(e) = &off.error {
        ui.label(RichText::new(icons::with("triangle-alert", &crate::i18n::tr_msg(e))).color(crate::theme::warning(ui)));
    }
    crate::theme::group_gap(ui);
    crate::theme::group_title(ui, tr("Remote control"), None);
    let mut on = st.remote_on;
    ui.horizontal(|ui| {
        if ui.checkbox(&mut on, tr("Open “Edit in JOSM” links in Mapache (port 8111)")).changed() {
            out.push(Out::SetRemote(on));
        }
        crate::theme::info(ui, tr("openstreetmap.org, Osmose, MapRoulette and other tools send these links to the editor on your computer; Mapache loads the area or objects from openstreetmap.org."));
    });
    if let (true, Some(e)) = (st.remote_on, st.remote_error) {
        ui.label(RichText::new(icons::with("triangle-alert", &trf("Not listening: {error}. Is JOSM open? Close it and turn this off and on.", &[("error", &e)]))).color(crate::theme::warning(ui)));
    }
}

impl SettingsWindow {
    /// The preset packs: iD's built in, and JOSM preset files or Mapache
    /// packs added (on, off, removed); add one from a file or an address.
    fn presets(&mut self, ui: &mut egui::Ui, st: &State, out: &mut Vec<Out>) {
        crate::theme::group_title(ui, tr("Presets"), Some(tr("The feature types offered when tagging. Add JOSM preset files (.xml, like those on the JOSM wiki) or Mapache packs (.json); they're kept in the settings folder.")));
        for (pack, on) in st.editor.presets.packs() {
            ui.horizontal(|ui| {
                let mut enabled = on;
                let builtin = pack.id == "id-tagging-schema";
                let name = if builtin { tr("iD tagging schema (built in)").to_string() } else { pack.name.clone() };
                if ui.checkbox(&mut enabled, crate::theme::strong(name, crate::theme::size::BODY)).changed() {
                    out.push(Out::Call(ActionCall::new("preset.set_pack_enabled", json!({ "id": pack.id, "enabled": enabled }))));
                }
                ui.label(crate::theme::hint(crate::i18n::trn("{n} preset", "{n} presets", pack.presets.len())));
                if !builtin {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if crate::theme::icon_button(ui, "trash-2").on_hover_text(tr("Remove this pack")).clicked() {
                            out.push(Out::Call(ActionCall::new("preset.remove_pack", json!({ "id": pack.id }))));
                        }
                    });
                }
            });
        }
        ui.add_space(crate::theme::space::M);
        if ui.button(icons::with("file-plus", tr("Add a preset file…"))).clicked() {
            out.push(Out::App("app.add_preset_pack"));
        }
        ui.add_space(crate::theme::space::M);
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.preset_url).hint_text(tr("…or its address (https://…)")).desired_width(340.0));
            let ok = self.preset_url.trim().starts_with("http");
            if ui.add_enabled(ok, egui::Button::new(icons::with("cloud-download", tr("Add")))).clicked() {
                out.push(Out::Call(ActionCall::new("preset.add_pack", json!({ "url": self.preset_url.trim() }))));
                self.preset_url.clear();
            }
        });
    }
}

fn modules(ui: &mut egui::Ui, st: &State, out: &mut Vec<Out>, confirm: &mut Option<String>, url: &mut String, accept_url: &mut bool) {
    let all: Vec<_> = st.editor.modules().collect();
    let on = all.iter().filter(|(_, e)| *e).count();
    // How many are on in view, what they are in the (i).
    ui.horizontal(|ui| {
        ui.label(crate::theme::strong(tr("Modules"), crate::theme::size::TITLE));
        ui.label(crate::theme::hint(crate::i18n::trnf("{on} of {n} on", "{on} of {n} on", all.len(), &[("on", &on)])));
        crate::theme::info(ui, tr("Optional parts of the editor: each brings its own tools, checks and panels."));
    });
    ui.add_space(crate::theme::space::M);
    for (info, enabled) in all {
        // Each module a card of its own; its options folded until wanted.
        crate::theme::toggle_card(ui, enabled).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let mut on = enabled;
                let name = crate::theme::strong(tr(info.name), crate::theme::size::SECTION);
                if ui.checkbox(&mut on, if enabled { name } else { name.weak() }).changed() {
                    out.push(Out::SetModule(info.id.to_string(), on));
                }
                if enabled {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        crate::theme::pill(ui, tr("On"));
                    });
                }
            });
            ui.label(crate::theme::hint(tr(info.description)));
            let options = match info.id {
                "sidewalks" => Some(tr("Street widths by kind")),
                "lanes" => Some(tr("Driving side")),
                "ontology" => Some(tr("Packs and catalog")),
                _ => None,
            };
            if let Some(title) = options.filter(|_| enabled)
                && crate::theme::collapsible_with(ui, &format!("settings.module.{}", info.id), title, None, false, |ui| {
                    if info.id == "sidewalks" {
                        crate::theme::info(ui, tr("For streets without width or lanes tags: sidewalks go half this width plus the distance beyond the kerb from their axis."));
                    }
                })
            {
                match info.id {
                    "sidewalks" => road_widths(ui, st, out),
                    "lanes" => driving_side(ui, st, out),
                    "ontology" => ontologies(ui, out, confirm, url, accept_url),
                    _ => {}
                }
            }
        });
        ui.add_space(crate::theme::space::S);
    }
}

/// The ontology module's packs: each on or off, removed or updated, with
/// what its conversion didn't understand; the catalog to install from
/// (a licence that isn't open is accepted first); a file, an address, or
/// a pack made from the offline wiki or the presets.
fn ontologies(ui: &mut egui::Ui, out: &mut Vec<Out>, confirm: &mut Option<String>, url: &mut String, accept_url: &mut bool) {
    let packs = mapache_mod_ontology::listed();
    let (cat, origin) = mapache_mod_ontology::catalog::current();
    let lang = mapache_mod_ontology::language();
    let busy = mapache_mod_ontology::installing();
    ui.add_space(crate::theme::space::S);
    if let Some(what) = &busy {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(crate::theme::hint(trf("Installing {what}…", &[("what", what)])));
        });
    }
    if packs.is_empty() {
        ui.label(crate::theme::hint(tr("No ontology packs yet: install one from the catalog below, add a file, or make one from the OSM wiki or the presets.")));
    }
    for p in packs.iter() {
        let newer = p.catalog.as_ref().and_then(|c| cat.entry(c)).filter(|e| e.version != p.version);
        ui.horizontal(|ui| {
            let mut on = p.enabled;
            if ui.checkbox(&mut on, crate::theme::strong(&p.name, crate::theme::size::BODY)).changed() {
                out.push(Out::Call(ActionCall::new("ontology.enable", json!({ "id": p.id, "on": on }))));
            }
            let mut about = trn("{n} class", "{n} classes", p.classes);
            if !p.licence.is_empty() {
                about = format!("{about} · {}", p.licence);
            }
            ui.label(crate::theme::hint(about));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if crate::theme::icon_button(ui, "trash-2").on_hover_text(tr("Remove this pack")).clicked() {
                    out.push(Out::Call(ActionCall::new("ontology.remove", json!({ "id": p.id }))));
                }
                if !mapache_mod_ontology::export::no_derivatives(&p.licence)
                    && crate::theme::icon_button(ui, "file-output").on_hover_text(tr("Export as OWL + SHACL (Turtle)…")).clicked()
                {
                    out.push(Out::ExportOntology(p.id.clone()));
                }
                if let Some(e) = newer
                    && ui.add_enabled(busy.is_none(), egui::Button::new(icons::with("refresh-cw", &trf("Update to {version}", &[("version", &e.version)]))).small()).clicked()
                {
                    out.push(Out::InstallOntology(json!({ "id": e.id, "accept_licence": true })));
                }
            });
        });
        ui.indent(("onto_about", &p.id), |ui| {
            if !p.attribution.is_empty() {
                ui.label(crate::theme::hint(&p.attribution));
            }
            if !p.report.is_empty() {
                egui::CollapsingHeader::new(crate::theme::hint(trn("{n} thing its conversion didn't understand", "{n} things its conversion didn't understand", p.report.len())))
                    .id_salt(("onto_report", &p.id))
                    .show(ui, |ui| {
                        for line in &p.report {
                            ui.label(crate::theme::hint(line));
                        }
                    });
            }
        });
    }

    // The catalog.
    crate::theme::section_title(ui, tr("Catalog"), None, |ui| {
        let state = mapache_mod_ontology::catalog::refresh_state();
        let running = state == mapache_mod_ontology::catalog::Refresh::Running;
        if ui.add_enabled(!running, egui::Button::new(icons::with("refresh-cw", tr("Check for newer"))).small()).on_hover_text(tr("Fetch the newest catalog from Mapache's repository")).clicked() {
            let ctx = ui.ctx().clone();
            mapache_mod_ontology::catalog::refresh_in_background(move || ctx.request_repaint());
        }
    });
    let from = match (origin, mapache_mod_ontology::catalog::refresh_state()) {
        (_, mapache_mod_ontology::catalog::Refresh::Running) => tr("Checking for a newer catalog…").to_string(),
        (mapache_mod_ontology::catalog::Origin::Remote, _) => tr("The newest catalog, from Mapache's repository").to_string(),
        (_, mapache_mod_ontology::catalog::Refresh::Failed(e)) => trf("The catalog built into Mapache (the repository couldn't be reached: {e})", &[("e", &e)]),
        _ => tr("The catalog built into Mapache").to_string(),
    };
    ui.label(crate::theme::hint(from));
    for e in &cat.entries {
        let installed = packs.iter().any(|p| p.catalog.as_deref() == Some(&e.id) || p.id == e.id);
        let open = mapache_mod_ontology::catalog::permissive(&e.licence);
        ui.add_space(crate::theme::space::XS);
        ui.horizontal(|ui| {
            ui.label(crate::theme::strong(e.name.get(&lang).unwrap_or(&e.id), crate::theme::size::BODY));
            ui.label(crate::theme::hint(format!("{} · {}", e.version, e.licence)));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if installed {
                    ui.label(crate::theme::hint(tr("Installed")));
                } else if ui.add_enabled(busy.is_none(), egui::Button::new(icons::with("download", tr("Install"))).small()).clicked() {
                    if open {
                        out.push(Out::InstallOntology(json!({ "id": e.id })));
                    } else {
                        *confirm = Some(e.id.clone());
                    }
                }
            });
        });
        ui.indent(("onto_entry", &e.id), |ui| {
            if let Some(d) = e.description.get(&lang) {
                ui.label(crate::theme::hint(d));
            }
            if confirm.as_deref() == Some(e.id.as_str()) {
                ui.label(trf("{licence}: Mapache downloads it from its source for your own use and converts it on this computer; it isn't shared.", &[("licence", &e.licence)]));
                ui.horizontal(|ui| {
                    if ui.add_enabled(busy.is_none(), egui::Button::new(tr("Accept and install"))).clicked() {
                        out.push(Out::InstallOntology(json!({ "id": e.id, "accept_licence": true })));
                        *confirm = None;
                    }
                    if ui.button(tr("Cancel")).clicked() {
                        *confirm = None;
                    }
                });
            }
        });
    }

    // Others.
    ui.add_space(crate::theme::space::M);
    ui.horizontal(|ui| {
        ui.label(crate::theme::strong(tr("Other ontologies"), crate::theme::size::SECTION));
        crate::theme::info(ui, tr("Mapache packs (.json), OWL + SHACL (Turtle .ttl, OWL/XML .owl) or OpenSidewalks-style JSON Schema; they're converted on this computer."));
    });
    ui.horizontal(|ui| {
        ui.add(egui::TextEdit::singleline(url).hint_text(tr("An address (https://…)")).desired_width(300.0));
        let ok = url.trim().starts_with("http") && busy.is_none();
        if ui.add_enabled(ok, egui::Button::new(icons::with("cloud-download", tr("Install")))).clicked() {
            out.push(Out::InstallOntology(json!({ "url": url.trim(), "accept_licence": *accept_url })));
            url.clear();
        }
    });
    ui.checkbox(accept_url, crate::theme::hint(tr("Accept its licence if it isn't open (for your own use)")));
    ui.horizontal_wrapped(|ui| {
        if ui.button(icons::with("file-plus", tr("Add a pack file…"))).clicked() {
            out.push(Out::App("app.add_ontology_pack"));
        }
        if ui.button(icons::with("book-open", tr("Make from the OSM wiki"))).on_hover_text(tr("Uses the wiki downloaded for offline use")).clicked() {
            out.push(Out::Call(ActionCall::new("ontology.generate", json!({ "source": "wiki" }))));
        }
        if ui.button(icons::with("shapes", tr("Make from the presets"))).clicked() {
            out.push(Out::Call(ActionCall::new("ontology.generate", json!({ "source": "presets" }))));
        }
    });
}

/// The lanes module's side traffic drives on: by place, or one side
/// everywhere.
fn driving_side(ui: &mut egui::Ui, st: &State, out: &mut Vec<Out>) {
    ui.horizontal(|ui| {
        ui.label(tr("Traffic drives on"));
        for (v, name) in [("", "Side of the place"), ("right", "Right"), ("left", "Left")] {
            if ui.add(egui::Button::selectable(st.driving_side == v, tr(name))).clicked() && st.driving_side != v {
                out.push(Out::SetDrivingSide(v.to_string()));
            }
        }
    });
}

/// The sidewalks module's road widths by kind: where a street says
/// neither width=* nor lanes=*, its sidewalks are drawn from these.
fn road_widths(ui: &mut egui::Ui, st: &State, out: &mut Vec<Out>) {
    let mut widths = st.road_widths.clone();
    let mut changed = false;
    egui::Grid::new("sidewalk_road_widths").num_columns(3).spacing([crate::theme::space::M, crate::theme::space::XS]).show(ui, |ui| {
        for (kind, default) in mapache_mod_sidewalks::crossings::DEFAULT_WIDTHS {
            let label = match *kind {
                "motorway" => tr("Motorway"),
                "trunk" => tr("Trunk road"),
                "primary" => tr("Primary road"),
                "secondary" => tr("Secondary road"),
                "tertiary" => tr("Tertiary road"),
                "residential" => tr("Residential street"),
                "unclassified" => tr("Minor road"),
                "living_street" => tr("Living street"),
                _ => tr("Other roads"),
            };
            ui.label(label);
            let mut v = widths.get(*kind).copied().unwrap_or(*default) as f32;
            if ui.add(egui::DragValue::new(&mut v).range(2.0..=40.0).speed(0.1).fixed_decimals(1).suffix(" m")).changed() {
                widths.insert(kind.to_string(), ((v * 10.0).round() / 10.0) as f64);
                changed = true;
            }
            if widths.contains_key(*kind) {
                if ui.small_button(icons::icon("rotate-ccw")).on_hover_text(trf("Back to {v} m", &[("v", &format!("{default:.1}"))])).clicked() {
                    widths.remove(*kind);
                    changed = true;
                }
            } else {
                ui.label("");
            }
            ui.end_row();
        }
    });
    if changed {
        out.push(Out::SetRoadWidths(widths));
    }
}

/// What a drag on empty map and two fingers on a trackpad do.
fn mouse(ui: &mut egui::Ui, st: &State, out: &mut Vec<Out>) {
    crate::theme::group_title(ui, tr("Mouse and trackpad"), None);
    // Keys as the app shows them (⌘ ⇧ ⌥ on macOS).
    let (shift, alt, cmd) = (icons::shortcut("Shift"), icons::shortcut("Alt"), icons::shortcut("Cmd"));
    egui::Grid::new("mouse_settings").num_columns(2).spacing([crate::theme::space::L, crate::theme::space::M]).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(tr("Drag on empty map"));
            crate::theme::info(ui, crate::i18n::trf("Either way, {shift} + drag selects with a box and {alt} + drag with a lasso; dragging an object moves it; the right or middle button, or Space + drag, move the map.", &[("shift", &shift), ("alt", &alt)]));
        });
        let mut pans = st.drag_pans;
        if crate::theme::switch(ui, &mut pans, tr("Select"), tr("Move the map")).changed() {
            out.push(Out::SetDragPans(pans));
        }
        ui.end_row();
        ui.horizontal(|ui| {
            ui.label(tr("Two fingers on a trackpad"));
            crate::theme::info(ui, crate::i18n::trf("Pinching zooms, and so does {cmd} + scrolling. A trackpad that scrolls in steps, as a mouse wheel does, can't be told apart from one: it zooms.", &[("cmd", &cmd)]));
        });
        let mut pad = st.pad_pans;
        if crate::theme::switch(ui, &mut pad, tr("Zoom"), tr("Move the map")).changed() {
            out.push(Out::SetPadPans(pad));
        }
        ui.end_row();
    });
}

fn map(ui: &mut egui::Ui, st: &State, out: &mut Vec<Out>) {
    crate::theme::group_title(ui, tr("Map style"), Some(tr("Styles are MapCSS, as JOSM's: node/way/area/relation selectors with tag conditions (also regexes, numbers, classes, zoom ranges, parent > child, the style's options); color, width, z-index (draw layer 0–9), casings, dashes, fills, symbol shapes and outlines, icons, text labels, visibility. Rules Mapache can't draw yet are left out. The canvas block sets the background and selection colors. See crates/render/styles/ for the built-in ones.")));
    let style = st.editor.view.style.as_str();
    ui.horizontal(|ui| {
        for (id, icon, label) in [("dark", "moon", "Dark"), ("light", "sun", "Light"), ("wireframe", "scan", "Wireframe")] {
            if ui.add(egui::Button::selectable(style == id, icons::with(icon, tr(label)))).clicked() {
                out.push(Out::Call(ActionCall::new("map.style", json!({ "style": id }))));
            }
        }
        let custom = !matches!(style, "dark" | "light" | "wireframe");
        let label = if custom { std::path::Path::new(style).file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default() } else { "MapCSS file…".into() };
        if ui.add(egui::Button::selectable(custom, icons::with("file-code", &label))).on_hover_text(tr("Use a MapCSS style (a subset of JOSM's)")).clicked() {
            out.push(Out::App("app.open_style"));
        }
    });
    // A style from a file: its options.
    if let Some(opts) = st.style_options.get(&format!("main:{style}")).filter(|o| !o.is_empty() && !matches!(style, "dark" | "light" | "wireframe")) {
        let mut values = st.main_style_options.get(style).cloned().unwrap_or_default();
        let title = std::path::Path::new(style).file_stem().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
        if style_options_ui(ui, "style_opts:main", &title, opts, &mut values) {
            out.push(Out::SetStyleOptions(style.to_string(), values));
        }
    }
    crate::theme::group_gap(ui);
    // JOSM styles over the map style.
    crate::theme::group_title(ui, tr("Style layers"), Some(tr("JOSM map paint styles drawn over the map style, in this order (the last one on top).")));
    let mut layers = st.style_layers.to_vec();
    let mut changed = false;
    let mut remove = None;
    let mut swap = None;
    let n = layers.len();
    for (i, l) in layers.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            changed |= ui.checkbox(&mut l.enabled, &l.title).changed();
            if let Some((rules, skipped)) = st.style_stats.get(&l.id) {
                ui.label(crate::theme::hint(if *skipped > 0 { crate::i18n::trnf("{n} rule ({m} not supported)", "{n} rules ({m} not supported)", *rules, &[("m", skipped)]) } else { crate::i18n::trn("{n} rule", "{n} rules", *rules) }));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if crate::theme::icon_button(ui, "trash-2").on_hover_text(tr("Remove this style")).clicked() {
                    remove = Some(i);
                }
                if crate::theme::icon_button_if(ui, i + 1 < n, "chevron-down").on_hover_text(tr("Move down")).clicked() {
                    swap = Some((i, i + 1));
                }
                if crate::theme::icon_button_if(ui, i > 0, "chevron-up").on_hover_text(tr("Move up")).clicked() {
                    swap = Some((i, i - 1));
                }
            });
        });
        // The style's own options, by group.
        if let Some(opts) = st.style_options.get(&l.id).filter(|o| !o.is_empty() && l.enabled) {
            changed |= style_options_ui(ui, &format!("style_opts:{}", l.id), &l.title, opts, &mut l.options);
        }
    }
    if let Some((a, b)) = swap {
        layers.swap(a, b);
        changed = true;
    }
    if let Some(i) = remove {
        layers.remove(i);
        changed = true;
    }
    if changed {
        out.push(Out::SetStyleLayers(layers));
    }
    if ui.button(icons::with("palette", tr("Get JOSM styles…"))).clicked() {
        out.push(Out::App("app.style_catalog"));
    }
    crate::theme::group_gap(ui);
    crate::theme::group_title(ui, tr("At start"), None);
    let mut layer = st.start_layer;
    ui.horizontal(|ui| {
        if ui.checkbox(&mut layer, tr("An empty layer to draw on")).changed() {
            out.push(Out::SetStartLayer(layer));
        }
        crate::theme::info(ui, tr("When Mapache opens with no file, and for a new session; it gives way to the first file opened while it is still empty."));
    });
    let mut start = st.start_window;
    ui.horizontal(|ui| {
        if ui.checkbox(&mut start, tr("The start window")).changed() {
            out.push(Out::SetStartWindow(start));
        }
        crate::theme::info(ui, tr("Recent files and downloads, picking up where you left off, a tip; also in Help > Start Window. Unsaved edits to recover are offered either way."));
    });
    crate::theme::group_gap(ui);
    crate::theme::group_title(ui, tr("Background at start"), Some(tr("Shown when Mapache opens; more imagery is in Layers → Add.")));
    ui.horizontal_wrapped(|ui| {
        if ui.add(egui::Button::selectable(st.start_imagery.is_none(), "None")).clicked() {
            out.push(Out::SetStartImagery(None));
        }
        for s in crate::imagery::builtin() {
            if ui.add(egui::Button::selectable(st.start_imagery == Some(s.id.as_str()), icons::with("image", &s.name))).clicked() {
                out.push(Out::SetStartImagery(Some(s.id.clone())));
            }
        }
    });
    crate::theme::group_gap(ui);
    crate::theme::group_title(ui, tr("Filters"), None);
    let n = st.editor.view.filters.filters.iter().filter(|f| f.enabled).count();
    ui.horizontal(|ui| {
        ui.label(crate::i18n::trn("{n} active", "{n} active", n));
        if ui.button(tr("Open the View tab")).clicked() {
            out.push(Out::App("ui.show_view"));
        }
    });
}

/// A style's options (`setting::`) as checkboxes, by group, folded under
/// "<style>: options". True when one changed (`values` keeps only those
/// that differ from the default).
fn style_options_ui(ui: &mut egui::Ui, id: &str, title: &str, opts: &[mapache_render::mapcss::StyleSetting], values: &mut std::collections::BTreeMap<String, bool>) -> bool {
    let mut changed = false;
    if crate::theme::collapsible_with(ui, id, trf("{style}: options", &[("style", &title)]), Some(opts.len()), false, |_| {}) {
        let mut group: Option<&str> = None;
        for o in opts {
            if o.group.as_deref() != group {
                group = o.group.as_deref();
                if let Some(g) = group {
                    ui.add_space(crate::theme::space::XS);
                    ui.label(crate::theme::hint(g));
                }
            }
            let mut on = values.get(&o.name).copied().unwrap_or(o.default);
            if ui.checkbox(&mut on, &o.label).changed() {
                if on == o.default {
                    values.remove(&o.name);
                } else {
                    values.insert(o.name.clone(), on);
                }
                changed = true;
            }
        }
    }
    changed
}

fn on_label(on: &str) -> &'static str {
    match on {
        "node" => tr("points"),
        "way" => tr("ways"),
        "area" => tr("areas"),
        "relation" => tr("relations"),
        _ => tr("any object"),
    }
}

fn must_label(m: &str) -> &'static str {
    match m {
        "not_have" => tr("must not have the key"),
        "one_of" => tr("value must be one of"),
        "match" => tr("value must match"),
        "not_with" => tr("can't go with the key"),
        _ => tr("must have the key"),
    }
}

fn sev_label(s: &str) -> &'static str {
    match s {
        "error" => tr("Error"),
        "info" => tr("Info"),
        _ => tr("Warning"),
    }
}
