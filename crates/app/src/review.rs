//! Review before upload: a dialog over the map. Shows what
//! will be sent (the map highlights it: created green, modified amber,
//! deleted red), the validator's verdict, and the changeset comment,
//! suggested from the changes, and source, only what the user writes.

use eframe::egui::{self, Color32, RichText, Vec2};
use mapache_core::{Changes, Prim};
use mapache_editor::review::{ChangeItem, ChangeKind, Review};
use mapache_editor::{ActionCall, Editor};
use mapache_validator::Severity;
use serde_json::json;

use crate::icons;
use crate::i18n::{tr, trf, trn};

/// What a change does, by color: the theme's status colors.
pub const CREATED: Color32 = crate::theme::GOOD;
pub const MODIFIED: Color32 = crate::theme::WARNING;
pub const DELETED: Color32 = crate::theme::ERROR;

/// The same colors for text: the theme's, darker on the light theme.
pub fn ink(ui: &egui::Ui, c: Color32) -> Color32 {
    match c {
        CREATED => crate::theme::good(ui),
        MODIFIED => crate::theme::warning(ui),
        DELETED => crate::theme::error(ui),
        other => other,
    }
}

pub fn kind_color(k: ChangeKind) -> Color32 {
    match k {
        ChangeKind::Created => CREATED,
        ChangeKind::Modified => MODIFIED,
        ChangeKind::Deleted => DELETED,
    }
}

#[derive(Default)]
pub struct ReviewPanel {
    pub open: bool,
    comment: String,
    /// The user typed a comment: stop replacing it with suggestions.
    comment_edited: bool,
    source: String,
    /// Ask other mappers to look over the edits (review_requested=yes).
    review_requested: bool,
    /// More changeset tags typed in (kept for the next uploads of the
    /// session: a campaign's hashtags…).
    extra_tags: Vec<(String, String)>,
    filter: Option<ChangeKind>,
    /// Upload only the selected objects' changes (and the new objects
    /// they need), as JOSM's Upload Selection.
    pub only_selection: bool,
    /// (layer uid, data generation, selection) the cache describes.
    key: Option<(u64, u64, u64)>,
    review: Review,
    pub changes: Changes,
    /// All the layer's changes, and those of the selection.
    total: usize,
    in_selection: usize,
    /// Links to the changesets of the last upload.
    pub last_changesets: Vec<(u64, String)>,
    /// Upload into this open changeset of the mapper's (else a new one).
    pub upload_into: Option<u64>,
    /// Upload as this account of the server's (its display name; else the
    /// default).
    pub upload_as: Option<String>,
    /// Leave the changeset open after uploading.
    keep_open: bool,
}

/// What the panel asks the app to do.
pub enum Out {
    Call(ActionCall),
    App(&'static str),
    /// Frame an area (deleted objects can't be selected).
    Zoom(mapache_core::BBox),
    /// Sign out of this account (its display name) on the server.
    SignOut(String),
    /// The pointer is on this changed object's row: the map shows how it
    /// was before.
    Hover(Prim),
    /// Undo an agent's last steps (how many).
    UndoAgent(usize),
}

/// A choice among a server's accounts (`names`, in the order added;
/// `default`: which is the default) for one thing (an upload, a note):
/// `chosen` None is the default. Whether it changed.
pub(crate) fn account_picker(ui: &mut egui::Ui, id: &str, label: &str, names: &[&str], default: usize, chosen: &mut Option<String>) -> bool {
    let current: &str = names.iter().copied().find(|n| chosen.as_deref() == Some(*n)).or(names.get(default).copied()).unwrap_or("");
    let mut changed = false;
    ui.label(label);
    egui::ComboBox::from_id_salt(id).selected_text(current).show_ui(ui, |ui| {
        for (i, name) in names.iter().enumerate() {
            let text = if i == default { trf("{user} (default)", &[("user", name)]) } else { name.to_string() };
            if ui.selectable_label(*name == current, text).clicked() && *name != current {
                *chosen = (i != default).then(|| name.to_string());
                changed = true;
            }
        }
    });
    changed
}

/// Who uploads, as the panel needs to show it.
pub struct AccountView<'a> {
    pub server: &'a str,
    /// The server's site, for the user's profile link.
    pub web: &'a str,
    pub live: bool,
    /// OpenGeofiction: a real map too, shown as one.
    pub ogf: bool,
    /// The account uploads go as (the one picked, else the default).
    pub user: Option<&'a str>,
    /// Every account signed in on that server, in the order added: more
    /// than one gives a choice.
    pub accounts: Vec<&'a str>,
    /// Which of them is the default.
    pub default: usize,
    /// This build has an app registration there to sign in with.
    pub can_sign_in: bool,
    pub busy: bool,
    /// Why the active layer can't go to this server (data from another).
    pub blocker: Option<String>,
    /// The mapper's open changesets (id, comment, changes so far).
    pub open_changesets: Vec<(u64, String, usize)>,
}

impl ReviewPanel {
    pub fn open(&mut self) {
        self.open = true;
        self.key = None;
    }

    /// Open on all the layer's changes, or only the selection's.
    pub fn open_with(&mut self, only_selection: bool) {
        self.only_selection = only_selection;
        self.open();
    }

    pub fn close(&mut self) {
        self.open = false;
        self.changes = Changes::default();
        self.key = None;
    }

    /// Recompute when the data changed (the panel stays open while
    /// fixing issues).
    /// Returns true when the changes were recomputed.
    pub fn refresh(&mut self, editor: &Editor) -> bool {
        let Some(l) = editor.layer() else {
            let had = self.key.take().is_some();
            self.review = Review::default();
            self.changes = Changes::default();
            return had;
        };
        let sel = crate::cache::hash_of(&(&l.selection, self.only_selection));
        let key = (l.uid, l.ds.generation(), sel);
        if self.key == Some(key) {
            return false;
        }
        self.key = Some(key);
        let all = l.ds.changes();
        let selected = if l.selection.is_empty() { Changes::default() } else { l.ds.changes_of(l.selection.iter().copied()) };
        self.total = all.len();
        self.in_selection = selected.len();
        self.changes = if self.only_selection { selected } else { all };
        self.review = mapache_editor::review::review(&l.ds, &editor.presets, &self.changes);
        if !self.comment_edited {
            self.comment = self.review.comment.clone();
        }
        true
    }

    pub fn comment(&self) -> &str {
        self.comment.trim()
    }

    pub fn source(&self) -> &str {
        self.source.trim()
    }

    pub fn review_requested(&self) -> bool {
        self.review_requested
    }

    pub fn extra_tags(&self) -> &[(String, String)] {
        &self.extra_tags
    }

    /// Where the upload goes: the chosen open changeset (if it still is),
    /// else a new one; and whether to leave it open.
    /// Leave the changeset open after uploading.
    pub fn keep_open(&self) -> bool {
        self.keep_open
    }

    /// The changeset's tags: those the fields above make (shown, edited
    /// there), then the user's own, editable, removable, and one more.
    fn changeset_tags(&mut self, ui: &mut egui::Ui) {
        if !crate::theme::collapsible(ui, "review.changeset_tags", tr("Changeset tags"), Some(self.extra_tags.len() + 2), |_| {}) {
            return;
        }
        // Tight rows inside the list only, not in the panel after it.
        ui.scope(|ui| self.changeset_tag_rows(ui));
    }

    fn changeset_tag_rows(&mut self, ui: &mut egui::Ui) {
        let made = mapache_io::upload::default_tags(&self.comment, &self.source, self.review_requested);
        let mono = egui::TextStyle::Monospace;
        // Key a third, value the rest, the remove button at the end.
        let gap = crate::theme::space::S;
        let bin = crate::theme::ROW;
        let full = ui.available_width();
        let key_w = (full * 0.34).max(90.0);
        let val_w = (full - key_w - bin - 2.0 * gap).max(60.0);
        ui.spacing_mut().item_spacing = egui::vec2(gap, crate::theme::space::XS);
        for (k, v) in &made {
            let overridden = self.extra_tags.iter().any(|(ek, ev)| ek.trim() == k && !ev.trim().is_empty());
            let text = |s: &str| {
                let t = RichText::new(s).monospace().weak();
                if overridden { t.strikethrough() } else { t }
            };
            // Left-aligned in their columns, with the editable ones' inset.
            let cell = |ui: &mut egui::Ui, w: f32, t: RichText, tip: &str| {
                ui.allocate_ui_with_layout(egui::vec2(w, crate::theme::ROW), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.set_min_width(w);
                    ui.add_space(crate::theme::space::S);
                    ui.add(egui::Label::new(t).truncate()).on_hover_text(tip);
                });
            };
            ui.horizontal(|ui| {
                cell(ui, key_w, text(k), &tr("Set by the fields above"));
                cell(ui, val_w, text(v), v);
            });
        }
        let mut remove = None;
        for (i, (k, v)) in self.extra_tags.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                ui.add_sized([key_w, crate::theme::ROW], egui::TextEdit::singleline(k).font(mono.clone()).hint_text(tr("key")));
                ui.add_sized([val_w, crate::theme::ROW], egui::TextEdit::singleline(v).font(mono.clone()).hint_text(tr("value")));
                if ui.add_sized([bin, crate::theme::ROW], egui::Button::new(icons::icon("trash-2")).frame(false)).on_hover_text(tr("Remove this tag")).clicked() {
                    remove = Some(i);
                }
            });
        }
        if let Some(i) = remove {
            self.extra_tags.remove(i);
        }
        ui.add_space(crate::theme::space::S);
        if ui.small_button(icons::with("plus", tr("Add a tag"))).on_hover_text(tr("hashtags, locale, imagery_used… (same key as one above: replaces it)")).clicked() {
            self.extra_tags.push((String::new(), String::new()));
        }
    }

    /// A comment suggested by another tool (remote control): it counts as
    /// written by the user, so suggestions don't replace it. The source is
    /// never filled in for the user.
    pub fn set_hints(&mut self, comment: Option<String>) {
        if let Some(c) = comment {
            self.comment = c;
            self.comment_edited = true;
        }
    }

    /// After a successful upload: next changes get a fresh suggestion.
    pub fn uploaded(&mut self) {
        self.comment_edited = false;
        self.key = None;
    }

    fn account_ui(&mut self, ui: &mut egui::Ui, acc: &AccountView, out: &mut Vec<Out>) {
        egui::Frame::group(ui.style()).inner_margin(crate::theme::space::M).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let real = acc.live || acc.ogf;
            let server = if real { RichText::new(tr(acc.server)).color(ink(ui, DELETED)).strong() } else { RichText::new(tr(acc.server)) };
            ui.horizontal(|ui| {
                ui.label(RichText::new(icons::icon(if acc.live { "globe" } else if acc.ogf { "map" } else { "flask-conical" })));
                ui.label(server);
            });
            match acc.user {
                Some(u) => {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(icons::icon("user")));
                        if acc.accounts.len() > 1 {
                            // TRANSLATORS: the account a changeset is uploaded as.
                            if account_picker(ui, "upload_as", &tr("Upload as"), &acc.accounts, acc.default, &mut self.upload_as) {
                                // Its own open changesets, not the other's.
                                self.upload_into = None;
                            }
                        } else {
                            crate::theme::user_link(ui, acc.web, u);
                        }
                        if ui.small_button(tr("Sign out")).on_hover_text(trf("Sign out of {user}", &[("user", &u)])).clicked() {
                            out.push(Out::SignOut(u.to_string()));
                        }
                    });
                }
                None if !acc.can_sign_in => {
                    ui.label(crate::theme::hint(tr("This build can't sign in to this server: it was built without an app registration there.")));
                }
                None => {
                    ui.horizontal(|ui| {
                        if ui.add_enabled(!acc.busy, egui::Button::new(icons::with("log-in", tr("Sign in…")))).on_hover_text(tr("Opens the server's sign-in page in your browser")).clicked() {
                            out.push(Out::App("app.sign_in"));
                        }
                        ui.label(crate::theme::hint(tr("needed to upload")));
                    });
                }
            }
        });
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, editor: &Editor, acc: &AccountView) -> Vec<Out> {
        let mut out = Vec::new();
        let Some(l) = editor.layer() else {
            ui.label(RichText::new(tr("No data layer")).weak());
            return out;
        };
        let (c, m, d) = self.review.counts;
        if c + m + d == 0 && !self.last_changesets.is_empty() {
            ui.label(RichText::new(icons::with("circle-check", tr("Uploaded"))).color(ink(ui, CREATED)));
            for (id, url) in &self.last_changesets {
                ui.hyperlink_to(trf("Changeset {id} ↗", &[("id", id)]), url);
            }
            if let Some((task, _)) = editor.task_check() {
                ui.add_space(crate::theme::space::S);
                ui.label(crate::theme::hint(tr("Done with the task? Mark it as mapped in the Tasking Manager.")));
                task_row(ui, &l.ds, &task, &[], &mut out);
            }
            ui.add_space(crate::theme::space::M);
        }
        // Only the selection: offered while the selection has changes of
        // its own, among others (and kept to be turned off).
        if self.only_selection || (self.in_selection > 0 && self.in_selection < self.total) {
            let label = trf("Only the selection: {n} of {total} changes", &[("n", &self.in_selection), ("total", &self.total)]);
            if ui
                .checkbox(&mut self.only_selection, label)
                .on_hover_text(tr("Upload the selected objects' changes, with the new objects they need (a new way's nodes…); the rest stays to upload later"))
                .changed()
            {
                self.key = None;
            }
            ui.add_space(crate::theme::space::S);
        }
        if c + m + d == 0 {
            let empty = if self.only_selection { tr("Nothing to upload: the selected objects have no changes.") } else { tr("Nothing to upload: this layer has no changes.") };
            ui.label(RichText::new(empty).weak());
            return out;
        }

        // Two columns: what is sent and how (left), the changes (right).
        let h = ui.available_height();
        let left_w = (ui.available_width() * 0.5).clamp(300.0, 460.0);
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(Vec2::new(left_w, h), egui::Layout::top_down(egui::Align::Min), |ui| {
                egui::ScrollArea::vertical().id_salt("review_summary").auto_shrink([false, false]).show(ui, |ui| {
                    // ---- counts, also filters for the list below
                    // The chips count what the list shows (a way's new
                    // nodes go with it).
                    kind_filters(ui, self.review.listed(), &mut self.filter);
                    ui.add_space(crate::theme::space::M);

                    // ---- conflicts with the server
                    if !editor.conflicts.is_empty() {
                        conflicts_ui(ui, editor, &mut out);
                        ui.add_space(crate::theme::space::M);
                    }

                    // ---- validator verdict
                    // Only the issues about what is sent count (all of them when
                    // everything is).
                    let sent: std::collections::HashSet<Prim> = self.changes.created.iter().chain(&self.changes.modified).chain(&self.changes.deleted).copied().collect();
                    let issues: Vec<_> = editor.issues().iter().filter(|i| !self.only_selection || i.prims.is_empty() || i.prims.iter().any(|p| sent.contains(p))).collect();
                    let errors = issues.iter().filter(|i| i.severity == Severity::Error).count();
                    let warnings = issues.iter().filter(|i| i.severity == Severity::Warning).count();
                    let (icon, color, text) = if errors > 0 {
                        ("circle-x", DELETED, trn("{n} error must be fixed before uploading", "{n} errors must be fixed before uploading", errors))
                    } else if warnings > 0 {
                        ("triangle-alert", MODIFIED, trn("{n} warning: worth a look", "{n} warnings: worth a look", warnings))
                    } else {
                        ("circle-check", CREATED, tr("No problems found").to_string())
                    };
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(icons::with(icon, &text)).color(ink(ui, color)));
                        if errors + warnings > 0 && ui.small_button(tr("Show")).clicked() {
                            out.push(Out::App("ui.show_issues"));
                        }
                    });
                    ui.add_space(crate::theme::space::M);

                    // ---- the Tasking Manager task being mapped
                    if let Some((task, outside)) = editor.task_check() {
                        task_row(ui, &l.ds, &task, &outside, &mut out);
                        ui.add_space(crate::theme::space::M);
                    }

                    // ---- changeset
                    crate::theme::section_title(ui, tr("Comment"), None, |_| {});
                    let r = ui.add(
                        egui::TextEdit::multiline(&mut self.comment)
                            .desired_rows(3)
                            .desired_width(f32::INFINITY)
                            .hint_text(tr("Describe what you changed and why")),
                    );
                    if r.changed() {
                        self.comment_edited = true;
                    }
                    ui.horizontal(|ui| {
                        let n = self.comment.chars().count();
                        ui.label(crate::theme::hint(format!("{n}/255")).color(if n > 255 { crate::theme::error(ui) } else { ui.visuals().weak_text_color() }));
                        if self.comment_edited && ui.small_button(tr("Use suggestion")).clicked() {
                            self.comment = self.review.comment.clone();
                            self.comment_edited = false;
                        }
                    });
                    // AI agents made some of it: offered, never written by
                    // itself (ADR 0014).
                    let agents = l.history.agents().join(", ");
                    if !agents.is_empty() && !self.comment.contains(&agents) {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(crate::theme::hint(icons::with("bot", &trf("An AI agent ({agents}) made some of these changes: other mappers may want to know.", &[("agents", &agents)]))));
                            if ui.small_button(tr("Say so in the comment")).clicked() {
                                let sep = if self.comment.trim().is_empty() { "" } else { " " };
                                self.comment = format!("{}{sep}{}", self.comment.trim_end(), trf("(with help from {agents})", &[("agents", &agents)]));
                                self.comment_edited = true;
                            }
                        });
                    }
                    crate::theme::section_title(ui, tr("Source"), None, |_| {});
                    ui.add(egui::TextEdit::singleline(&mut self.source).desired_width(f32::INFINITY).hint_text(tr("survey; Esri World Imagery; …")));
                    ui.add_space(crate::theme::space::S);
                    ui.checkbox(&mut self.review_requested, tr("I'd like someone to review my edits"))
                        .on_hover_text(tr("Adds review_requested=yes to the changeset: other mappers looking for edits to check will find it"));
                    self.changeset_tags(ui);
                    ui.add_space(crate::theme::space::M);
                    // Where it goes: a new changeset, or one of the mapper's still
                    // open (its own comment and tags stay).
                    if !acc.open_changesets.is_empty() || self.upload_into.is_some() {
                        if self.upload_into.is_some_and(|id| !acc.open_changesets.iter().any(|o| o.0 == id)) {
                            self.upload_into = None;
                        }
                        ui.horizontal(|ui| {
                            ui.label(tr("Changeset"));
                            let shown = match self.upload_into.and_then(|id| acc.open_changesets.iter().find(|o| o.0 == id)) {
                                Some((id, c, _)) => format!("#{id} · {c}"),
                                None => tr("New changeset").to_string(),
                            };
                            egui::ComboBox::from_id_salt("upload_into").selected_text(shown).width(ui.available_width()).truncate().show_ui(ui, |ui| {
                                if ui.selectable_label(self.upload_into.is_none(), tr("New changeset")).clicked() {
                                    self.upload_into = None;
                                }
                                for (id, c, n) in &acc.open_changesets {
                                    let label = crate::i18n::trnf("#{id} · {comment} ({n} change, open)", "#{id} · {comment} ({n} changes, open)", *n, &[("id", id), ("comment", c)]);
                                    if ui.selectable_label(self.upload_into == Some(*id), label).clicked() {
                                        self.upload_into = Some(*id);
                                    }
                                }
                            });
                        });
                        if self.upload_into.is_some() {
                            ui.label(crate::theme::hint(tr("It keeps its own comment and tags; the fields above are for new changesets.")));
                        }
                    }
                    ui.checkbox(&mut self.keep_open, tr("Leave the changeset open after uploading"))
                        .on_hover_text(tr("To add more to it later (Your changesets closes it, or the server after an hour without changes)"));
                    ui.add_space(crate::theme::space::L);

                    // ---- account and actions
                    if let Some(b) = &acc.blocker {
                        ui.label(RichText::new(icons::with("ban", &trf("Can't upload: {why}.", &[("why", &crate::i18n::tr_msg(b))]))).color(ink(ui, DELETED)));
                        ui.add_space(crate::theme::space::S);
                    }
                    // An earlier upload whose part may have gone through:
                    // look again, or (having looked) go on.
                    if let Some(u) = mapache_editor::config::unsure_uploads().into_iter().find(|u| u.server == acc.web) {
                        ui.horizontal_wrapped(|ui| {
                            if ui.button(icons::with("refresh-cw", tr("Check the changeset again"))).on_hover_text(tr("Read the changeset from the server: if the part is there, this layer gets its ids; if not, uploads go on")).clicked() {
                                out.push(Out::Call(ActionCall::new("osm.upload_check", json!({}))));
                            }
                            ui.hyperlink_to(trf("Changeset {id} on the server", &[("id", &u.changeset)]), mapache_io::url::changeset_page(&u.server, u.changeset));
                            if ui.small_button(tr("I looked: upload anyway")).on_hover_text(tr("Only once you know from the server: if the part did arrive, uploading again creates its new objects twice")).clicked() {
                                out.push(Out::Call(ActionCall::new("osm.upload_check", json!({ "discard": true }))));
                            }
                        });
                        ui.add_space(crate::theme::space::S);
                    }
                    self.account_ui(ui, acc, &mut out);
                    ui.add_space(crate::theme::space::M);
                    ui.horizontal(|ui| {
                        let why = if acc.blocker.is_some() {
                            Some("Can't upload: see above")
                        } else if errors > 0 {
                            Some("Fix the errors first")
                        } else if self.comment.trim().is_empty() {
                            Some("Write a comment first")
                        } else if self.comment.chars().count() > 255 {
                            Some("The comment is longer than 255 characters")
                        } else if !editor.conflicts.is_empty() {
                            Some("Resolve the conflicts first")
                        } else if acc.user.is_none() {
                            Some("Sign in first")
                        } else if acc.busy {
                            Some("Busy")
                        } else {
                            None
                        };
                        let label = if acc.live { "Upload to OpenStreetMap" } else if acc.ogf { "Upload to OpenGeofiction" } else { "Upload" };
                        let up = egui::Button::new(icons::with("cloud-upload", label)).min_size(Vec2::new(96.0, 0.0));
                        let r = ui.add_enabled(why.is_none(), up);
                        if let Some(w) = why {
                            let _ = r.on_disabled_hover_text(w);
                        } else if r.on_hover_text(crate::i18n::trnf("Send {n} change to {server}", "Send {n} changes to {server}", c + m + d, &[("server", &tr(acc.server))])).clicked() {
                            out.push(Out::App("app.upload"));
                        }
                        if ui.add(egui::Button::new(icons::with("file-down", tr("Export .osc…")))).clicked() {
                            out.push(Out::App("app.export_changes"));
                        }
                        if ui
                            .add_enabled(acc.user.is_some() && !acc.busy, egui::Button::new(icons::icon("git-compare")).min_size(Vec2::new(crate::theme::ROW, 0.0)))
                            .on_hover_text(tr("Check the server for newer versions of what you edited, and merge them"))
                            .clicked()
                        {
                            out.push(Out::App("app.check_conflicts"));
                        }
                    });
                    let n = c + m + d;
                    if n > mapache_io::upload::PART {
                        let parts = n.div_ceil(mapache_io::upload::PART);
                        let changesets = n.div_ceil(mapache_io::upload::MAX_CHANGESET);
                        let text = if changesets > 1 {
                            trf("Sent in {parts} parts, in {changesets} changesets (at most 10000 changes each). If one fails, the ones before it stay uploaded.", &[("parts", &parts), ("changesets", &changesets)])
                        } else {
                            trf("Sent in {parts} parts of up to 1000 changes. If one fails, the ones before it stay uploaded.", &[("parts", &parts)])
                        };
                        ui.label(crate::theme::hint(text));
                    }
                });
            });
            ui.separator();
            ui.vertical(|ui| {
                // ---- the changes
                let items: Vec<&ChangeItem> = self.review.items.iter().filter(|i| self.filter.is_none_or(|f| i.kind == f)).collect();
                change_rows(ui, l, &editor.data_server().web, &items, &mut out);
            });
        });
        out
    }
}

/// The changed objects, one row each (colored by kind): a click selects
/// and frames one (a deleted one: its place). What each AI agent changed
/// goes in a group of its own after the user's (ADR 0014: so the user
/// looks twice), with a mark on what the user changed too and a button to
/// undo the agent's last steps.
/// `web`: the site of the server the layer's data came from (the rows'
/// right-click menu opens objects there).
pub fn change_rows(ui: &mut egui::Ui, l: &mapache_editor::Layer, web: &str, items: &[&ChangeItem], out: &mut Vec<Out>) {
    let by_user = l.history.touched_by_user();
    // An object, or a way whose vertices, a step touched.
    let touched = |set: &[Prim], p: Prim| {
        set.binary_search(&p).is_ok() || matches!(p, Prim::Way(w) if l.ds.way(w).nodes.iter().any(|&n| set.binary_search(&Prim::Node(n)).is_ok()))
    };
    // Each agent's, in the order they first edited; the rest the user's.
    let agents: Vec<(String, Vec<Prim>)> = l.history.agents().into_iter().map(|a| (a.to_string(), l.history.touched_by_agent(a))).collect();
    let mut groups: Vec<Vec<&ChangeItem>> = vec![Vec::new(); agents.len()];
    let mut yours = Vec::new();
    for &i in items {
        match agents.iter().position(|(_, set)| touched(set, i.prim)) {
            Some(g) => groups[g].push(i),
            None => yours.push(i),
        }
    }
    enum Row<'a> {
        /// The user's group: its title.
        Yours(String),
        /// An agent's group: its name and how many objects.
        Agent(&'a str, usize),
        Item(&'a ChangeItem, bool),
    }
    let mut rows: Vec<Row> = Vec::with_capacity(items.len() + agents.len() + 1);
    let any_agent = groups.iter().any(|g| !g.is_empty());
    if any_agent && !yours.is_empty() {
        rows.push(Row::Yours(trf("Your changes · {n}", &[("n", &yours.len())])));
    }
    rows.extend(yours.iter().map(|i| Row::Item(i, false)));
    for ((name, _), group) in agents.iter().zip(&groups).filter(|(_, g)| !g.is_empty()) {
        rows.push(Row::Agent(name, group.len()));
        rows.extend(group.iter().map(|i| Row::Item(i, true)));
    }
    let sel = &l.selection;
    egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, 30.0, rows.len(), |ui, range| {
        for row in &rows[range] {
            let (item, agent) = match row {
                Row::Yours(text) => {
                    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 30.0), egui::Sense::hover());
                    ui.painter().text(rect.left_center() + Vec2::new(4.0, 2.0), egui::Align2::LEFT_CENTER, icons::with("user", text), egui::FontId::proportional(crate::theme::size::BODY), ui.visuals().strong_text_color());
                    continue;
                }
                Row::Agent(name, n) => {
                    ui.allocate_ui_with_layout(Vec2::new(ui.available_width(), 30.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.set_height(30.0);
                        ui.label(RichText::new(icons::with("bot", &trf("{agent} · {n}", &[("agent", name), ("n", n)]))).color(ui.visuals().strong_text_color()));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            // Its last steps, with none of the user's after them.
                            let (all, last) = l.history.agent_steps(name);
                            let (label, hint) = if last == all {
                                (tr("Undo its changes").to_string(), trn("Undo its {n} step", "Undo its {n} steps", all))
                            } else if last > 0 {
                                (trn("Undo its last {n} step", "Undo its last {n} steps", last), crate::i18n::trf("Its earlier steps come before some of yours: undo those ({undo}) to reach them", &[("undo", &crate::keymap::shown("edit.undo", "Cmd+Z"))]))
                            } else {
                                (tr("Undo its changes").to_string(), crate::i18n::trf("Your own steps come after its: undo those first ({undo})", &[("undo", &crate::keymap::shown("edit.undo", "Cmd+Z"))]))
                            };
                            if ui.add_enabled(last > 0, egui::Button::new(RichText::new(label).size(crate::theme::size::SMALL))).on_hover_text(hint).on_disabled_hover_text(crate::i18n::trf("Your own steps come after its: undo those first ({undo})", &[("undo", &crate::keymap::shown("edit.undo", "Cmd+Z"))])).clicked() {
                                out.push(Out::UndoAgent(last));
                            }
                        });
                    });
                    continue;
                }
                Row::Item(item, agent) => (*item, *agent),
            };
            let (rect, resp) = crate::theme::row_sized(ui, Vec2::new(ui.available_width(), 30.0), sel.contains(&item.prim), true);
            let p = ui.painter_at(rect);
            let color = kind_color(item.kind);
            p.rect_filled(egui::Rect::from_min_size(rect.left_top() + Vec2::new(2.0, 6.0), Vec2::new(3.0, 18.0)), 1.5, color);
            let icon = icons::prim(&l.ds, item.prim);
            p.text(rect.left_center() + Vec2::new(12.0, 0.0), egui::Align2::LEFT_CENTER, icons::icon(icon), egui::FontId::proportional(13.0), ui.visuals().weak_text_color());
            let mut title = item.label.clone();
            if let Some(n) = &item.name {
                title = format!("{title} · {n}");
            }
            // An edited way: its nodes added and moved.
            let mut parts = Vec::new();
            if item.kind == ChangeKind::Modified {
                if item.nodes_added > 0 {
                    parts.push(crate::i18n::trnf("{n} node added", "{n} nodes added", item.nodes_added, &[("n", &item.nodes_added)]));
                }
                if item.nodes_moved > 0 {
                    parts.push(crate::i18n::trnf("{n} node moved", "{n} nodes moved", item.nodes_moved, &[("n", &item.nodes_moved)]));
                }
            }
            let mut tail = if parts.is_empty() && item.geometry_only { trf("{id} · moved", &[("id", &item.id)]) } else if parts.is_empty() { item.id.clone() } else { format!("{} · {}", item.id, parts.join(", ")) };
            // Changed by an agent and by the user too.
            let both = agent && touched(&by_user, item.prim);
            if both {
                tail = format!("{} {tail}", icons::icon("user"));
            }
            // The title at the left, the id and what changed at the right:
            // on a narrow row the title keeps up to half of it and the
            // right side is cut short (whole on hover), never over it.
            let room = (rect.width() - 34.0 - 12.0).max(40.0);
            let line = |text: String, font: egui::FontId, color: Color32, width: f32| {
                let mut job = egui::text::LayoutJob::simple_singleline(text, font, color);
                job.wrap = egui::text::TextWrapping::truncate_at_width(width);
                ui.fonts_mut(|f| f.layout_job(job))
            };
            let small = egui::FontId::monospace(crate::theme::size::SMALL);
            let title_w = p.layout_no_wrap(title.clone(), egui::FontId::proportional(crate::theme::size::BODY), Color32::WHITE).size().x;
            let tail_g = line(tail.clone(), small, ui.visuals().weak_text_color(), (room - title_w.min(room * 0.5)).max(30.0));
            let tail_cut = tail_g.elided;
            let g = line(title, egui::FontId::proportional(crate::theme::size::BODY), ui.visuals().text_color(), (room - tail_g.size().x).max(30.0));
            p.galley(egui::pos2(rect.left() + 32.0, rect.center().y - g.size().y / 2.0), g, Color32::WHITE);
            p.galley(egui::pos2(rect.right() - 4.0 - tail_g.size().x, rect.center().y - tail_g.size().y / 2.0), tail_g, Color32::WHITE);
            let resp = if tail_cut { resp.on_hover_text(tail) } else { resp };
            let resp = if both { resp.on_hover_text(tr("Changed by an AI agent and by you")) } else if agent { resp.on_hover_text(tr("Changed by an AI agent")) } else { resp };
            if let Some(c) = crate::object_menu::show(&resp, &l.ds, web, item.prim) {
                out.push(Out::Call(c));
            }
            if resp.hovered() && item.kind == ChangeKind::Modified {
                out.push(Out::Hover(item.prim));
            }
            if resp.clicked() {
                if item.kind == ChangeKind::Deleted {
                    let b = l.ds.bbox_of_any(&[item.prim]);
                    if !b.is_empty() {
                        out.push(Out::Zoom(b));
                    }
                } else {
                    out.push(Out::Call(ActionCall::new("selection.set", json!({ "ids": [item.id] }))));
                    out.push(Out::App("view.zoom_selection"));
                }
            }
        }
    });
}

/// The counts by kind, each a filter for the list (again: all).
pub fn kind_filters(ui: &mut egui::Ui, counts: (usize, usize, usize), filter: &mut Option<ChangeKind>) {
    let (c, m, d) = counts;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = crate::theme::space::S;
        for (kind, n, label) in [(ChangeKind::Created, c, tr("{n} created")), (ChangeKind::Modified, m, tr("{n} modified")), (ChangeKind::Deleted, d, tr("{n} deleted"))] {
            let on = *filter == Some(kind);
            let text = RichText::new(trf(label, &[("n", &n)])).color(if n == 0 { ui.visuals().weak_text_color() } else { ink(ui, kind_color(kind)) });
            if ui.add(egui::Button::new(text).selected(on)).on_hover_text(tr("Show only these")).clicked() {
                *filter = if on { None } else { Some(kind) };
            }
        }
    });
}

/// Objects changed both here and on the server: choose per part.
fn conflicts_ui(ui: &mut egui::Ui, editor: &Editor, out: &mut Vec<Out>) {
    egui::Frame::group(ui.style()).inner_margin(crate::theme::space::M).stroke(egui::Stroke::new(1.0, MODIFIED)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(crate::theme::strong(icons::with("git-merge", &crate::i18n::trn("{n} conflict with the server", "{n} conflicts with the server", editor.conflicts.len())), crate::theme::size::SECTION));
        ui.label(crate::theme::hint(tr("Changed here and on the server since you downloaded. Pick what to keep; everything else was merged.")));
        ui.add_space(crate::theme::space::S);
        let Some(l) = editor.layer() else { return };
        for (i, c) in editor.conflicts.iter().enumerate() {
            ui.separator();
            ui.horizontal(|ui| {
                let label = editor.presets.match_prim(&l.ds, c.prim).map(|r| editor.presets.get(r).name.clone()).unwrap_or_else(|| c.id.to_string());
                if ui.link(format!("{label} · {}", c.id)).on_hover_text(tr("Select and frame")).clicked() {
                    out.push(Out::Call(ActionCall::new("selection.set", json!({ "ids": [c.id.to_string()] }))));
                    out.push(Out::App("view.zoom_selection"));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button(tr("All theirs")).clicked() {
                        out.push(Out::Call(ActionCall::new("conflict.choose", json!({ "index": i, "side": "theirs" }))));
                    }
                    if ui.small_button(tr("All mine")).clicked() {
                        out.push(Out::Call(ActionCall::new("conflict.choose", json!({ "index": i, "side": "mine" }))));
                    }
                });
            });
            egui::Grid::new(("clashes", i)).num_columns(3).spacing([crate::theme::space::M, crate::theme::space::S]).show(ui, |ui| {
                for cl in &c.clashes {
                    ui.label(RichText::new(cl.part.label()).monospace());
                    use mapache_editor::conflict::Side;
                    for (side, value, tip) in [(Side::Mine, &cl.mine, tr("Keep mine")), (Side::Theirs, &cl.theirs, tr("Take the server's"))] {
                        let on = cl.choice == Some(side);
                        let text = crate::theme::ellipsize(value, 28);
                        if ui.add(egui::Button::new(text).selected(on)).on_hover_text(format!("{tip}: {value}")).clicked() {
                            let side = if side == Side::Mine { "mine" } else { "theirs" };
                            out.push(Out::Call(ActionCall::new("conflict.choose", json!({ "index": i, "side": side, "part": cl.part.name() }))));
                        }
                    }
                    ui.end_row();
                }
            });
        }
        ui.add_space(crate::theme::space::M);
        let ready = editor.conflicts.iter().filter(|c| c.decided()).count();
        if ui.add_enabled(ready > 0, egui::Button::new(icons::with("check", &trf("Apply {ready} of {n}", &[("ready", &ready), ("n", &editor.conflicts.len())])))).clicked() {
            out.push(Out::Call(ActionCall::new("conflict.apply", serde_json::Value::Null)));
        }
    });
}

/// The Tasking Manager task whose boundary is open: which, a link to its
/// project's tasks, and the changes outside its boundary (to select).
fn task_row(ui: &mut egui::Ui, ds: &mapache_core::DataSet, task: &mapache_editor::tasking::TaskArea, outside: &[Prim], out: &mut Vec<Out>) {
    ui.horizontal_wrapped(|ui| {
        ui.label(icons::with("square-dashed", &trf("Task {tasks} of Tasking Manager project #{project}", &[("tasks", &task.task_list()), ("project", &task.project)])));
        if let Some(page) = task.page()
            && ui.small_button(icons::with("external-link", tr("Open"))).on_hover_text(tr("The project's tasks in the Tasking Manager: lock, mark as mapped or validate them there")).clicked()
        {
            ui.ctx().open_url(egui::OpenUrl::new_tab(page));
        }
    });
    if !outside.is_empty() {
        ui.horizontal_wrapped(|ui| {
            let text = trn("{n} change outside the task's boundary", "{n} changes outside the task's boundary", outside.len());
            ui.label(RichText::new(icons::with("triangle-alert", &text)).color(ink(ui, MODIFIED))).on_hover_text(tr("Changed objects with no point inside the task: they may belong to another task"));
            if ui.small_button(tr("Select")).clicked() {
                out.push(Out::Call(crate::map::select(ds, outside)));
            }
        });
    }
}
