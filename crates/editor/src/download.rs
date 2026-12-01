//! Downloads as plans. An action's params are read and checked on the
//! session (`Editor::plan_download`), its network part is a job that can
//! go to another thread (`Download::work`), and what comes back is
//! applied to the session (`Editor::apply_download`). `Editor::run` does
//! the three in a row; the app runs the work on its loader thread, with
//! progress and cancel, then applies it and journals `Download::call`:
//! one implementation, and the journal keeps what was really asked.

use std::sync::Arc;
use std::time::Instant;

use mapache_core::{BBox, DataSet, LatLon, OsmId, Prim};
use mapache_io::osm_auth::Server;
use mapache_io::Progress;
use serde_json::{json, Value};

use crate::{ActionCall, Editor};

/// The actions that are downloads.
pub const DOWNLOADS: &[&str] = &["osm.download", "osm.download_query", "osm.download_polygon", "osm.download_along", "osm.update", "osm.update_areas", "osm.download_object", "osm.download_referrers", "relation.download_members"];

/// A download's network part: what the server gives, nothing of the
/// session.
pub type Work = Box<dyn FnOnce(&Arc<Progress>) -> Result<Fetched, String> + Send>;

pub struct Download {
    /// The call as the journal keeps it: the params given, with what the
    /// session chose made explicit (the server, a selected feature's
    /// rings or lines, the objects selected).
    pub call: ActionCall,
    /// What is downloaded, for a progress title: a feature's or query's
    /// name, ids; empty for an area.
    pub label: String,
    /// Objects, areas or members asked for.
    pub count: usize,
    pub server: Server,
    /// Whether to journal it (a follow-up of another isn't).
    pub journal: bool,
    pub work: Work,
}

/// What a download brought.
pub enum Fetched {
    /// Data for a layer (an area, polygons, lines, a query, objects);
    /// `source`: where it came from, for the user (the OSM API, an
    /// Overpass instance's host); `select`: what to select once in;
    /// `query`: the query that brought it and its area, for the layer to
    /// ask again.
    Data { ds: DataSet, name: String, new_layer: bool, server: Server, source: String, millis: u64, select: Option<Vec<OsmId>>, query: Option<(String, BBox)> },
    /// The server's current versions (`gone`: deleted there).
    Update { ds: DataSet, gone: Vec<OsmId> },
    /// The layer's downloaded areas again.
    Areas { ds: DataSet, areas: Vec<BBox> },
    /// Parent ways and relations.
    Referrers(DataSet),
    /// Missing members of relations (`gone`: not on the server).
    Members { rels: Vec<OsmId>, ds: DataSet, gone: usize },
}

/// A download applied: the action's answer, and what to download next
/// (an area update asks by id for what it no longer found).
pub struct Applied {
    pub value: Value,
    pub then: Option<Download>,
}

/// Where data came from, for the user: the OSM API, or the Overpass
/// instance that answered (named in `progress`).
fn source_name(s: mapache_io::api::Source, progress: &Progress) -> String {
    match s {
        mapache_io::api::Source::Api => "OSM API".into(),
        mapache_io::api::Source::Overpass => progress.source().map_or_else(|| "Overpass".into(), |(host, _)| host),
    }
}

/// What a query brought that matched it, to select: in search syntax,
/// what matches; in Overpass QL, what nothing else brought needs (not a
/// way's nodes nor a relation's members).
fn matched(ds: &DataSet, query: &str) -> Vec<OsmId> {
    let prims: Vec<Prim> = if mapache_io::overpass::looks_ql(query.trim()) {
        let mut child = std::collections::HashSet::new();
        for w in ds.way_indices() {
            child.extend(ds.way(w).nodes.iter().map(|&n| Prim::Node(n)));
        }
        for r in ds.relation_indices() {
            child.extend(ds.relation(r).members.iter().map(|m| m.prim));
        }
        let all = ds.node_indices().map(Prim::Node).chain(ds.way_indices().map(Prim::Way)).chain(ds.relation_indices().map(Prim::Relation));
        all.filter(|p| ds.is_live(*p) && !child.contains(p)).collect()
    } else {
        mapache_core::query::Query::parse(query).map(|q| q.run(ds)).unwrap_or_default()
    };
    prims.into_iter().map(|p| ds.osm_id(p)).collect()
}

fn millis(t: Instant) -> u64 {
    t.elapsed().as_millis() as u64
}

pub(crate) fn bbox_param(p: &Value) -> Result<BBox, String> {
    mapache_tools::bbox_param(p, "bbox")?.ok_or_else(|| "missing \"bbox\": [min_lat, min_lon, max_lat, max_lon]".into())
}

/// One line of points, or several: `[[lat, lon], …]` or `[[[lat, lon], …], …]`.
fn lines_param(v: &Value) -> Result<Vec<Vec<LatLon>>, String> {
    let a = v.as_array().ok_or("expected points [[lat, lon], …]")?;
    if a.first().and_then(|f| f.get(0)).is_some_and(Value::is_array) {
        a.iter().map(|l| l.as_array().ok_or_else(|| "expected points".to_string()).and_then(|l| l.iter().map(crate::latlon).collect())).collect()
    } else {
        Ok(vec![a.iter().map(crate::latlon).collect::<Result<_, _>>()?])
    }
}

fn lines_json(lines: &[Vec<LatLon>]) -> Value {
    let one = |l: &Vec<LatLon>| Value::Array(l.iter().map(|p| json!([p.lat(), p.lon()])).collect());
    match lines {
        [l] => one(l),
        _ => Value::Array(lines.iter().map(one).collect()),
    }
}

/// `p` with `k` set to `v`.
fn with(p: &Value, k: &str, v: Value) -> Value {
    let mut p = if p.is_object() { p.clone() } else { json!({}) };
    p[k] = v;
    p
}

fn ids_json(ids: &[OsmId]) -> Value {
    Value::Array(ids.iter().map(|i| json!(i.to_string())).collect())
}

impl Editor {
    /// The download an action asks for (None for actions that aren't
    /// downloads): its params checked now, its work to run anywhere.
    pub fn plan_download(&self, id: &str, p: &Value) -> Option<Result<Download, String>> {
        DOWNLOADS.contains(&id).then(|| self.plan(id, p))
    }

    fn plan(&self, id: &str, p: &Value) -> Result<Download, String> {
        let new_layer = p.get("new_layer").and_then(Value::as_bool).unwrap_or(false);
        let plan = |params: Value, label: String, count: usize, server: Server, work: Work| Download { call: ActionCall::new(id, params), label, count, server, journal: true, work };
        Ok(match id {
            "osm.download" => {
                let bbox = bbox_param(p)?;
                let server = self.server_param(p)?;
                let whole = p.get("whole_relations").and_then(Value::as_bool).unwrap_or(false);
                let overpass = p.get("relations_via").and_then(Value::as_str) == Some("overpass");
                let s = server.clone();
                plan(with(p, "server", json!(server.key())), String::new(), 0, server, Box::new(move |progress| {
                    let t = Instant::now();
                    let (mut ds, _, source) = mapache_io::api::download_area(&s, &bbox, progress)?;
                    if whole {
                        mapache_io::api::complete_relations(&s, &mut ds, overpass, progress)?;
                    }
                    let name = crate::download_name(&ds, &bbox);
                    Ok(Fetched::Data { ds, name, new_layer, server: s, source: source_name(source, progress), millis: millis(t), select: None, query: None })
                }))
            }
            "osm.download_query" => {
                let bbox = bbox_param(p)?;
                let query = crate::actions::str_param(p, "query")?.to_string();
                let ql = mapache_io::overpass::ql_for(&query, &bbox)?;
                let server = match p.get("server") {
                    Some(_) => self.server_param(p)?,
                    None => self.query_server(),
                };
                let endpoint = server.overpass().ok_or_else(|| format!("the {} has no Overpass to query", server.name))?;
                let s = server.clone();
                // Its layer's name: the query's first line, short; in
                // Overpass QL the first statement after the settings and
                // brackets (`nwr["shop"](…);`).
                let line = query.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with('[') && !l.chars().all(|c| "();".contains(c))).unwrap_or(query.trim());
                let name: String = line.chars().take(40).collect();
                // The server goes in the call: done again, it asks the same map.
                plan(with(p, "server", json!(server.key())), name.clone(), 0, server, Box::new(move |progress| {
                    let t = Instant::now();
                    let (ds, _) = mapache_io::overpass::download_ql(&endpoint, &ql, progress)?;
                    // Nothing: said, and no empty layer made.
                    if ds.node_count() + ds.way_count() + ds.relation_count() == 0 {
                        return Err("Nothing matches the query in this area".into());
                    }
                    let select = Some(matched(&ds, &query));
                    Ok(Fetched::Data { ds, name, new_layer, server: s, source: source_name(mapache_io::api::Source::Overpass, progress), millis: millis(t), select, query: Some((query, bbox)) })
                }))
            }
            "osm.download_polygon" | "osm.download_along" => {
                let along = id == "osm.download_along";
                let key = if along { "line" } else { "polygon" };
                let (shapes, label) = match p.get(key) {
                    Some(v) => (lines_param(v)?, String::new()),
                    None => {
                        let f = self.selected_feature().ok_or(if along { "select a line of a reference layer, or pass \"line\"" } else { "select a polygon of a reference layer, or pass \"polygon\"" })?;
                        let shapes: Vec<Vec<LatLon>> = if along { f.lines().into_iter().map(|l| l.to_vec()).collect() } else { f.outer_rings().into_iter().map(|r| r.to_vec()).collect() };
                        (shapes, f.label())
                    }
                };
                if along && shapes.iter().all(|l| l.len() < 2) {
                    return Err("the selected feature has no line".into());
                }
                if !along && shapes.iter().all(|r| r.len() < 3) {
                    return Err("the selected feature is not a polygon".into());
                }
                let width = p.get("width").and_then(Value::as_f64).unwrap_or(100.0).clamp(10.0, 5000.0);
                let server = self.server_param(p)?;
                let name = p.get("name").and_then(Value::as_str).map(str::to_string).or(Some(label.clone())).filter(|l| !l.is_empty()).unwrap_or_else(|| if along { "Download along a line" } else { "Polygon download" }.into());
                let mut params = with(&with(p, key, lines_json(&shapes)), "server", json!(server.key()));
                if along {
                    params["width"] = json!(width);
                }
                let s = server.clone();
                plan(params, label, shapes.len(), server, Box::new(move |progress| {
                    let t = Instant::now();
                    let refs: Vec<&[LatLon]> = shapes.iter().map(|l| l.as_slice()).collect();
                    let (ds, _, source) = if along { mapache_io::api::download_along(&s, &refs, width, progress)? } else { mapache_io::api::download_inside(&s, &refs, progress)? };
                    Ok(Fetched::Data { ds, name, new_layer, server: s, source: source_name(source, progress), millis: millis(t), select: None, query: None })
                }))
            }
            "osm.update" | "osm.download_referrers" => {
                let ids = self.server_objects(p)?;
                let server = self.data_server();
                let (s, list, update) = (server.clone(), ids.clone(), id == "osm.update");
                plan(json!({ "ids": ids_json(&ids) }), String::new(), ids.len(), server, Box::new(move |_| {
                    if update {
                        let (ds, gone) = mapache_io::api::download_latest(&s, &list)?;
                        Ok(Fetched::Update { ds, gone })
                    } else {
                        Ok(Fetched::Referrers(mapache_io::api::download_referrers(&s, &list)?))
                    }
                }))
            }
            "osm.update_areas" => {
                let (areas, queries) = self.update_sources()?;
                let server = self.data_server();
                let s = server.clone();
                plan(json!({}), String::new(), areas.len() + queries.len(), server, Box::new(move |progress| {
                    let mut ds = DataSet::new();
                    for b in &areas {
                        if progress.is_cancelled() {
                            return Err("cancelled".into());
                        }
                        let (part, _, _) = mapache_io::api::download_area(&s, b, progress)?;
                        ds.merge(&part);
                    }
                    // The layer's queries again (only openstreetmap.org and
                    // OpenGeofiction have Overpass).
                    for (q, b) in &queries {
                        progress.check()?;
                        let endpoint = s.overpass().ok_or("no Overpass")?;
                        let (part, _) = mapache_io::overpass::download_ql(&endpoint, &mapache_io::overpass::ql_for(q, b)?, progress)?;
                        ds.merge(&part);
                    }
                    Ok(Fetched::Areas { ds, areas })
                }))
            }
            "osm.download_object" => {
                let ids = crate::actions::object_ids(p)?;
                let server = match p.get("server") {
                    Some(_) => self.server_param(p)?,
                    None => self.data_server(),
                };
                let label = ids.iter().take(3).map(ToString::to_string).collect::<Vec<_>>().join(", ");
                let (s, list, name) = (server.clone(), ids.clone(), label.clone());
                plan(with(p, "server", json!(server.key())), label, ids.len(), server, Box::new(move |_| {
                    let t = Instant::now();
                    let ds = mapache_io::api::download_objects(&s, &list)?;
                    Ok(Fetched::Data { ds, name, new_layer, server: s, source: "OSM API".into(), millis: millis(t), select: Some(list), query: None })
                }))
            }
            "relation.download_members" => {
                let (rels, missing, then) = self.missing_members(p)?;
                let server = self.data_server();
                let s = server.clone();
                plan(json!({ "ids": ids_json(&rels) }), String::new(), missing.len(), server, Box::new(move |_| {
                    let (ds, gone) = mapache_io::api::download_missing(&s, &missing, &then)?;
                    Ok(Fetched::Members { rels, ds, gone })
                }))
            }
            _ => return Err(format!("{id} is not a download")),
        })
    }

    /// Put what a download brought into the session (the active layer).
    pub fn apply_download(&mut self, f: Fetched) -> Applied {
        let value = match f {
            Fetched::Data { ds, name, new_layer, server, source, millis, select, query } => {
                let mut r = self.add_downloaded(ds, &name, new_layer, &server);
                // The layer it went into (the active one) asks it again on update.
                if let (Some(q), Some(l)) = (query, self.layer_mut())
                    && !l.queries.contains(&q)
                {
                    l.queries.push(q);
                }
                r["millis"] = json!(millis);
                r["source"] = json!(source);
                r["server"] = json!(server.web);
                if let Some(ids) = select {
                    let present: Vec<Prim> = ids.iter().filter_map(|i| self.resolve(&i.to_string()).ok()).collect();
                    self.set_selection(present);
                }
                r
            }
            Fetched::Update { ds, gone } => self.apply_update(ds, &gone),
            Fetched::Areas { ds, areas } => {
                let (r, absent) = self.apply_area_update(ds, &areas);
                // Untouched objects the download lacks: deleted on the
                // server? Asked for by id.
                let then = (!absent.is_empty()).then(|| {
                    let server = self.data_server();
                    let (s, list) = (server.clone(), absent.clone());
                    Download {
                        call: ActionCall::new("osm.update", json!({ "ids": ids_json(&absent) })),
                        label: String::new(),
                        count: absent.len(),
                        server,
                        journal: false,
                        work: Box::new(move |_| {
                            let (ds, gone) = mapache_io::api::download_latest(&s, &list)?;
                            Ok(Fetched::Update { ds, gone })
                        }),
                    }
                });
                return Applied { value: r, then };
            }
            Fetched::Referrers(ds) => self.add_referrers(ds),
            Fetched::Members { rels, ds, gone } => self.add_members(&rels, ds, gone),
        };
        Applied { value, then: None }
    }

    /// A download done here and now (`run`): its work, applied, and its
    /// follow-up's answer under "checked".
    pub(crate) fn download_here(&mut self, d: Download) -> Result<Value, String> {
        let f = (d.work)(&Progress::new(0))?;
        let a = self.apply_download(f);
        let mut v = a.value;
        if let Some(then) = a.then {
            v["checked"] = self.download_here(then)?;
        }
        Ok(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mapache_core::{Meta, Tags};

    #[test]
    fn plans_check_their_params_and_say_what_they_ask() {
        let e = Editor::new();
        assert!(e.plan_download("file.open", &json!({})).is_none(), "not a download");
        assert!(e.plan_download("osm.download", &json!({ "bbox": [1, 2, 3] })).unwrap().is_err(), "a bad bbox is an error");
        assert!(e.plan_download("osm.download_object", &json!({ "ids": ["w12", "nope"] })).unwrap().is_err(), "so is a bad id");
        // The journal keeps the server and the shape asked for, so a
        // replay downloads the same.
        let d = e.plan_download("osm.download_along", &json!({ "line": [[0.0, 0.0], [0.0, 0.01]], "server": "dev" })).unwrap().unwrap();
        assert_eq!(d.call.params["server"], "dev");
        assert_eq!(d.call.params["line"], json!([[0.0, 0.0], [0.0, 0.01]]));
        assert_eq!(d.call.params["width"], 100.0);
        let d = e.plan_download("osm.download_polygon", &json!({ "polygon": [[[0.0, 0.0], [0.0, 1.0], [1.0, 1.0]], [[2.0, 2.0], [2.0, 3.0], [3.0, 3.0]]] })).unwrap().unwrap();
        assert_eq!(d.count, 2, "several rings");
        assert!(e.plan_download("osm.download_polygon", &json!({ "polygon": [[0.0, 0.0], [0.0, 1.0]] })).unwrap().is_err(), "two points aren't a polygon");
    }

    #[test]
    fn a_server_of_ones_own_is_journaled_as_itself() {
        let mut e = Editor::new();
        let own = "https://osm.example.org";
        let bbox = json!([0.0, 0.0, 0.001, 0.001]);
        assert!(e.plan_download("osm.download", &json!({ "bbox": bbox, "server": own })).unwrap().is_err(), "an address the user didn't set up");
        e.accounts = vec![crate::Account { server: own.into(), uid: 1, user: "ana".into(), token: "t".into(), permissions: Vec::new(), default: false }];
        let d = e.plan_download("osm.download", &json!({ "bbox": bbox, "server": own })).unwrap().unwrap();
        assert_eq!((d.call.params["server"].as_str(), d.server.web.as_str()), (Some(own), own), "replayed from there, not from dev");
    }

    #[test]
    fn what_comes_is_applied_and_objects_selected() {
        let mut e = Editor::new();
        let mut ds = DataSet::new();
        ds.load_node(Meta { id: 7, version: 1, ..Default::default() }, Tags::default(), LatLon::from_degrees(1.0, 1.0));
        ds.finish_load();
        let fetched = Fetched::Data { ds, name: "n7".into(), new_layer: false, server: Server::dev(), source: "OSM API".into(), millis: 5, select: Some(vec!["n7".parse().unwrap()]), query: None };
        let a = e.apply_download(fetched);
        assert!(a.then.is_none());
        assert_eq!(a.value["source"], "OSM API");
        let l = e.layer().unwrap();
        assert_eq!(l.selection, [Prim::Node(l.ds.find_node(7).unwrap())]);
    }

    /// A query's result: what matched selected (not the way's nodes), and
    /// the layer asks the query again when its data is updated.
    #[test]
    fn a_query_is_kept_to_ask_again_and_its_matches_selected() {
        let mut b = mapache_core::testkit::Builder::new();
        let n1 = b.point(1.0, 1.0);
        let n2 = b.point(1.0, 1.001);
        let w = b.way(&[n1, n2], &[("highway", "footway")]);
        let cafe = b.node(1.0005, 1.0005, &[("amenity", "cafe")]);
        let ds = b.done();
        let id = |p| ds.osm_id(p);
        let (w, cafe) = (id(Prim::Way(w)), id(Prim::Node(cafe)));
        let mut both = matched(&ds, "node[amenity];way[highway];(._;>;);out meta;");
        both.sort_by_key(|i| i.to_string());
        let mut want = vec![w, cafe];
        want.sort_by_key(|i| i.to_string());
        assert_eq!(both, want, "Overpass QL: what nothing else needs");
        assert_eq!(matched(&ds, "amenity=cafe"), [cafe], "search syntax: what matches");

        let mut e = Editor::new();
        let area = BBox::from_degrees(0.9, 0.9, 1.1, 1.1);
        let fetched = Fetched::Data { ds, name: "q".into(), new_layer: false, server: Server::live(), source: "overpass.example.org".into(), millis: 5, select: Some(vec![cafe]), query: Some(("amenity=cafe".into(), area)) };
        e.apply_download(fetched);
        assert_eq!(e.update_sources().unwrap(), (Vec::new(), vec![("amenity=cafe".to_string(), area)]), "no areas, but the query");
    }
}
