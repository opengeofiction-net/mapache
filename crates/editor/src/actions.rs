//! The action registry: specs (for menus, palette, docs, scripts) and
//! dispatch. Ids are stable API: `file.open`, `edit.undo`, `tool.<id>`...

use std::path::PathBuf;
use std::time::Instant;

use mapache_core::{Command, DataSet, Edit, LatLon, NodeIdx, OsmId, Prim};
use serde::Serialize;
use serde_json::{json, Map, Value};

use crate::query::Query;
use crate::{latlon, ActionCall, Editor, Event, Layer};

#[derive(Clone, Debug, Serialize)]
pub struct Param {
    pub name: String,
    pub description: String,
    pub required: bool,
    /// Its JSON Schema where the type is known (`param_schema`; a tool's
    /// from its `ParamKind`), for scripts and agents.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schema: Option<Value>,
}

impl Param {
    /// A param of `action`, its schema from its name.
    pub fn new(action: &str, name: &str, description: &str, required: bool) -> Param {
        Param { name: name.into(), description: description.into(), required, schema: param_schema(action, name) }
    }
}

/// A param's JSON Schema from its name, the same across actions save
/// where noted; None for names not known here.
pub fn param_schema(action: &str, name: &str) -> Option<Value> {
    let t = |ty: &str| json!({ "type": ty });
    let one_of = |v: &[&str]| json!({ "type": "string", "enum": v });
    let id = || json!({ "type": "string", "pattern": "^[nwr]-?[0-9]+$" });
    let ids = || json!({ "type": "array", "items": id() });
    let lat_lon = || json!({ "type": "array", "items": { "type": "number" }, "minItems": 2, "maxItems": 2 });
    let points = || json!({ "type": "array", "items": lat_lon() });
    let tags = || json!({ "type": "object", "additionalProperties": { "type": ["string", "null"] } });
    Some(match (action, name) {
        ("edit.connect_node", "to") => id(),
        ("edit.connect_node", "between") => json!({ "type": "array", "items": id(), "minItems": 2, "maxItems": 2 }),
        ("shapes.editor", "design") => t("object"),
        ("shapes.edit", "rotation") => t("number"),
        ("view3d.mode", "mode") => one_of(&["shaded", "color", "wireframe"]),
        ("view3d.layers", _) => t("boolean"),
        ("view3d.export", "format") => one_of(&["gltf", "obj"]),
        ("view3d.export", "layers") => json!({ "type": "array", "items": t("string") }),
        ("view3d.export", "below") => t("boolean"),
        ("view3d.export", "terrain") => json!({ "oneOf": [t("boolean"), one_of(&["tiles", "ign"])] }),
        ("view3d.export", "reach") => json!({ "type": "number", "exclusiveMinimum": 0, "maximum": 3000 }),
        ("view3d.options", "terrain_source") => one_of(&["tiles", "ign"]),
        ("view3d.options", "reach") => json!({ "type": "number", "minimum": 500, "maximum": 3000 }),
        ("view3d.options", _) => t("boolean"),
        ("view3d.camera", "yaw" | "pitch" | "dist") => t("number"),
        ("view3d.camera", "target") => json!({ "type": "array", "items": { "type": "number" }, "minItems": 3, "maxItems": 3 }),
        ("changeset.get" | "changeset.close" | "changeset.comment" | "note.comment" | "note.close" | "note.reopen" | "gpx.open", "id") => json!({ "type": "integer", "minimum": 1 }),
        ("gpx.area", "pages") => json!({ "type": "integer", "minimum": 1, "maximum": 50 }),
        (_, "ids") => ids(),
        (_, "node" | "way" | "relation" | "a_node" | "b_node") => id(),
        (_, "nodes") => json!({ "type": "array", "items": { "oneOf": [id(), lat_lon()] } }),
        // A display name or a user id.
        (_, "account") => json!({ "oneOf": [t("string"), { "type": "integer", "minimum": 1 }] }),
        (_, "lat") => json!({ "type": "number", "minimum": -90, "maximum": 90 }),
        (_, "lon") => json!({ "type": "number", "minimum": -180, "maximum": 180 }),
        (_, "a" | "b" | "c" | "at") => lat_lon(),
        (_, "line" | "polygon") => points(),
        (_, "bbox") => json!({ "type": "array", "items": { "type": "number" }, "minItems": 4, "maxItems": 4, "description": "min_lat, min_lon, max_lat, max_lon" }),
        (_, "a_on" | "b_on") => json!({ "type": "object", "properties": { "way": id(), "index": t("integer") } }),
        (_, "tags") => tags(),
        (_, "changes") => json!({ "type": "object", "additionalProperties": tags() }),
        (_, "coords") => json!({ "type": "object", "additionalProperties": lat_lon() }),
        (_, "calls") => json!({ "type": "array", "items": { "type": "object", "properties": { "action": t("string"), "params": t("object") }, "required": ["action"] } }),
        (_, "area") => json!({ "oneOf": [one_of(&["all", "selection"]), { "type": "array", "items": { "type": "number" }, "minItems": 4, "maxItems": 4 }, { "type": "object", "properties": { "inside": id() }, "required": ["inside"] }] }),
        (_, "rule") => t("object"),
        (_, "hidden") => json!({ "type": "array", "items": { "type": ["number", "string"] } }),
        (_, "indices") => json!({ "type": "array", "items": { "type": "integer", "minimum": 0 } }),
        (_, "packs") => json!({ "type": "array", "items": t("string") }),
        (_, "index" | "feature" | "from" | "into" | "to" | "layer" | "done" | "changeset") => json!({ "type": "integer", "minimum": 0 }),
        (_, "limit") => json!({ "type": "integer", "minimum": 1 }),
        (_, "zoom") => json!({ "type": "integer", "enum": [15, 16, 17] }),
        (_, "within" | "meters" | "width" | "tolerance") => json!({ "type": "number", "minimum": 0 }),
        (_, "scope") => one_of(&["changes", "all"]),
        (_, "mode") => one_of(&["hide", "dim"]),
        (_, "side") => one_of(&["mine", "theirs"]),
        (_, "server") => json!({ "type": "string", "description": "\"live\", \"dev\", or the web address of your account's server" }),
        (_, "relations_via") => one_of(&["api", "overpass"]),
        (_, "geometry") => one_of(&["point", "vertex", "line", "area", "relation"]),
        (_, "measure") => one_of(&["objects", "problems", "incomplete", "untagged", "age", "editors"]),
        (_, "heuristic") => one_of(&["empty_residential", "buildings_without_address", "streets_without_addresses", "reference"]),
        ("ontology.install", "format") => one_of(&["native", "turtle", "owl-xml", "jsonschema-osw"]),
        ("analysis.export", "format") => one_of(&["json", "csv", "geojson"]),
        (_, "accept_licence" | "add" | "outline" | "all" | "at_start" | "closed" | "discard" | "enabled" | "force" | "invert" | "issues" | "keep_open" | "keys" | "new_layer" | "on" | "overwrite" | "refresh" | "remove" | "review" | "visible" | "whole_relations") => t("boolean"),
        (_, "class" | "comment" | "find" | "id" | "key" | "lang" | "mapcss" | "mapping" | "match" | "name" | "pack" | "part" | "path" | "preset" | "property" | "query" | "replace" | "role" | "set" | "site" | "source" | "style" | "task_url" | "text" | "url" | "value") => t("string"),
        _ => return None,
    })
}

/// A tool param's schema from its kind.
fn tool_param_schema(kind: &mapache_tools::ParamKind) -> Value {
    use mapache_tools::ParamKind as K;
    match kind {
        K::Number { default, min, max, unit } => json!({ "type": "number", "default": default, "minimum": min, "maximum": max, "description": unit }),
        K::Bool { default } => json!({ "type": "boolean", "default": default }),
        K::Text { default } => json!({ "type": "string", "default": default }),
        K::Choice { default, options } => json!({ "type": "string", "default": default, "enum": options.iter().map(|o| o.0).collect::<Vec<_>>() }),
    }
}

impl ActionSpec {
    /// A module's action that changes nothing and reaches nothing beyond
    /// the data (add `access`, `mutates` with `..ActionSpec::new(…)`):
    /// params as (name, description, required).
    pub fn new(id: &str, name: &str, category: &str, icon: &str, description: &str, params: &[(&str, &str, bool)]) -> ActionSpec {
        ActionSpec {
            id: id.into(),
            name: name.into(),
            category: category.into(),
            description: description.into(),
            shortcut: None,
            icon: Some(icon.into()),
            params: params.iter().map(|(n, d, r)| Param::new(id, n, d, *r)).collect(),
            mutates: false,
            access: Vec::new(),
            access_if: Vec::new(),
        }
    }

    /// The params as one JSON Schema object (untyped where not known).
    pub fn input_schema(&self) -> Value {
        let mut props = serde_json::Map::new();
        for p in self.params.iter().filter(|p| p.name != "…") {
            let mut s = p.schema.clone().unwrap_or_else(|| json!({}));
            if let Some(o) = s.as_object_mut() {
                let d = match o.get("description").and_then(Value::as_str) {
                    Some(unit) if !unit.is_empty() => format!("{} ({unit})", p.description),
                    _ => p.description.clone(),
                };
                o.insert("description".into(), json!(d));
            }
            props.insert(p.name.clone(), s);
        }
        let required: Vec<&str> = self.params.iter().filter(|p| p.required && p.name != "…").map(|p| p.name.as_str()).collect();
        json!({ "type": "object", "properties": props, "required": required })
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct ActionSpec {
    pub id: String,
    pub name: String,
    pub category: String,
    pub description: String,
    pub shortcut: Option<String>,
    /// Lucide icon name.
    pub icon: Option<String>,
    pub params: Vec<Param>,
    /// Changes data or session state (journaled), as opposed to queries.
    pub mutates: bool,
    /// What it reaches beyond the data in memory: "files" (reads or
    /// writes the disk), "network", "upload" (writes to OSM). Callers
    /// other than the user get these only when granted (`Grants`,
    /// `Editor::run_with`); "upload" never.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub access: Vec<String>,
    /// More it reaches only with a param given (not null nor false):
    /// (param, access), as `view3d.export` reaches the network only to
    /// lay its meshes on downloaded elevation.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub access_if: Vec<(String, String)>,
}

/// What an action reaches beyond the data in memory (see ActionSpec).
pub fn access_for(id: &str) -> &'static [&'static str] {
    match id {
        "osm.upload" | "osm.upload_check" | "changeset.close" | "changeset.comment" | "note.create" | "note.comment" | "note.close" | "note.reopen" => &["network", "upload"],
        "changeset.list" | "changeset.get" | "note.list" => &["network"],
        "file.open" | "file.save" | "file.export_changes" | "data.export_geojson" | "reference.open" | "validator.load_rules" | "map.style" => &["files"],
        "tag.wiki_offline" | "validator.get_josm_rules" => &["network", "files"],
        "preset.add_pack" => &["files", "network"],
        "preset.set_pack_enabled" | "preset.remove_pack" => &["files"],
        "osm.download" | "osm.download_query" | "osm.download_polygon" | "osm.download_along" | "relation.download_members" | "osm.update" | "osm.update_areas" | "osm.download_referrers" | "osm.download_object" | "osm.history" | "osm.conflicts" | "tag.wiki" | "place.search" | "gpx.mine" | "gpx.open" | "gpx.area" => &["network"],
        _ => &[],
    }
}

fn spec(id: &str, name: &str, cat: &str, desc: &str, shortcut: Option<&str>, params: &[(&str, &str, bool)], mutates: bool) -> ActionSpec {
    ActionSpec {
        id: id.into(),
        name: name.into(),
        category: cat.into(),
        description: desc.into(),
        shortcut: shortcut.map(Into::into),
        icon: icon_for(id).map(Into::into),
        access: access_for(id).iter().map(|s| s.to_string()).collect(),
        access_if: Vec::new(),
        params: params
            .iter()
            .map(|(n, d, r)| Param::new(id, n, d, *r))
            .collect(),
        mutates,
    }
}

const IDS: &str = "list of ids (\"n1\", \"w-2\", \"r3\"); defaults to the selection";

fn icon_for(id: &str) -> Option<&'static str> {
    Some(match id {
        "file.open" => "folder-open",
        "file.new" => "file-plus",
        "session.reset" => "rotate-ccw",
        "file.save" => "save",
        "osm.download" | "osm.download_polygon" | "osm.download_along" | "relation.download_members" | "osm.download_referrers" | "osm.download_object" => "cloud-download",
        "osm.update" | "osm.update_areas" => "refresh-cw",
        "changeset.list" | "changeset.get" | "changeset.close" | "changeset.comment" => "git-commit-horizontal",
        "note.list" | "note.create" | "note.comment" | "note.close" | "note.reopen" => "message-square",
        "reference.open" | "reference.close" | "reference.select" | "reference.clear" | "reference.rename" | "reference.set_visible" => "map",
        "reference.to_data" => "file-input",
        "layer.rename" => "pencil",
        "layer.set_visible" => "eye",
        "layer.activate" | "layer.close" => "layers",
        "layer.merge" => "merge",
        "edit.undo" => "undo-2",
        "edit.redo" => "redo-2",
        "edit.history_go" => "history",
        "edit.set_tags" => "tag",
        "edit.set_coords" => "move",
        "edit.connect_node" => "plug",
        "edit.insert_node" | "edit.extend_way" | "draw.way" => "pencil",
        "draw.rectangle" => "rectangle-horizontal",
        "edit.paste_tags" => "clipboard-paste",
        "data.copy_tags" | "data.copy" => "clipboard-copy",
        "edit.paste" => "clipboard-paste",
        "draw.node" => "map-pin",
        "selection.clear" => "x",
        "selection.query" => "search",
        "selection.set" | "selection.add" | "selection.toggle" => "mouse-pointer-2",
        "selection.polygon" => "lasso-select",
        "preset.apply" => "shapes",
        "data.get" | "data.info" | "data.changes" => "info",
        "file.export_changes" => "file-diff",
        "data.export_geojson" => "file-output",
        "data.validate" => "triangle-alert",
        "data.review" | "osm.upload" => "cloud-upload",
        "map.style" => "palette",
        "module.list" | "module.set" | "data.inspect" => "puzzle",
        "osm.history" => "history",
        "validator.rules" | "validator.load_rules" | "validator.get_josm_rules" | "validator.catalog" | "validator.set_enabled" | "validator.test_rule" => "list-checks",
        "relation.add_member" | "relation.remove_member" | "relation.set_role" | "relation.move_member" | "relation.move_members" | "relation.remove_members" => "network",
        "osm.conflicts" | "conflict.choose" | "conflict.apply" | "conflict.list" => "git-merge",
        "filter.add" | "filter.set" | "filter.remove" | "filter.clear" | "filter.list" => "filter",
        "filter.levels" => "layers",
        "filter.only" => "focus",
        "tag.wiki" | "tag.wiki_offline" => "book-open",
        "reference.transfer_tag" => "arrow-right-left",
        "issue.fix" => "wrench",
        "issue.ignore" | "issue.unignore" => "eye-off",
        "app.actions" => "command",
        _ => return None,
    })
}

/// The `account` param of the actions that reach the server as someone.
const ACCOUNT: (&str, &str, bool) = ("account", "which of your accounts on the server: its name or id (default: the default one)", false);

fn core_specs() -> Vec<ActionSpec> {
    vec![
        spec("file.open", "Open file", "File", "Open an .osm or .osm.bz2 file as a new layer", Some("Cmd+O"), &[("path", "file path", true)], true),
        spec("session.reset", "New session", "File", "Start again from nothing: closes every data and reference layer and clears filters, issues and the clipboard. Refuses while a layer has unsaved edits unless \"force\" is true", None, &[("force", "true: discard unsaved edits", false)], true),
        spec("file.new", "New layer", "File", "Create an empty layer to draw on", Some("Cmd+N"), &[("name", "layer name", false)], true),
        spec("file.save", "Save", "File", "Save the active layer as .osm (JOSM compatible)", Some("Cmd+S"), &[("path", "path; defaults to the layer's own", false)], true),
        spec("osm.download", "Download area from OSM", "File", "Downloads an area from the configured server and merges it into the active layer (its API for small areas; on openstreetmap.org and OpenGeofiction, Overpass for large ones)", None, &[("bbox", "[min_lat, min_lon, max_lat, max_lon]", true), ("new_layer", "download into a new layer instead", false), ("server", "\"live\" (openstreetmap.org), \"dev\" or \"ogf\" (OpenGeofiction); default: the configured one", false), ("whole_relations", "true: also fetch the missing members of its relations (not boundaries)", false), ("relations_via", "\"api\" (default; batches of 200) or \"overpass\" (one query, openstreetmap.org and OpenGeofiction only; the API if it fails)", false)], true),
        spec("osm.download_query", "Download with a query", "File", "Download the objects matching a query (search syntax like building -addr:housenumber, or Overpass QL with {{bbox}}) in an area, through the Overpass of openstreetmap.org or OpenGeofiction, and select them", None, &[("query", "search syntax or Overpass QL", true), ("bbox", "[min_lat, min_lon, max_lat, max_lon]", true), ("new_layer", "download into a new layer instead", false), ("server", "\"live\" or \"ogf\"; default: the configured one if it has Overpass, else \"live\"", false)], true),
        spec("osm.download_polygon", "Download OSM data inside a polygon", "File", "Downloads everything inside a polygon (via Overpass on openstreetmap.org and OpenGeofiction; the polygon's bounding box from the API on the development server) and merges it into the active layer", None, &[("polygon", "[[lat, lon], ...] ring; default: the selected reference feature", false), ("new_layer", "download into a new layer instead", false), ("name", "the new layer's name", false), ("server", "\"live\", \"dev\" or \"ogf\"; default: the configured one", false)], true),
        spec("osm.download_along", "Download OSM data along a line", "File", "Downloads everything within a distance of a line (default: the selected reference feature, e.g. a GPS trace): via Overpass on openstreetmap.org and OpenGeofiction, in small boxes from the API on the development server", None, &[("line", "[[lat, lon], ...]; default: the selected reference feature", false), ("width", "metres on each side; default 100", false), ("new_layer", "download into a new layer instead", false), ("server", "\"live\", \"dev\" or \"ogf\"; default: the configured one", false)], true),
        spec("reference.open", "Open reference layer", "Layers", "Opens a GeoJSON, KML, KMZ, Shapefile, GPX or OSM file as a read-only reference layer", None, &[("path", "file path", true), ("name", "the layer's name (default: the file's)", false), ("task_url", "a Tasking Manager task boundary's URL, when it is one", false), ("site", "that Tasking Manager's site", false)], true),
        spec("reference.close", "Close reference layer", "Layers", "Closes a reference layer", None, &[("index", "position of the reference layer", true)], true),
        spec("reference.select", "Select reference feature", "Layers", "Selects a feature of a reference layer (e.g. a polygon to download)", None, &[("layer", "reference layer index", true), ("feature", "feature index", true)], true),
        spec("reference.clear", "Deselect reference feature", "Layers", "Clears the reference selection", None, &[], true),
        spec("layer.activate", "Activate layer", "Layers", "Change the active layer", None, &[("index", "layer position", true)], true),
        spec("layer.merge", "Merge layers", "Layers", "Merges a layer's data, edits included, into the active one (or \"into\") and removes it: its new objects get new ids; an object edited in both keeps the target's version", None, &[("from", "position of the layer to merge", true), ("into", "position of the target; default: the active layer", false)], true),
        spec("layer.close", "Delete layer", "Layers", "Removes the active layer (or the given one) from the session", None, &[("index", "layer position", false)], true),
        spec("layer.rename", "Rename layer", "Layers", "Renames a data layer", None, &[("index", "layer position; default the active one", false), ("name", "new name", true)], true),
        spec("layer.set_visible", "Show or hide layer", "Layers", "Shows or hides a data layer on the map", None, &[("index", "layer position; default the active one", false), ("visible", "true or false; default toggles", false)], true),
        spec("reference.rename", "Rename reference layer", "Layers", "Renames a reference layer", None, &[("index", "reference layer position", true), ("name", "new name", true)], true),
        spec("reference.set_visible", "Show or hide reference layer", "Layers", "Shows or hides a reference layer", None, &[("index", "reference layer position", true), ("visible", "true or false; default toggles", false)], true),
        spec("edit.undo", "Undo", "Edit", "Undo the last command", Some("Cmd+Z"), &[], true),
        spec("edit.redo", "Redo", "Edit", "Redo the last undone command", Some("Cmd+Shift+Z"), &[], true),
        spec("edit.history_go", "Go to history step", "Edit", "Undo or redo until N commands are applied", None, &[("done", "number of applied commands", true)], true),
        spec("edit.batch", "Run as one step", "Edit", "Run several actions in order as one undo step; if one fails, all are undone (params: name, calls: list of {action, params})", None, &[("calls", "list of {action, params}", true), ("name", "the undo step's name", false)], true),
        spec("tag.replace", "Find and replace in tags", "Edit", "Regular expressions over tag values (of keys matching \"key\" whole) or, with keys: true, over keys (renaming them); one undo step. Where: ids, else the selection, else all: true for all data; query narrows it down", None, &[("find", "regular expression", true), ("replace", "replacement, $1 for groups (\"\" removes)", true), ("key", "regular expression for the keys (values mode)", false), ("keys", "true: rename keys", false), ("query", "only objects matching it", false), ("ids", IDS, false), ("all", "true: all data instead of the selection", false)], true),
        spec("tag.replace_preview", "Preview a find and replace", "Edit", "What tag.replace would change (same params), without changing anything", None, &[("find", "regular expression", true), ("replace", "replacement", true)], false),
        spec("edit.set_tags_each", "Change each one's tags", "Edit", "Change tags object by object, as one undo step: {changes: {\"n1\": {key: value|null}, \"w2\": {...}}}", None, &[("changes", "object {id: {key: value|null}}", true), ("name", "the undo step's name", false)], true),
        spec("edit.set_tags", "Change tags", "Edit", "Change tags; a null value deletes the key", None, &[("tags", "object {key: value|null}", true), ("ids", IDS, false)], true),
        spec("edit.set_coords", "Move nodes to coordinates", "Edit", "Place nodes at exact coordinates", None, &[("coords", "object {\"n1\": [lat, lon]}", true)], true),
        spec("edit.connect_node", "Connect node", "Edit", "Move a node onto another node (merging them) or onto a way (becoming a junction of it), in one step", None, &[("node", "node id", true), ("to", "node or way id", true), ("between", "[a, b]: the way segment, for a way", false), ("lat", "latitude on the way", false), ("lon", "longitude on the way", false)], true),
        spec("edit.insert_node", "Insert node into way", "Edit", "Insert a new or existing node into a way", None, &[("way", "way id", true), ("index", "position", true), ("node", "existing node id", false), ("lat", "latitude", false), ("lon", "longitude", false)], true),
        spec("edit.extend_way", "Extend way", "Edit", "Add nodes to the start or end of a way", None, &[("way", "way id", true), ("nodes", "list of ids or [lat, lon]", true), ("at_start", "add at the start", false)], true),
        spec("draw.node", "Add point", "Draw", "Create a standalone node", None, &[("lat", "latitude", true), ("lon", "longitude", true), ("tags", "object {key: value}", false)], true),
        spec("draw.rectangle", "Add rectangle", "Draw", "A rectangular area: one side from a to b, the opposite side through c (default tags building=yes); a_node / b_node: existing nodes to use as those corners (a wall shared with a neighbour)", None, &[("a", "[lat, lon]", true), ("b", "[lat, lon]", true), ("c", "[lat, lon] on the opposite side", true), ("a_node", "node id for corner a", false), ("b_node", "node id for corner b", false), ("a_on", "{way, index}: put corner a into that way at that position (a neighbour's wall)", false), ("b_on", "{way, index} for corner b", false), ("tags", "object {key: value}", false)], true),
        spec("edit.paste_tags", "Paste tags", "Edit", "Set tags from text (key=value per line) on the selection", None, &[("text", "key=value lines", true), ("ids", IDS, false)], true),
        spec("data.copy", "Copy", "Edit", "Copy the selected objects (ways with their nodes, relations with their members) to paste them in any layer", None, &[], true),
        spec("edit.paste", "Paste", "Edit", "Paste the copied objects as new ones into the active layer, centered on a point or where they were", None, &[("at", "[lat, lon] to center them on; default: where they were", false)], true),
        spec("data.copy_tags", "Copy tags", "Edit", "The selection's shared tags as key=value lines", None, &[], false),
        spec("draw.way", "Add way", "Draw", "Create a way from existing nodes or coordinates", None, &[("nodes", "list of ids or [lat, lon]", true), ("closed", "close the way", false), ("tags", "object {key: value}", false)], true),
        spec("selection.set", "Select", "Selection", "Replace the selection", None, &[("ids", "list of ids", true)], true),
        spec("selection.add", "Add to selection", "Selection", "Add to the selection", None, &[("ids", "list of ids", true)], true),
        spec("selection.toggle", "Toggle selection", "Selection", "Add to or remove from the selection", None, &[("ids", "list of ids", true)], true),
        spec("selection.clear", "Deselect", "Selection", "Clear the selection", Some("Escape"), &[], true),
        spec("place.search", "Find a place", "View", "Places matching a name or an address, best first, from OpenStreetMap Nominatim (as ⌘K does): name, kind, lat, lon, bbox [min_lat, min_lon, max_lat, max_lon] and the OSM object it is (id), when it is one", None, &[("query", "a place's name or an address", true), ("outline", "true: also its outline's outer rings (area), when it has one", false)], false),
        spec("view.go_to", "Go to a place", "View", "Move the map to an area (bbox) or a point (lat, lon). Only in the app", None, &[("bbox", "[min_lat, min_lon, max_lat, max_lon]", false), ("lat", "latitude", false), ("lon", "longitude", false)], false),
        spec("data.query", "Find by tags", "Data", "The ids of what matches a query (the selection stays as it is): highway=residential name~main -oneway type:way", None, &[("query", "query", true), ("limit", "at most this many ids", false)], false),
        spec("selection.polygon", "Select inside a shape", "Selection", "Select what lies inside a polygon (a lasso): ways with every node inside, and points inside; hidden objects are left out", None, &[("polygon", "[[lat, lon], ...]", true), ("add", "true: add to the selection", false)], true),
        spec("selection.query", "Select by tags", "Selection", "Select everything matching a query: highway=residential name~main -oneway type:way", None, &[("query", "query", true)], true),
        spec("preset.add_pack", "Add a preset pack", "Presets", "Add presets from a JOSM presets file (XML) or a Mapache pack (JSON), from a path or a URL; kept in the config folder", None, &[("path", "file", false), ("url", "address", false)], false),
        spec("preset.packs", "Preset packs", "Presets", "The preset packs: id, name, how many presets, on or off, built in or added", None, &[], false),
        spec("preset.set_pack_enabled", "Turn a preset pack on or off", "Presets", "Use a pack's presets or not (kept for next time)", None, &[("id", "pack id", true), ("enabled", "true or false", true)], false),
        spec("preset.remove_pack", "Remove a preset pack", "Presets", "Remove a pack added before (not a built-in one)", None, &[("id", "pack id", true)], false),
        spec("preset.search", "Find presets", "Presets", "Presets whose name or terms match, best first: id, name, the tags that identify each, geometries", None, &[("query", "words to look for", true), ("geometry", "point, vertex, line, area or relation", false), ("limit", "at most this many (default 20)", false)], false),
        spec("preset.get", "Preset", "Presets", "A preset: its tags, the tags applying it adds, geometries and fields (key, label, type, options)", None, &[("id", "preset id", true)], false),
        spec("preset.apply", "Apply preset", "Presets", "Change the feature type of objects by applying a preset", None, &[("preset", "preset id", true), ("ids", IDS, false)], true),
        spec("data.get", "Get objects", "Data", "Return objects with their tags and geometry", None, &[("ids", IDS, false)], false),
        spec("data.changes", "Pending changes", "Data", "Counts what an upload would send: created, modified and deleted objects", None, &[], false),
        spec("file.export_changes", "Export changes (osmChange)", "File", "Writes the pending changes as an .osc file", None, &[("path", "file path", true)], true),
        spec("data.export_geojson", "Export as GeoJSON", "File", "Writes objects (default: the selection) as a GeoJSON file: a node as a point, a way as a line or an area, a multipolygon as a multipolygon, another relation as its members; tags as properties", None, &[("path", "file path", true), ("ids", "objects, e.g. [\"w12\", \"r3\"]; default: the selection", false)], false),
        spec("relation.add_member", "Add to relation", "Edit", "Add objects (default: the selection) to a relation", None, &[("relation", "relation id, e.g. \"r123\"", true), ("ids", IDS, false), ("role", "member role", false), ("index", "position; default the end", false)], true),
        spec("relation.remove_member", "Remove relation member", "Edit", "Remove the member at a position", None, &[("relation", "relation id", true), ("index", "member position", true)], true),
        spec("relation.set_role", "Set member role", "Edit", "Change the role of the member at a position", None, &[("relation", "relation id", true), ("index", "member position", true), ("role", "new role", true)], true),
        spec("relation.move_member", "Move relation member", "Edit", "Reorder members", None, &[("relation", "relation id", true), ("from", "position", true), ("to", "new position", true)], true),
        spec("relation.move_members", "Move relation members", "Edit", "Move several members (e.g. a stop and its platform) together: taken out, then put back in their order at a position of the remaining list", None, &[("relation", "relation id", true), ("indices", "member positions", true), ("to", "position in the list without them", true)], true),
        spec("relation.remove_members", "Remove relation members", "Edit", "Remove the members at these positions", None, &[("relation", "relation id", true), ("indices", "member positions", true)], true),
        spec("relation.download_members", "Download missing members", "Data", "Downloads the members of the selected relations that aren't loaded yet, and the nodes of member ways, from the server the layer's data came from; for a route master, its routes come whole (members of other member relations stay as they are)", None, &[("ids", "relations; default: the selected ones", false)], true),
        spec("osm.download_object", "Download objects by id", "Data", "Downloads objects by their ids (ways with their nodes, relations with their members) from the server the layer's data came from, into the active layer", None, &[("ids", "list of ids like \"w123\"", true), ("new_layer", "download into a new layer instead", false)], true),
        spec("osm.upload_check", "Check an unsure upload", "File", "When an upload stopped not knowing whether a part reached its changeset, uploads are refused until it is checked: this reads the changeset again. Arrived: the active layer gets the ids (when it holds those objects); not there: uploads can go on; still unknown: look at it on the server, then discard", None, &[("discard", "true: forget it without checking (you looked at the changeset and know)", false), ACCOUNT], false),
        spec("gpx.mine", "Your GPS traces", "Data", "The signed-in mapper's GPS traces on the server (private ones too): id, name, description, tags, visibility, when uploaded, where they start. Needs an account signed in allowing Mapache to read GPS traces", None, &[ACCOUNT], false),
        spec("gpx.open", "Open one of your GPS traces", "Data", "Download one of the mapper's GPS traces (see gpx.mine) and open it as a reference layer", None, &[("id", "the trace's id", true), ("name", "the layer's name (default the trace's)", false), ACCOUNT], true),
        spec("gpx.area", "GPS traces in an area", "Data", "The points of every public GPS trace in an area (at most 0.25 square degrees), together as one reference layer: the tracks of identifiable traces with their order, the rest as segments", None, &[("bbox", "[min_lat, min_lon, max_lat, max_lon]", true), ("pages", "at most this many pages of 5000 points (default 10)", false), ("name", "the layer's name", false)], true),
        spec("changeset.list", "Your changesets", "Data", "The signed-in mapper's latest changesets on the upload server, open ones too", None, &[("limit", "how many (default 20, at most 100)", false), ACCOUNT], false),
        spec("changeset.get", "A changeset and its discussion", "Data", "One changeset: tags, counts, dates and its discussion", None, &[("id", "changeset id", true)], false),
        spec("changeset.close", "Close a changeset", "Data", "Close one of your open changesets", None, &[("id", "changeset id", true), ACCOUNT], false),
        spec("note.list", "Notes in an area", "Data", "The OSM notes of an area on the editing server, open and closed, with their comments", None, &[("bbox", "the area", true)], false),
        spec("note.create", "Open a note", "Data", "Open an OSM note at a place (needs the \"modify notes\" permission)", None, &[("lat", "latitude", true), ("lon", "longitude", true), ("text", "what the note says", true), ACCOUNT], false),
        spec("note.comment", "Comment on a note", "Data", "Add a comment to an OSM note", None, &[("id", "note id", true), ("text", "the comment", true), ACCOUNT], false),
        spec("note.close", "Close a note", "Data", "Close an OSM note as resolved, with an optional comment", None, &[("id", "note id", true), ("text", "a closing comment", false), ACCOUNT], false),
        spec("note.reopen", "Reopen a note", "Data", "Reopen a closed OSM note, with an optional comment", None, &[("id", "note id", true), ("text", "why", false), ACCOUNT], false),
        spec("changeset.comment", "Comment on a changeset", "Data", "Add a comment to a changeset's discussion (needs the \"comment on changesets\" permission)", None, &[("id", "changeset id", true), ("text", "the comment", true), ACCOUNT], false),
        spec("osm.update", "Update selection", "Data", "Downloads the server's current version of the selected objects (ways with their nodes): newer versions replace untouched objects, edited ones are kept (the upload checks them), and objects deleted on the server since are dropped when untouched and unused", None, &[("ids", "objects; default: the selection", false)], true),
        spec("osm.update_areas", "Update data", "Data", "Downloads the active layer's downloaded areas again, and runs again the queries that brought data into it, and merges them; untouched objects the new download of an area lacks are asked for by id and dropped if the server deleted them", None, &[], true),
        spec("osm.download_referrers", "Download parent ways and relations", "Data", "Downloads the ways and relations that use the selected objects (a node's ways and relations, a way's or relation's relations), ways with their nodes", None, &[("ids", "objects; default: the selection", false)], true),
        spec("issue.ignore", "Ignore an issue", "Data", "Stop showing a warning or note of the last validation: this one (its check, on these objects) or, with all, every one like it. Errors can't be ignored", None, &[("index", "position in the issue list", true), ("all", "true: every issue of this kind", false)], true),
        spec("issue.unignore", "Show ignored issues again", "Data", "Take an ignored issue (by its key) or, without one, every ignored issue off the ignore list", None, &[("key", "the key issue.ignore answered", false)], true),
        spec("validator.catalog", "Validator checks and rules", "Data", "Every check (built-in and of modules) and rule file, and whether each is on; with \"set\", that file's rules", None, &[("set", "a rule file's name, to list its rules", false)], false),
        spec("validator.set_enabled", "Turn a check or rule on or off", "Data", "Turn a check (its code), a rule file (set:name) or a rule (rule:file:id) on or off for this session", None, &[("id", "code, set:name or rule:file:id", true), ("enabled", "true or false", true)], false),
        spec("validator.test_rule", "Try a rule on the data", "Data", "Which objects of the active layer a rule would flag: a rule of your own (as in Settings → Validation) or MapCSS", None, &[("rule", "{when, on, must, key, arg, …}", false), ("mapcss", "rule file text", false)], false),
        spec("validator.rules", "Validator rule files", "Data", "The rule files in use (JOSM tag-checker MapCSS), with rule counts", None, &[], false),
        spec("validator.load_rules", "Add a validator rule file", "Data", "Copy a JOSM tag-checker .mapcss file into the config folder and use it", None, &[("path", ".mapcss file", true)], false),
        spec("validator.get_josm_rules", "Get JOSM's validator rules", "Data", "Download JOSM's tag-checker rule files (GPL) into the config folder and use them", None, &[], false),
        spec("osm.history", "Object history", "Data", "Every version of an object on the configured server: who, when, in which changeset, what changed", None, &[("id", "e.g. \"w123\"", true)], false),
        spec("module.list", "List modules", "App", "Optional modules (e.g. public transport) and whether they are on", None, &[], false),
        spec("module.set", "Turn a module on or off", "App", "Enable or disable a module's tools, checks and panels", None, &[("id", "module id", true), ("enabled", "true or false", true)], false),
        spec("data.inspect", "Inspect the selection", "Data", "What the modules report about the selection (e.g. a route's stops and gaps)", None, &[], false),
        spec("map.style", "Map style", "View", "Switch the map style: \"dark\", \"light\" or the path of a MapCSS file", None, &[("style", "dark, light or a .mapcss path", true)], false),
        spec("filter.add", "Add view filter", "View", "Hide or dim objects matching a query (they can't be selected while filtered)", None, &[("query", "e.g. \"building\" or \"landuse | natural\"", true), ("mode", "\"hide\" (default) or \"dim\"", false), ("invert", "apply to what does NOT match (\"only roads\")", false)], false),
        spec("filter.set", "Change view filter", "View", "Turn a filter on or off, or change it", None, &[("index", "filter position", true), ("enabled", "true or false; default toggles", false), ("mode", "hide or dim", false), ("invert", "true or false", false)], false),
        spec("filter.remove", "Remove view filter", "View", "Removes a filter", None, &[("index", "filter position", true)], false),
        spec("filter.clear", "Remove all view filters", "View", "Shows everything again", None, &[], false),
        spec("reference.to_data", "Convert to data", "Layers", "Copies a reference layer's lines, areas and points (a GPS trace's tracks and waypoints) into the active layer as new ways and nodes, simplified (one undo step). Only from sources whose license allows it in OSM", None, &[("index", "the reference layer; default: the selected feature's", false), ("feature", "only this feature of it", false), ("tolerance", "meters of simplification (0 keeps every point; default 3)", false)], true),
        spec("reference.transfer_tag", "Copy a property from reference points to ways", "Data", "For each way matching a query (default footway=sidewalk), the most common value of a property among a reference layer's points within some meters, written as a tag where the way has none (e.g. surfaces suggested by an AI classifier such as Deep Pavements)", None, &[("property", "the points' property, e.g. surface", true), ("key", "the tag to write; default the property's name", false), ("layer", "reference layer index; default the selected or first one", false), ("match", "which ways (search syntax); default footway=sidewalk", false), ("meters", "how far points count; default 5", false), ("overwrite", "true: replace existing values too", false)], true),
        spec("tag.wiki_card", "Tag documentation (offline)", "Data", "What the downloaded OSM wiki says about a key or tag: description, status, replacements, where it goes, what it implies and goes with; no network (see tag.wiki_offline)", None, &[("key", "key", true), ("value", "value (optional)", false), ("lang", "language; default the interface's", false)], false),
        spec("tag.wiki_offline", "Download the OSM wiki for offline use", "Data", "Keeps the wiki's tag descriptions, status and replacements on this computer (from taginfo, ≈26 MB download, ≈2 MB kept): wiki cards and outdated tag warnings work offline and send nothing", None, &[("remove", "true: delete the downloaded copy", false)], false),
        spec("tag.wiki", "Look a tag up in the OSM wiki", "Data", "Description, status (approved, deprecated…), image, page in your language and usage of a key or tag, from the OSM wiki and taginfo", None, &[("key", "key", true), ("value", "value (optional)", false), ("lang", "language; default the interface's", false)], false),
        spec("filter.only", "Show only some objects", "View", "Hide everything but these objects: a relation with its members and their nodes, a way with its nodes, a node alone; without ids, show everything again", None, &[("ids", "ids, e.g. [\"w12\", \"r3\"]; omit to show all", false), ("id", "one id", false)], false),
        spec("filter.list", "List view filters", "View", "The filters and whether they are on", None, &[], false),
        spec("filter.levels", "Hide levels", "View", "Hide everything on some levels (layer=*, else bridges 1, tunnels -1, the ground 0): the metro underground, bridges…; without \"hidden\", says which are hidden and which the data has", None, &[("hidden", "levels to hide, e.g. [-1, -2]; [] shows all", false)], false),
        spec("osm.conflicts", "Check upload conflicts", "File", "Asks the server for the current version of everything you changed; merges what doesn't clash and lists what does", None, &[], false),
        spec("conflict.list", "List upload conflicts", "File", "Objects changed both here and on the server, with the clashing parts", None, &[], false),
        spec("conflict.choose", "Choose a side in a conflict", "File", "Keep mine or take theirs for one clashing part (or all parts with \"part\" omitted)", None, &[("index", "conflict position", true), ("side", "\"mine\" or \"theirs\"", true), ("part", "e.g. \"tag:name\", \"position\", \"nodes\", \"members\", \"existence\"", false)], false),
        spec("conflict.apply", "Apply conflict choices", "File", "Applies the decided conflicts; the next upload then goes through", None, &[], false),
        spec("osm.upload", "Upload changes", "File", "Uploads the pending changes of the active layer, in parts of 1000 and changesets of 10000 when there are more (needs a signed-in account; refuses while there are validation errors)", None, &[("comment", "changeset comment", true), ("source", "changeset source", false), ("review", "true: ask for a review of the edits (review_requested=yes)", false), ("tags", "object {key: value}: more changeset tags (hashtags, locale…)", false), ("ids", "upload only these objects' changes (and the new objects they need)", false), ("changeset", "id of one of your open changesets to upload into (its own tags stay)", false), ("keep_open", "true: leave the changeset open afterwards", false), ACCOUNT], false), // not journaled: replaying a script must never upload again
        spec("data.review", "Review changes", "Data", "Lists what an upload would send, with preset names, a suggested changeset comment and the validator's issues", None, &[], false),
        spec("data.validate", "Validate", "Data", "Checks the data for problems (crossing roads, deprecated tags, untagged ways…) and lists them with fixes", None, &[("scope", "\"changes\" (default) or \"all\"", false)], false),
        spec("issue.fix", "Fix issue", "Data", "Applies the suggested fix of an issue from the last validation; a fix that asks for a choice (untagged: choose a type) only selects its objects and answers {choose_type, next: \"preset.apply\"}", None, &[("index", "issue position", true)], false),
        spec("data.info", "Data summary", "Data", "Count objects and changes in the active layer", None, &[], false),
        spec("app.actions", "List actions", "App", "Return all actions with their parameters", None, &[], false),
    ]
}

impl Editor {
    /// Every action: core actions plus one per tool.
    pub fn actions(&self) -> Vec<ActionSpec> {
        let mut v = core_specs();
        v.extend(self.modules.iter().filter(|(_, on)| *on).flat_map(|(m, _)| m.actions()));
        for t in &self.tools {
            let i = t.info();
            v.push(ActionSpec {
                id: format!("tool.{}", i.id),
                name: i.name.into(),
                category: i.category.label().into(),
                description: i.description.into(),
                shortcut: i.shortcut.map(Into::into),
                icon: Some(i.icon.into()),
                params: i
                    .params
                    .iter()
                    .map(|p| Param { name: p.name.into(), description: p.label.into(), required: false, schema: Some(tool_param_schema(&p.kind)) })
                    // Panel tools take what their panel fills in (see the
                    // description): never run bare from a key or the palette.
                    .chain((i.category == mapache_tools::Category::Panel).then(|| Param { name: "…".into(), description: "see the description".into(), required: true, schema: None }))
                    .collect(),
                mutates: true,
                // Tools work on the data in memory only.
                access: Vec::new(),
                access_if: Vec::new(),
            });
        }
        v
    }

    /// Add a data set read elsewhere (e.g. on a background thread) as if
    /// `file.open` had run: same layer, same result, journaled as
    /// `file.open {path}` so sessions replay.
    pub fn open_loaded(&mut self, path: PathBuf, ds: DataSet, stats: mapache_io::ReadStats, millis: u64) -> Value {
        self.journal.push(ActionCall::new("file.open", json!({ "path": path })));
        self.add_loaded(path, ds, stats, millis)
    }

    fn add_loaded(&mut self, path: PathBuf, ds: DataSet, stats: mapache_io::ReadStats, millis: u64) -> Value {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let idx = self.add_layer(Layer::new(name, ds, Some(path)));
        json!({
            "layer": idx,
            "nodes": stats.nodes, "ways": stats.ways, "relations": stats.relations,
            "incomplete": stats.incomplete,
            "millis": millis,
        })
    }

    /// Add a downloaded data set: merged into the active layer, or as a new
    /// layer when asked (or when there is none).
    /// Merge downloaded data into the active layer, or add it as a new
    /// one. Data from `server` only merges into a layer from that same
    /// server (or one with only new objects): mixing ids of two servers
    /// would make the layer impossible to upload anywhere.
    pub fn add_downloaded(&mut self, ds: DataSet, name: &str, new_layer: bool, server: &mapache_io::osm_auth::Server) -> Value {
        let counts = ds.live_counts();
        let web = server.web.clone();
        let other = self.layer().filter(|l| !new_layer && l.server() != Some(web.as_str()) && (l.server().is_some() || l.ds.has_server_objects())).map(|l| l.ds.server.clone());
        match self.layer_mut() {
            Some(l) if !new_layer && other.is_none() => {
                l.ds.server = Some(web);
                let st = l.ds.merge(&ds);
                self.emit(Event::DataChanged);
                self.emit(Event::LayersChanged);
                // One format (the optional part as its last value) so the
                // interface can translate the message whole.
                let kept = if st.conflicts > 0 { format!(", {} changed on the server since you edited them (kept yours)", st.conflicts) } else { String::new() };
                self.emit(Event::Message(format!("Downloaded {} nodes, {} ways: {} new, {} updated{kept}", counts.0, counts.1, st.added, st.updated)));
                json!({ "merged": true, "added": st.added, "updated": st.updated, "conflicts": st.conflicts })
            }
            _ => {
                let mut ds = ds;
                ds.server = Some(web);
                let mut layer = Layer::new(name, ds, None);
                layer.saved_at = Some(0); // fresh from the server: nothing to save yet
                let idx = self.add_layer(layer);
                let why = match other {
                    Some(Some(from)) => format!(" (the active one has data from {})", crate::server_label(&from)),
                    Some(None) => " (the active one has data from a file)".to_string(),
                    None => String::new(),
                };
                self.emit(Event::Message(format!("Downloaded {} nodes, {} ways from {} into a new layer{why}", counts.0, counts.1, crate::server_label(&server.web))));
                json!({ "merged": false, "layer": idx, "nodes": counts.0, "ways": counts.1 })
            }
        }
    }

    /// The relations `p` is about ("ids", else the selected ones), the
    /// members they lack and the routes of route masters to fill once
    /// loaded (`DataSet::members_to_download`), for
    /// `relation.download_members`.
    pub fn missing_members(&self, p: &Value) -> Result<(Vec<OsmId>, Vec<OsmId>, Vec<OsmId>), String> {
        let prims = match p.get("ids") {
            Some(_) => self.ids_param(p, false)?,
            None => self.selection().to_vec(),
        };
        let l = self.layer().ok_or("no layer")?;
        let rels: Vec<_> = prims.iter().filter_map(|&p| p.relation()).collect();
        if rels.is_empty() {
            return Err("Select a relation first".into());
        }
        let (mut missing, mut then): (Vec<OsmId>, Vec<OsmId>) = (Vec::new(), Vec::new());
        for &r in &rels {
            let (ids, routes) = l.ds.members_to_download(r);
            for (from, to) in [(ids, &mut missing), (routes, &mut then)] {
                for id in from {
                    if !to.contains(&id) {
                        to.push(id);
                    }
                }
            }
        }
        if missing.is_empty() {
            return Err("All members are already downloaded".into());
        }
        Ok((rels.into_iter().map(|r| l.ds.osm_id(Prim::Relation(r))).collect(), missing, then))
    }

    /// Merge downloaded members of `rels` into the active layer (read
    /// elsewhere, e.g. on a background thread). `gone`: ids the server
    /// doesn't have.
    pub fn add_members(&mut self, rels: &[OsmId], ds: DataSet, gone: usize) -> Value {
        let Some(l) = self.layer_mut() else { return json!({ "downloaded": 0 }) };
        let lacking = |ds: &DataSet| rels.iter().filter_map(|&id| ds.find_relation(id.id)).map(|r| ds.members_to_download(r).0.len()).sum::<usize>();
        let before = lacking(&l.ds);
        l.ds.merge(&ds);
        let after = lacking(&l.ds);
        self.emit(Event::DataChanged);
        self.emit(Event::LayersChanged);
        let not_found = if gone > 0 { format!(", {gone} not on the server any more") } else { String::new() };
        // A route master's routes count once (their members weren't known).
        let downloaded = before.saturating_sub(after);
        self.emit(Event::Message(format!("Downloaded {downloaded} missing members{not_found}")));
        json!({ "downloaded": downloaded, "still_missing": after, "gone": gone })
    }

    /// The objects `p` names ("ids", else the selection) that exist on the
    /// server the layer came from, for `osm.update` and
    /// `osm.download_referrers`.
    pub fn server_objects(&self, p: &Value) -> Result<Vec<OsmId>, String> {
        let prims = match p.get("ids") {
            Some(_) => self.ids_param(p, false)?,
            None => self.selection().to_vec(),
        };
        let l = self.layer().ok_or("no layer")?;
        if prims.is_empty() {
            return Err("Select something first".into());
        }
        if l.server().is_none() {
            return Err("This layer's data came from a file, not from a server".into());
        }
        let ids: Vec<OsmId> = prims.iter().map(|&q| l.ds.osm_id(q)).filter(|i| i.id > 0).collect();
        if ids.is_empty() {
            return Err("The selection is all new: nothing of it is on the server yet".into());
        }
        Ok(ids)
    }

    /// What brought the active layer's data, for `osm.update_areas`: the
    /// areas downloaded, and the queries (text and area).
    pub fn update_sources(&self) -> Result<(Vec<mapache_core::BBox>, Vec<(String, mapache_core::BBox)>), String> {
        let l = self.layer().ok_or("no layer")?;
        if l.server().is_none() || (l.ds.bounds.is_empty() && l.queries.is_empty()) {
            return Err("This layer has no downloaded areas to update".into());
        }
        let mut v: Vec<mapache_core::BBox> = Vec::new();
        for b in &l.ds.bounds {
            if !v.contains(b) {
                v.push(*b);
            }
        }
        Ok((v, l.queries.clone()))
    }

    /// Merge the server's current versions (read elsewhere, e.g. on a
    /// background thread): newer ones replace untouched objects, edited
    /// ones stay; `gone`, deleted on the server, are dropped when
    /// untouched and unused.
    pub fn apply_update(&mut self, ds: DataSet, gone: &[OsmId]) -> Value {
        let Some(l) = self.layer_mut() else { return Value::Null };
        let st = l.ds.merge(&ds);
        let (dropped, kept) = l.ds.forget_deleted_on_server(gone);
        l.selection.retain(|&p| l.ds.is_live(p));
        self.issues_for = None;
        self.emit(Event::DataChanged);
        self.emit(Event::SelectionChanged);
        self.emit(Event::LayersChanged);
        // The optional parts as the last value, so the message translates.
        let mut more = String::new();
        if st.conflicts > 0 {
            more.push_str(&format!(", {} changed on the server since you edited them (kept yours)", st.conflicts));
        }
        if !kept.is_empty() {
            more.push_str(&format!(", {} deleted there but edited or still used here (kept)", kept.len()));
        }
        self.emit(Event::Message(format!("Updated from the server: {} newer, {} deleted there{more}", st.updated + st.added, dropped.len())));
        json!({ "updated": st.updated, "added": st.added, "conflicts": st.conflicts, "deleted": dropped.len(), "kept": kept.iter().map(ToString::to_string).collect::<Vec<_>>() })
    }

    /// Merge a fresh download of the layer's `areas` (`osm.update_areas`),
    /// and the untouched objects in them it lacks: ask the server for
    /// those by id ([`Editor::apply_update`] then drops the deleted ones).
    pub fn apply_area_update(&mut self, ds: DataSet, areas: &[mapache_core::BBox]) -> (Value, Vec<OsmId>) {
        let Some(l) = self.layer_mut() else { return (Value::Null, Vec::new()) };
        let st = l.ds.merge(&ds);
        let mut absent: Vec<OsmId> = Vec::new();
        for b in areas {
            for id in l.ds.absent_from(&ds, b) {
                if !absent.contains(&id) {
                    absent.push(id);
                }
            }
        }
        self.issues_for = None;
        self.emit(Event::DataChanged);
        self.emit(Event::LayersChanged);
        let kept = if st.conflicts > 0 { format!(", {} changed on the server since you edited them (kept yours)", st.conflicts) } else { String::new() };
        self.emit(Event::Message(format!("Updated {} areas: {} new, {} updated{kept}", areas.len(), st.added, st.updated)));
        (json!({ "areas": areas.len(), "added": st.added, "updated": st.updated, "conflicts": st.conflicts, "to_check": absent.len() }), absent)
    }

    /// Merge downloaded parent ways and relations (`osm.download_referrers`).
    pub fn add_referrers(&mut self, ds: DataSet) -> Value {
        let whole = |m: &mapache_core::Meta| m.is_live() && !m.is_incomplete();
        let ways = ds.way_indices().filter(|&w| whole(&ds.way(w).meta.get())).count();
        let rels = ds.relation_indices().filter(|&r| whole(&ds.relation(r).meta.get())).count();
        let Some(l) = self.layer_mut() else { return Value::Null };
        let st = l.ds.merge(&ds);
        self.issues_for = None;
        self.emit(Event::DataChanged);
        self.emit(Event::LayersChanged);
        self.emit(Event::Message(format!("Downloaded {ways} ways and {rels} relations that use the selection ({} new here)", st.added)));
        json!({ "ways": ways, "relations": rels, "added": st.added, "updated": st.updated })
    }

    /// Add a reference layer read elsewhere (e.g. on a background thread),
    /// journaled as `reference.open {path}`.
    pub fn add_reference(&mut self, path: PathBuf, data: mapache_io::vector::VectorLayer) -> Value {
        self.add_reference_as(path, data, None, None)
    }

    /// A reference layer with a name of its own (a remote control
    /// `layer_name`) and the task whose boundary it is.
    pub fn add_reference_as(&mut self, path: PathBuf, data: mapache_io::vector::VectorLayer, name: Option<String>, task: Option<crate::tasking::TaskArea>) -> Value {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let name = name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| path.file_name().unwrap_or_default().to_string_lossy().into_owned());
        let features = data.features.len();
        for w in &data.warnings {
            self.emit(Event::Message(format!("{name}: {w}")));
        }
        self.references.push(crate::ReferenceLayer {
            uid: NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            name,
            path,
            data,
            visible: true,
            task,
        });
        self.emit(Event::LayersChanged);
        json!({ "index": self.references.len() - 1, "features": features })
    }

    /// The Tasking Manager task being worked on (the first task boundary
    /// among the reference layers) and the active layer's changed objects
    /// outside every task boundary.
    pub fn task_check(&self) -> Option<(crate::tasking::TaskArea, Vec<mapache_core::Prim>)> {
        let tasks: Vec<&crate::ReferenceLayer> = self.references.iter().filter(|r| r.task.is_some()).collect();
        let task = tasks.first()?.task.clone()?;
        let areas: Vec<&[mapache_core::LatLon]> = tasks.iter().flat_map(|r| r.data.features.iter().flat_map(|f| f.outer_rings())).collect();
        let l = self.layer()?;
        Some((task, crate::tasking::outside(&l.ds, &areas)))
    }

    /// Whether an action can run now; the error says why not.
    pub fn check(&self, id: &str) -> Result<(), String> {
        // A module's own actions say themselves what they need.
        if self.module_with_action(id).is_some() {
            return Ok(());
        }
        let needs_layer = !matches!(
            id,
            "file.open" | "file.new" | "session.reset" | "app.actions" | "preset.add_pack" | "preset.packs" | "preset.set_pack_enabled" | "preset.remove_pack" | "osm.download" | "osm.download_polygon" | "reference.open" | "reference.close" | "reference.select" | "reference.clear" | "reference.rename" | "reference.set_visible" | "reference.to_data"
        );
        if id == "osm.download_polygon" && self.selected_feature().is_none_or(|f| !f.is_area()) {
            return Err("Select a polygon of a reference layer first".into());
        }
        let Some(l) = self.layer() else {
            return if needs_layer { Err("Open or create a layer first".into()) } else { Ok(()) };
        };
        match id {
            "edit.undo" if !l.history.can_undo() => Err("Nothing to undo".into()),
            "edit.redo" if !l.history.can_redo_on(&l.ds) => Err("Nothing to redo".into()),
            "file.save" if l.path.is_none() => Err("Specify a path with \"path\"".into()),
            "relation.download_members" => self.missing_members(&Value::Null).map(|_| ()),
            "osm.update" | "osm.download_referrers" => self.server_objects(&Value::Null).map(|_| ()),
            "osm.update_areas" => self.update_sources().map(|_| ()),
            "layer.merge" if self.layers.len() < 2 => Err("There is only one layer".into()),
            _ => match id.strip_prefix("tool.") {
                Some(t) => self.tool(t).ok_or("unknown tool")?.check(&l.ds, &l.selection),
                None => Ok(()),
            },
        }
    }

    /// Run an action. Mutating actions that succeed are journaled.
    pub fn run(&mut self, call: &ActionCall) -> Result<Value, String> {
        let r = self.dispatch(&call.action, &call.params);
        let mutates = call.action.starts_with("tool.")
            || core_specs().iter().any(|s| s.id == call.action && s.mutates);
        if r.is_ok() && mutates {
            self.journal.push(call.clone());
        }
        if let Err(e) = &r {
            self.emit(Event::Message(e.clone()));
        }
        r
    }

    pub fn run_id(&mut self, id: &str, params: Value) -> Result<Value, String> {
        self.run(&ActionCall::new(id, params))
    }

    fn dispatch(&mut self, id: &str, p: &Value) -> Result<Value, String> {
        if let Some(tool) = id.strip_prefix("tool.") {
            self.check(id)?;
            let (cmd, select) = self.preview_tool(tool, p)?;
            let summary = cmd.name.clone();
            let changed = self.commit(cmd, select);
            return Ok(json!({ "changed": changed, "summary": summary }));
        }
        // What only reaches servers or files: its own work, done here.
        if let Some(work) = self.detached(id, p) {
            return work();
        }
        // Downloads: planned, fetched and applied here (the app fetches
        // on its loader thread instead).
        if let Some(plan) = self.plan_download(id, p) {
            return self.download_here(plan?);
        }
        match id {
            "file.open" => {
                let path = PathBuf::from(str_param(p, "path")?);
                let t = Instant::now();
                let (ds, stats) = mapache_io::read_file(&path)?;
                Ok(self.add_loaded(path, ds, stats, t.elapsed().as_millis() as u64))
            }
            "session.reset" => {
                let unsaved: Vec<&str> = self.layers.iter().filter(|l| l.is_dirty() && !l.ds.changes().is_empty()).map(|l| l.name.as_str()).collect();
                if !unsaved.is_empty() && !p.get("force").and_then(Value::as_bool).unwrap_or(false) {
                    return Err(format!("unsaved edits in {}; pass \"force\": true to discard them", unsaved.join(", ")));
                }
                self.layers.clear();
                self.active = None;
                self.references.clear();
                self.ref_selection = None;
                self.issues.clear();
                self.issues_for = None;
                self.conflicts.clear();
                self.conflicts_layer = None;
                self.clipboard = None;
                self.view.filters = Default::default();
                self.view.version += 1;
                // A script of this session starts here.
                self.journal.clear();
                self.emit(Event::LayersChanged);
                self.emit(Event::DataChanged);
                self.emit(Event::SelectionChanged);
                Ok(Value::Null)
            }
            "file.new" => {
                let name = p.get("name").and_then(Value::as_str).unwrap_or("New layer");
                let idx = self.add_layer(Layer::new(name, DataSet::new(), None));
                Ok(json!({ "layer": idx }))
            }
            "file.save" => {
                self.check(id).or_else(|e| if p.get("path").is_some() { Ok(()) } else { Err(e) })?;
                let l = self.layer_mut().ok_or("no layer")?;
                let path = match p.get("path").and_then(Value::as_str) {
                    Some(s) => PathBuf::from(s),
                    None => l.path.clone().ok_or("missing \"path\"")?,
                };
                // Only OSM XML is written; never overwrite a .pbf/.bz2 source.
                if !mapache_io::is_osm_xml(&path) {
                    return Err(format!("can only save OSM XML (.osm); choose a .osm path instead of {}", path.display()));
                }
                mapache_io::write_file(&l.ds, &path)?;
                l.name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                l.path = Some(path.clone());
                l.saved_at = Some(l.history.len_done());
                self.emit(Event::LayersChanged);
                self.emit(Event::Message(format!("Saved to {}", path.display())));
                Ok(json!({ "path": path }))
            }
            "reference.to_data" => {
                let (index, only) = match (p.get("index").and_then(Value::as_u64), self.ref_selection) {
                    (Some(i), _) => (i as usize, p.get("feature").and_then(Value::as_u64).map(|f| f as usize)),
                    (None, Some((l, f))) => (l, Some(f)),
                    (None, None) => return Err("Select a reference layer's line, or give its \"index\"".into()),
                };
                let layer = self.references.get(index).ok_or("no such reference layer")?;
                let features: Vec<mapache_io::vector::Feature> = match only {
                    Some(f) => vec![layer.data.features.get(f).ok_or("no such feature")?.clone()],
                    None => layer.data.features.clone(),
                };
                let tolerance = p.get("tolerance").and_then(Value::as_f64).unwrap_or(3.0).max(0.0);
                if self.layer().is_none() {
                    self.dispatch("file.new", &json!({}))?;
                }
                let l = self.layer_mut().ok_or("no layer")?;
                let mut cmd = Command::new("Convert to data");
                let (mut ways, mut points) = (0, 0);
                let mut select = Vec::new();
                for f in &features {
                    let name = f.properties.iter().find(|(k, _)| k.eq_ignore_ascii_case("name")).map(|(_, v)| v.clone()).filter(|v| !v.is_empty());
                    for g in &f.parts {
                        match g {
                            mapache_io::vector::Geometry::Point(at) => {
                                let n = cmd.add_node(&mut l.ds, *at);
                                if let Some(nm) = &name {
                                    let t = l.ds.make_tags([("name", nm.as_str())]);
                                    cmd.push(Edit::Tags { prim: Prim::Node(n), tags: t });
                                }
                                select.push(Prim::Node(n));
                                points += 1;
                            }
                            mapache_io::vector::Geometry::Line(pts) => {
                                if let Some(w) = new_way(&mut l.ds, &mut cmd, &simplify_line(pts, tolerance), false) {
                                    select.push(Prim::Way(w));
                                    ways += 1;
                                }
                            }
                            mapache_io::vector::Geometry::Polygon(rings) => {
                                for r in rings {
                                    if let Some(w) = new_way(&mut l.ds, &mut cmd, &simplify_line(r, tolerance), true) {
                                        select.push(Prim::Way(w));
                                        ways += 1;
                                    }
                                }
                            }
                        }
                    }
                }
                if ways + points == 0 {
                    return Err("Nothing to convert: no lines, areas or points".into());
                }
                cmd.name = format!("Convert to data: {ways} ways, {points} points");
                self.commit(cmd, Some(select));
                self.emit(Event::Message(format!("{ways} ways and {points} points from the reference layer: tag them before uploading")));
                Ok(json!({ "ways": ways, "points": points }))
            }
            // A GPS trace from the server: fetched here when not already
            // (the app fetches on a thread first: `prefetch`).
            "gpx.open" | "gpx.area" => {
                let p = match p.get("text").or(p.get("texts")) {
                    Some(_) => p.clone(),
                    None => self.gpx_fetch(id, p)()?,
                };
                let texts: Vec<&str> = match (p.get("text").and_then(Value::as_str), p.get("texts").and_then(Value::as_array)) {
                    (Some(t), _) => vec![t],
                    (None, Some(a)) => a.iter().filter_map(Value::as_str).collect(),
                    _ => return Err("no GPS trace to open".into()),
                };
                let mut data = mapache_io::vector::VectorLayer { features: Vec::new(), warnings: Vec::new() };
                for t in texts {
                    let page = mapache_io::vector::read_gpx(t)?;
                    data.features.extend(page.features);
                    data.warnings.extend(page.warnings);
                }
                if data.features.is_empty() {
                    return Err(if id == "gpx.area" { "no public GPS traces in this area".into() } else { "the trace has no points (the server may still be processing it)".into() });
                }
                let (file, name) = match id {
                    "gpx.open" => (format!("osm-trace-{}.gpx", u64_param(&p, "id")?), p.get("name").and_then(Value::as_str).map(str::to_string)),
                    _ => ("osm-traces.gpx".to_string(), Some(p.get("name").and_then(Value::as_str).unwrap_or("OSM GPS traces").to_string())),
                };
                Ok(self.add_reference_as(PathBuf::from(file), data, name, None))
            }
            "reference.open" => {
                let path = PathBuf::from(str_param(p, "path")?);
                let data = mapache_io::vector::read_vector(&path)?;
                let name = p.get("name").and_then(Value::as_str).map(str::to_string);
                let task = p.get("task_url").and_then(Value::as_str).and_then(|u| crate::tasking::TaskArea::from_url(u, p.get("site").and_then(Value::as_str)));
                Ok(self.add_reference_as(path, data, name, task))
            }
            "layer.rename" | "layer.set_visible" => {
                let i = match p.get("index").and_then(Value::as_u64) {
                    Some(i) => i as usize,
                    None => self.active.ok_or("no layer")?,
                };
                let l = self.layers.get_mut(i).ok_or("no such layer")?;
                if id == "layer.rename" {
                    let name = str_param(p, "name")?.trim();
                    if name.is_empty() {
                        return Err("the name cannot be empty".into());
                    }
                    l.name = name.to_string();
                } else {
                    l.visible = p.get("visible").and_then(Value::as_bool).unwrap_or(!l.visible);
                }
                self.emit(Event::LayersChanged);
                Ok(Value::Null)
            }
            "reference.rename" | "reference.set_visible" => {
                let i = u64_param(p, "index")? as usize;
                let r = self.references.get_mut(i).ok_or("no such reference layer")?;
                if id == "reference.rename" {
                    let name = str_param(p, "name")?.trim();
                    if name.is_empty() {
                        return Err("the name cannot be empty".into());
                    }
                    r.name = name.to_string();
                } else {
                    r.visible = p.get("visible").and_then(Value::as_bool).unwrap_or(!r.visible);
                }
                self.emit(Event::LayersChanged);
                Ok(Value::Null)
            }
            "reference.close" => {
                let i = u64_param(p, "index")? as usize;
                if i >= self.references.len() {
                    return Err("no such reference layer".into());
                }
                self.references.remove(i);
                self.ref_selection = None;
                self.emit(Event::LayersChanged);
                Ok(Value::Null)
            }
            "reference.select" => {
                let l = u64_param(p, "layer")? as usize;
                let f = u64_param(p, "feature")? as usize;
                let feature = self.references.get(l).and_then(|r| r.data.features.get(f)).ok_or("no such feature")?;
                let label = feature.label();
                self.ref_selection = Some((l, f));
                self.emit(Event::SelectionChanged);
                Ok(json!({ "label": label }))
            }
            "reference.clear" => {
                self.ref_selection = None;
                self.emit(Event::SelectionChanged);
                Ok(Value::Null)
            }
            "layer.activate" => {
                let i = u64_param(p, "index")? as usize;
                if i >= self.layers.len() {
                    return Err("no such layer".into());
                }
                self.active = Some(i);
                self.emit(Event::LayersChanged);
                self.emit(Event::DataChanged);
                self.emit(Event::SelectionChanged);
                Ok(Value::Null)
            }
            "layer.merge" => {
                let from = u64_param(p, "from")? as usize;
                let into = match p.get("into").and_then(Value::as_u64) {
                    Some(i) => i as usize,
                    None => self.active.ok_or("no layer")?,
                };
                if from >= self.layers.len() || into >= self.layers.len() {
                    return Err("no such layer".into());
                }
                if from == into {
                    return Err("a layer can't be merged into itself".into());
                }
                // Objects that exist on a server come from one place in a
                // layer: a server, or none known (a file that didn't say).
                // Mixed, the result would carry one server for all of
                // them and upload the others there (ADR 0004).
                let (a, b) = (&self.layers[into], &self.layers[from]);
                let origins: Vec<Option<&str>> = [a, b].iter().filter(|l| l.ds.has_server_objects()).map(|l| l.server()).collect();
                if let [x, y] = origins[..] {
                    match (x, y) {
                        (Some(x), Some(y)) if x != y => return Err(format!("the layers hold data from two servers ({} and {})", crate::server_label(x), crate::server_label(y))),
                        (Some(s), None) | (None, Some(s)) => return Err(format!("the layers hold data from {} and from a file that doesn't say its server", crate::server_label(s))),
                        _ => {}
                    }
                }
                // The result's server is where its existing objects came from.
                let origin = origins.first().map(|s| s.map(str::to_string));
                let other = self.layers.remove(from);
                let into = if from < into { into - 1 } else { into };
                let name = other.name.clone();
                let target = &mut self.layers[into];
                let st = target.ds.merge_layer(&other.ds);
                if let Some(server) = origin {
                    target.ds.server = server;
                }
                // What came in isn't in the history: the layer has changes
                // to save whatever the history says.
                target.mark_unsaved();
                self.active = Some(into);
                self.emit(Event::LayersChanged);
                self.emit(Event::DataChanged);
                self.emit(Event::SelectionChanged);
                let kept = if st.conflicts > 0 { format!(", {} edited in both (kept the target's)", st.conflicts) } else { String::new() };
                self.emit(Event::Message(format!("Merged {name}: {} added, {} updated{kept}", st.added, st.updated)));
                Ok(json!({ "added": st.added, "updated": st.updated, "conflicts": st.conflicts, "layer": into }))
            }
            "layer.close" => {
                let i = match p.get("index").and_then(Value::as_u64) {
                    Some(i) => i as usize,
                    None => self.active.ok_or("no layer")?,
                };
                if i >= self.layers.len() {
                    return Err("no such layer".into());
                }
                // An agent (`run_as`) never closes unsaved work, however
                // its batch got there.
                if self.acting.is_some() && self.layers[i].is_dirty() {
                    return Err("layer.close: that layer has unsaved edits, and only the user closes it".into());
                }
                let closed = self.layers.remove(i);
                if let Some(kept) = &mut self.batch_closed {
                    kept.push(closed);
                }
                // The active layer stays active (one place up if the layer
                // closed was before it); closing it activates its neighbour.
                self.active = match self.active {
                    _ if self.layers.is_empty() => None,
                    Some(a) if a > i => Some(a - 1),
                    Some(a) if a < i => Some(a),
                    _ => Some(i.min(self.layers.len() - 1)),
                };
                self.emit(Event::LayersChanged);
                self.emit(Event::DataChanged);
                self.emit(Event::SelectionChanged);
                Ok(Value::Null)
            }
            "edit.undo" | "edit.redo" | "edit.history_go" => {
                self.check(id)?;
                let l = self.layer_mut().ok_or("no layer")?;
                let name = match id {
                    "edit.undo" => l.history.undo(&mut l.ds).map(|n| format!("Undone: {n}")),
                    "edit.redo" => l.history.redo(&mut l.ds).map(|n| format!("Redone: {n}")),
                    _ => {
                        let n = u64_param(p, "done")? as usize;
                        l.history.go_to(&mut l.ds, n);
                        Some(format!("History at step {n}"))
                    }
                };
                Self::prune_selection(l);
                self.emit(Event::DataChanged);
                self.emit(Event::SelectionChanged);
                if let Some(n) = name {
                    self.emit(Event::Message(n));
                }
                Ok(Value::Null)
            }
            "selection.set" | "selection.add" | "selection.toggle" => {
                let ids = self.ids_param(p, false)?;
                let mut sel = if id == "selection.set" { Vec::new() } else { self.selection().to_vec() };
                for x in ids {
                    match sel.iter().position(|&s| s == x) {
                        Some(i) if id == "selection.toggle" => {
                            sel.remove(i);
                        }
                        Some(_) => {}
                        None => sel.push(x),
                    }
                }
                self.set_selection(sel);
                Ok(json!({ "count": self.selection().len() }))
            }
            "selection.clear" => {
                self.set_selection(Vec::new());
                Ok(Value::Null)
            }
            "tag.replace" | "tag.replace_preview" => {
                let r = crate::replace::Replace::from_params(p)?;
                let query = p.get("query").and_then(Value::as_str).filter(|q| !q.trim().is_empty()).map(Query::parse).transpose()?;
                let all = p.get("all").and_then(Value::as_bool).unwrap_or(false);
                let base: Vec<Prim> = if p.get("ids").is_some() || !all { self.ids_param(p, true)? } else {
                    let l = self.layer().ok_or("no layer")?;
                    let ds = &l.ds;
                    (0..ds.node_count()).map(|i| Prim::Node(mapache_core::NodeIdx(i as u32)))
                        .chain((0..ds.way_count()).map(|i| Prim::Way(mapache_core::WayIdx(i as u32))))
                        .chain((0..ds.relation_count()).map(|i| Prim::Relation(mapache_core::RelIdx(i as u32))))
                        .filter(|&x| ds.is_live(x) && !ds.tags(x).is_empty())
                        .collect()
                };
                let l = self.layer().ok_or("no layer")?;
                let prims: Vec<Prim> = match &query {
                    Some(q) => base.into_iter().filter(|&x| q.matches(&l.ds, x)).collect(),
                    None => base,
                };
                let plan = crate::replace::plan(&l.ds, &prims, &r);
                let summary = json!({
                    "objects": plan.objects.len(),
                    "tags": plan.changes.len(),
                    "changes": plan.changes.iter().take(500).collect::<Vec<_>>(),
                    "conflicts": plan.conflicts,
                });
                if id == "tag.replace_preview" || plan.objects.is_empty() {
                    return Ok(summary);
                }
                let name = crate::trn("Replace in tags of {n} object", "Replace in tags of {n} objects", plan.objects.len());
                let l = self.layer_mut().ok_or("no layer")?;
                let mut cmd = Command::new(name);
                for (prim, edits) in &plan.objects {
                    let new = l.ds.tags_with(*prim, edits.iter());
                    cmd.push(Edit::Tags { prim: *prim, tags: new });
                }
                self.commit(cmd, None);
                Ok(summary)
            }
            "preset.add_pack" => {
                let (text, hint) = match (p.get("path").and_then(Value::as_str), p.get("url").and_then(Value::as_str)) {
                    (Some(path), _) => (std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?, path.to_string()),
                    // Fetched already (`Editor::prefetch`).
                    (None, Some(url)) if p.get("text").is_some() => (str_param(p, "text")?.to_string(), url.to_string()),
                    (None, Some(url)) => {
                        let body = mapache_io::http::get_text(url, "download failed")?;
                        (body, url.to_string())
                    }
                    _ => return Err("missing \"path\" or \"url\"".into()),
                };
                let lang = if self.presets.lang.is_empty() { "en".to_string() } else { self.presets.lang.clone() };
                let (pack, skipped, ext) = crate::preset_packs::read(&text, &hint, &lang)?;
                if pack.id == "id-tagging-schema" {
                    return Err("that id belongs to the built-in presets".into());
                }
                crate::preset_packs::save(&pack.id, ext, &text)?;
                let out = json!({ "id": pack.id, "name": pack.name, "presets": pack.presets.len(), "skipped": skipped });
                self.presets.add_pack(pack);
                self.emit(Event::DataChanged);
                Ok(out)
            }
            "preset.packs" => Ok(Value::Array(
                self.presets.packs().map(|(pk, on)| json!({ "id": pk.id, "name": pk.name, "presets": pk.presets.len(), "enabled": on, "builtin": pk.id == "id-tagging-schema" })).collect(),
            )),
            "preset.set_pack_enabled" => {
                let id = str_param(p, "id")?.to_string();
                let on = bool_param(p, "enabled")?;
                if !self.presets.packs().any(|(pk, _)| pk.id == id) {
                    return Err(format!("no preset pack {id}"));
                }
                let mut off = crate::preset_packs::off();
                off.retain(|x| *x != id);
                if !on {
                    off.push(id.clone());
                }
                crate::preset_packs::set_off(&off)?;
                self.presets.set_enabled(&id, on);
                self.emit(Event::DataChanged);
                Ok(Value::Null)
            }
            "preset.remove_pack" => {
                let id = str_param(p, "id")?.to_string();
                if id == "id-tagging-schema" {
                    return Err("the built-in presets can be turned off, not removed".into());
                }
                if !self.presets.remove_pack(&id) {
                    return Err(format!("no preset pack {id}"));
                }
                crate::preset_packs::remove(&id);
                self.emit(Event::DataChanged);
                Ok(Value::Null)
            }
            "data.query" => {
                let q = Query::parse(str_param(p, "query")?)?;
                let l = self.layer().ok_or("no layer")?;
                let found = q.run(&l.ds);
                let limit = p.get("limit").and_then(Value::as_u64).map_or(usize::MAX, |n| n as usize);
                let ids: Vec<String> = l.ds.id_strings(found.iter().take(limit).copied());
                Ok(json!({ "count": found.len(), "ids": ids }))
            }
            "selection.polygon" => {
                let ring: Vec<LatLon> = p.get("polygon").and_then(Value::as_array).ok_or("missing \"polygon\": [[lat, lon], ...]")?.iter().map(latlon).collect::<Result<_, _>>()?;
                if ring.len() < 3 {
                    return Err("a polygon needs three points or more".into());
                }
                let l = self.layer().ok_or("no layer")?;
                let mut found = l.ds.in_polygon(&ring);
                if self.view.filters.is_active() {
                    found.retain(|&x| self.view.filters.pickable(&l.ds, x));
                }
                let mut sel = if p.get("add").and_then(Value::as_bool).unwrap_or(false) { l.selection.clone() } else { Vec::new() };
                for x in found {
                    if !sel.contains(&x) {
                        sel.push(x);
                    }
                }
                let n = sel.len();
                self.set_selection(sel);
                Ok(json!({ "count": n }))
            }
            "selection.query" => {
                let q = Query::parse(str_param(p, "query")?)?;
                let l = self.layer().ok_or("no layer")?;
                let found = q.run(&l.ds);
                let n = found.len();
                self.set_selection(found);
                self.emit(Event::Message(crate::trn("{n} object selected", "{n} objects selected", n)));
                Ok(json!({ "count": n }))
            }
            "edit.batch" => {
                let calls = p.get("calls").and_then(Value::as_array).ok_or("missing \"calls\" (a list of {action, params})")?.clone();
                let name = p.get("name").and_then(Value::as_str).unwrap_or("Batch").to_string();
                // Where each layer's history stood: after, its steps
                // since then become one (or are undone on an error).
                let marks: Vec<(u64, usize)> = self.layers.iter().map(|l| (l.uid, l.history.len_done())).collect();
                // The layers as they were (order, names, shown), and which
                // was active: a failed batch puts them back. Layers closed
                // meanwhile are kept aside until the batch ends.
                let before: Vec<(u64, String, bool)> = self.layers.iter().map(|l| (l.uid, l.name.clone(), l.visible)).collect();
                let active = self.active.and_then(|i| self.layers.get(i)).map(|l| l.uid);
                let ids = calls.iter().enumerate().map(|(i, c)| c.get("action").and_then(Value::as_str).ok_or_else(|| format!("call {i}: missing \"action\""))).collect::<Result<Vec<&str>, String>>()?;
                let outer = self.batch_closed.replace(Vec::new());
                let mut results = Vec::new();
                for (i, (c, id)) in calls.iter().zip(ids).enumerate() {
                    // Merging layers changes one outside its history: it
                    // couldn't be taken back.
                    let failed = if matches!(id, "edit.undo" | "edit.redo" | "session.reset" | "layer.merge") {
                        Err(format!("{id} can't run inside a batch"))
                    } else {
                        self.dispatch(id, c.get("params").unwrap_or(&Value::Null))
                    };
                    match failed {
                        Ok(v) => results.push(v),
                        Err(e) => {
                            // Layers back as they were: closed ones again,
                            // new ones gone, in their order.
                            let closed = std::mem::replace(&mut self.batch_closed, outer).unwrap_or_default();
                            let mut all: Vec<Layer> = std::mem::take(&mut self.layers).into_iter().chain(closed).collect();
                            all.retain(|l| before.iter().any(|b| b.0 == l.uid));
                            all.sort_by_key(|l| before.iter().position(|b| b.0 == l.uid));
                            for (l, (_, name, visible)) in all.iter_mut().zip(&before) {
                                l.name = name.clone();
                                l.visible = *visible;
                            }
                            self.layers = all;
                            self.active = active.and_then(|uid| self.layers.iter().position(|l| l.uid == uid));
                            for (uid, mark) in &marks {
                                if let Some(l) = self.layers.iter_mut().find(|l| l.uid == *uid) {
                                    if l.history.len_done() > *mark {
                                        l.history.go_to(&mut l.ds, *mark);
                                        l.history.discard_redo();
                                    }
                                }
                            }
                            self.emit(Event::LayersChanged);
                            self.emit(Event::DataChanged);
                            return Err(format!("call {i} ({id}): {e}; nothing of the batch was kept"));
                        }
                    }
                }
                // Done: the layers closed are gone (or, in a batch inside
                // another, kept aside for that one).
                let closed = std::mem::replace(&mut self.batch_closed, outer).unwrap_or_default();
                if let Some(kept) = &mut self.batch_closed {
                    kept.extend(closed);
                }
                for (uid, mark) in marks {
                    if let Some(l) = self.layers.iter_mut().find(|l| l.uid == uid) {
                        l.squash_history(mark, &name);
                    }
                }
                Ok(json!({ "results": results }))
            }
            "edit.set_tags_each" => {
                let changes = p.get("changes").and_then(Value::as_object).ok_or("missing \"changes\" ({id: {key: value|null}})")?;
                let mut each: Vec<(Prim, Vec<(String, Option<String>)>)> = Vec::new();
                for (id, tags) in changes {
                    let prim = self.resolve(id)?;
                    let tags = tags.as_object().ok_or_else(|| format!("{id}: tags must be an object"))?;
                    each.push((prim, tags.iter().map(|(k, v)| (k.clone(), v.as_str().map(str::to_string))).collect()));
                }
                let name = p.get("name").and_then(Value::as_str).map_or_else(|| crate::trn("Change tags of {n} object", "Change tags of {n} objects", each.len()), str::to_string);
                let l = self.layer_mut().ok_or("no layer")?;
                let mut cmd = Command::new(name);
                for (prim, tags) in &each {
                    let new = l.ds.tags_with(*prim, tags.iter());
                    cmd.push(Edit::Tags { prim: *prim, tags: new });
                }
                Ok(json!({ "changed": self.commit(cmd, None) }))
            }
            "edit.set_tags" => {
                let targets = self.ids_param(p, true)?;
                let tags = p.get("tags").and_then(Value::as_object).ok_or("missing \"tags\"")?;
                let changes: Vec<(String, Option<String>)> = tags
                    .iter()
                    .map(|(k, v)| (k.clone(), v.as_str().map(str::to_string)))
                    .collect();
                let l = self.layer_mut().ok_or("no layer")?;
                let mut cmd = Command::new(crate::trn("Change tags of {n} object", "Change tags of {n} objects", targets.len()));
                for &t in &targets {
                    let new = l.ds.tags_with(t, changes.iter());
                    cmd.push(Edit::Tags { prim: t, tags: new });
                }
                Ok(json!({ "changed": self.commit(cmd, None) }))
            }
            "reference.transfer_tag" => {
                let property = str_param(p, "property")?.to_string();
                let key = p.get("key").and_then(Value::as_str).unwrap_or(&property).to_string();
                let query = mapache_core::query::Query::parse(p.get("match").and_then(Value::as_str).unwrap_or("footway=sidewalk"))?;
                let meters = p.get("meters").and_then(Value::as_f64).unwrap_or(5.0).clamp(0.5, 100.0);
                let overwrite = p.get("overwrite").and_then(Value::as_bool).unwrap_or(false);
                let li = match p.get("layer").and_then(Value::as_u64) {
                    Some(i) => i as usize,
                    None => self.ref_selection.map(|x| x.0).unwrap_or(0),
                };
                let refl = self.references.get(li).ok_or("no such reference layer")?;
                // The points with that property.
                let points: Vec<(LatLon, String)> = refl
                    .data
                    .features
                    .iter()
                    .filter_map(|f| f.properties.iter().find(|(k, _)| *k == property).map(|(_, v)| (f, v.trim().to_string())))
                    .filter(|(_, v)| !v.is_empty())
                    .flat_map(|(f, v)| f.parts.iter().filter_map(move |g| if let mapache_io::vector::Geometry::Point(p) = g { Some((*p, v.clone())) } else { None }))
                    .collect();
                if points.is_empty() {
                    return Err(format!("no points with \"{property}\" in that layer"));
                }
                let l = self.layer().ok_or("no layer")?;
                let ds = &l.ds;
                let near = |a: LatLon, b: LatLon, p: LatLon| mapache_core::geodesy::segment_distance(p, a, b);
                let mut changes: Vec<(Prim, String)> = Vec::new();
                for w in ds.way_indices() {
                    let wp = Prim::Way(w);
                    if !ds.is_live(wp) || !query.matches(ds, wp) || (!overwrite && ds.tag(wp, &key).is_some()) {
                        continue;
                    }
                    let Some(bb) = ds.way_bbox(w) else { continue };
                    // `meters` around, a little more for safety.
                    let bb = mapache_core::geodesy::grown(&bb, meters * 1.1);
                    let pts: Vec<LatLon> = ds.way(w).nodes.iter().map(|&n| ds.coord(n)).collect();
                    let mut votes: std::collections::BTreeMap<&str, usize> = Default::default();
                    for (at, v) in &points {
                        if !bb.contains(*at) {
                            continue;
                        }
                        if pts.windows(2).any(|s| near(s[0], s[1], *at) <= meters) {
                            *votes.entry(v.as_str()).or_default() += 1;
                        }
                    }
                    if let Some((v, _)) = votes.into_iter().max_by_key(|x| x.1) {
                        if ds.tag(wp, &key) != Some(v) {
                            changes.push((wp, v.to_string()));
                        }
                    }
                }
                let n = changes.len();
                let l = self.layer_mut().ok_or("no layer")?;
                let mut cmd = Command::new(crate::trnf("Copy {key} to {n} way from a reference layer", "Copy {key} to {n} ways from a reference layer", n, &[("key", &key)]));
                for (wp, v) in changes {
                    let tags = l.ds.tags_with(wp, &[(key.as_str(), Some(v.as_str()))]);
                    cmd.push(Edit::Tags { prim: wp, tags });
                }
                Ok(json!({ "changed": n, "applied": self.commit(cmd, None) }))
            }
            "edit.set_coords" => {
                let coords = p.get("coords").and_then(Value::as_object).ok_or("missing \"coords\"")?;
                let mut cmd = Command::new(crate::trn("Move {n} node", "Move {n} nodes", coords.len()));
                for (k, v) in coords {
                    let Prim::Node(n) = self.resolve(k)? else { return Err(format!("{k} is not a node")) };
                    cmd.push(Edit::Coord { node: n, coord: latlon(v)? });
                }
                Ok(json!({ "changed": self.commit(cmd, None) }))
            }
            "edit.connect_node" => {
                let Prim::Node(n) = self.resolve(str_param(p, "node")?)? else { return Err("\"node\" is not a node".into()) };
                match self.resolve(str_param(p, "to")?)? {
                    // Onto a node: merge, keeping the target's position.
                    Prim::Node(t) => {
                        if t == n {
                            return Err("a node can't connect to itself".into());
                        }
                        let ti = self.tools.iter().position(|x| x.info().id == "merge_nodes").ok_or("no merge tool")?;
                        let l = self.active.ok_or("no layer")?;
                        let out = self.tools[ti].run(&mut self.layers[l].ds, &[Prim::Node(n), Prim::Node(t)], &Value::Null)?;
                        let mut cmd = out.command;
                        cmd.name = "Connect node".into();
                        Ok(json!({ "changed": self.commit(cmd, out.select) }))
                    }
                    // Onto a way: move there and become a vertex of it.
                    Prim::Way(w) => {
                        let between = p.get("between").and_then(Value::as_array).filter(|a| a.len() == 2).ok_or("missing \"between\": [a, b]")?;
                        let ends: Vec<NodeIdx> = between
                            .iter()
                            .map(|v| match self.resolve(v.as_str().unwrap_or_default()) {
                                Ok(Prim::Node(x)) => Ok(x),
                                _ => Err("\"between\" must be two node ids".to_string()),
                            })
                            .collect::<Result<_, _>>()?;
                        let ll = mapache_tools::lat_lon_params(p)?;
                        let l = self.layer_mut().ok_or("no layer")?;
                        let mut nodes = l.ds.way(w).nodes.clone();
                        if nodes.contains(&n) {
                            return Err("the node is already on that way".into());
                        }
                        if !mapache_tools::insert_between(&mut nodes, ends[0], ends[1], n) {
                            return Err("those nodes are not a segment of the way".into());
                        }
                        let mut cmd = Command::new("Connect node");
                        cmd.push(Edit::Coord { node: n, coord: ll });
                        cmd.push(Edit::WayNodes { way: w, nodes });
                        Ok(json!({ "changed": self.commit(cmd, Some(vec![Prim::Node(n)])) }))
                    }
                    _ => Err("\"to\" must be a node or a way".into()),
                }
            }
            "draw.node" => {
                let ll = mapache_tools::lat_lon_params(p)?;
                let l = self.layer_mut().ok_or("no layer")?;
                let mut cmd = Command::new("Add point");
                let n = cmd.add_node(&mut l.ds, ll);
                if let Some(t) = tags_param(&mut l.ds, p) {
                    cmd.push(Edit::Tags { prim: Prim::Node(n), tags: t });
                }
                let id = l.ds.osm_id(Prim::Node(n)).to_string();
                self.commit(cmd, Some(vec![Prim::Node(n)]));
                Ok(json!({ "id": id }))
            }
            "draw.rectangle" => {
                let pt = |k: &str| -> Result<mapache_core::EastNorth, String> {
                    Ok(mapache_tools::latlon_param(p, k)?.ok_or(format!("\"{k}\" must be [lat, lon]"))?.project())
                };
                // A flat or empty rectangle is refused before touching anything.
                {
                    // Where a corner is: its node's, when one is given.
                    let at = |k: &str, node: &str| -> Result<mapache_core::EastNorth, String> {
                        let found = p.get(node).and_then(Value::as_str).and_then(|id| id.parse().ok()).and_then(|id| self.layer().and_then(|l| l.ds.find_live(id).map(|q| (l, q))));
                        match found {
                            Some((l, Prim::Node(n))) => Ok(l.ds.coord(n).project()),
                            _ => pt(k),
                        }
                    };
                    across(at("a", "a_node")?, at("b", "b_node")?, pt("c")?)?;
                }
                // Corners on a neighbour's wall: a node put into it there
                // first (one undo step with the rectangle).
                let mark = self.layer().map(|l| l.history.len_done()).ok_or("no layer")?;
                let mut p = p.clone();
                let mut walls: Vec<(&str, &str, Value)> = ["a", "b"].iter().filter_map(|&k| p.get(format!("{k}_on")).cloned().map(|on| (k, if k == "a" { "a_node" } else { "b_node" }, on))).collect();
                // Later positions first, so earlier ones stay where they are.
                walls.sort_by_key(|(_, _, on)| std::cmp::Reverse(on.get("index").and_then(Value::as_u64).unwrap_or(0)));
                let mut put = 0;
                for (k, key, on) in walls {
                    let at = p.get(k).cloned().ok_or(format!("missing \"{k}\""))?;
                    let r = self.dispatch("edit.insert_node", &json!({ "way": on["way"], "index": on["index"], "lat": at[0], "lon": at[1] }))?;
                    p[key] = r["id"].clone();
                    put += 1;
                }
                let p = &p;
                // Existing corners (shared with a neighbour) win over coordinates.
                let node = |k: &str| -> Result<Option<(String, mapache_core::EastNorth)>, String> {
                    let Some(id) = p.get(k).and_then(Value::as_str) else { return Ok(None) };
                    let l = self.layer().ok_or("no layer")?;
                    let n = l.ds.find_live(id.parse().map_err(|_| format!("bad node id {id}"))?).ok_or(format!("no node {id}"))?;
                    let Prim::Node(n) = n else { return Err(format!("{id} is not a node")) };
                    Ok(Some((id.to_string(), l.ds.coord(n).project())))
                };
                let (na, nb) = (node("a_node")?, node("b_node")?);
                let a = na.as_ref().map_or_else(|| pt("a"), |x| Ok(x.1))?;
                let b = nb.as_ref().map_or_else(|| pt("b"), |x| Ok(x.1))?;
                let c = pt("c")?;
                let ([nx, ny], w) = across(a, b, c)?;
                let corners = [a, b, mapache_core::EastNorth::new(b.x + nx * w, b.y + ny * w), mapache_core::EastNorth::new(a.x + nx * w, a.y + ny * w)];
                let nodes: Vec<Value> = corners
                    .iter()
                    .enumerate()
                    .map(|(i, &e)| match (i, &na, &nb) {
                        (0, Some((id, _)), _) | (1, _, Some((id, _))) => json!(id),
                        _ => {
                            let ll = mapache_core::LatLon::from_en(e);
                            json!([ll.lat(), ll.lon()])
                        }
                    })
                    .collect();
                let tags = p.get("tags").cloned().unwrap_or_else(|| json!({ "building": "yes" }));
                let r = self.dispatch("draw.way", &json!({ "nodes": nodes, "closed": true, "tags": tags }))?;
                if put > 0 {
                    if let Some(l) = self.layer_mut() {
                        l.squash_history(mark, "Draw rectangle");
                    }
                }
                Ok(r)
            }
            "data.copy" => {
                let l = self.layer().ok_or("no data open")?;
                if l.selection.is_empty() {
                    return Err("nothing selected".into());
                }
                let clip = crate::clipboard::Clip::from_selection(&l.ds, &l.selection);
                let r = json!({ "nodes": clip.nodes.len(), "ways": clip.ways.len(), "relations": clip.relations.len() });
                self.emit(Event::Message(format!("Copied {} objects", clip.len())));
                self.clipboard = Some(clip);
                Ok(r)
            }
            "edit.paste" => {
                let clip = self.clipboard.clone().filter(|c| !c.is_empty()).ok_or("nothing copied")?;
                let at = match p.get("at") {
                    Some(v) if !v.is_null() => Some(latlon(v)?),
                    _ => None,
                };
                let l = self.layer_mut().ok_or("Open or create a layer first")?;
                let (cmd, select) = clip.paste(&mut l.ds, at);
                let ids: Vec<String> = l.ds.id_strings(select.iter().copied());
                self.commit(cmd, Some(select));
                Ok(json!({ "pasted": clip.len(), "ids": ids }))
            }
            "data.copy_tags" => {
                let l = self.layer().ok_or("no layer")?;
                let sel = &l.selection;
                let first = sel.first().ok_or("nothing selected")?;
                let lines: Vec<String> = l
                    .ds
                    .tag_pairs(*first)
                    .filter(|(k, v)| sel.iter().all(|&q| l.ds.tag(q, k) == Some(v)))
                    .map(|(k, v)| format!("{k}={v}"))
                    .collect();
                Ok(json!({ "text": lines.join("\n"), "count": lines.len() }))
            }
            "edit.paste_tags" => {
                let text = str_param(p, "text")?;
                let mut tags = serde_json::Map::new();
                for line in text.lines() {
                    let line = line.trim();
                    if line.is_empty() || line.starts_with('#') {
                        continue;
                    }
                    let (k, v) = line.split_once('=').ok_or(format!("not a tag: \"{line}\" (use key=value)"))?;
                    if k.trim().is_empty() {
                        return Err(format!("empty key in \"{line}\""));
                    }
                    tags.insert(k.trim().to_string(), json!(v.trim()));
                }
                if tags.is_empty() {
                    return Err("no tags in the text".into());
                }
                let mut q = json!({ "tags": tags });
                if let Some(ids) = p.get("ids") {
                    q["ids"] = ids.clone();
                }
                self.dispatch("edit.set_tags", &q)
            }
            "draw.way" => {
                let specs = p.get("nodes").and_then(Value::as_array).ok_or("missing \"nodes\"")?.clone();
                let closed = p.get("closed").and_then(Value::as_bool).unwrap_or(false);
                let mut cmd = Command::new("Draw way");
                let mut nodes = self.node_specs(&specs, &mut cmd)?;
                // A node twice in a row is a zero-length segment.
                nodes.dedup();
                if closed && nodes.len() > 2 && nodes.first() != nodes.last() {
                    nodes.push(nodes[0]);
                }
                if nodes.len() < 2 {
                    return Err("a way needs at least 2 nodes".into());
                }
                let l = self.layer_mut().ok_or("no layer")?;
                let w = cmd.add_way(&mut l.ds, nodes);
                if let Some(t) = tags_param(&mut l.ds, p) {
                    cmd.push(Edit::Tags { prim: Prim::Way(w), tags: t });
                }
                let id = l.ds.osm_id(Prim::Way(w)).to_string();
                self.commit(cmd, Some(vec![Prim::Way(w)]));
                Ok(json!({ "id": id }))
            }
            "edit.insert_node" => {
                let Prim::Way(w) = self.resolve(str_param(p, "way")?)? else { return Err("\"way\" is not a way".into()) };
                let index = u64_param(p, "index")? as usize;
                let mut cmd = Command::new("Insert node into way");
                let spec = match p.get("node") {
                    Some(id) => id.clone(),
                    None => { let ll = mapache_tools::lat_lon_params(p)?; json!([ll.lat(), ll.lon()]) }
                };
                let n = self.node_specs(&[spec], &mut cmd)?[0];
                let l = self.layer_mut().ok_or("no layer")?;
                let mut nodes = l.ds.way(w).nodes.clone();
                if index > nodes.len() {
                    return Err("\"index\" is out of range for the way".into());
                }
                nodes.insert(index, n);
                cmd.push(Edit::WayNodes { way: w, nodes });
                let id = l.ds.osm_id(Prim::Node(n)).to_string();
                self.commit(cmd, Some(vec![Prim::Node(n)]));
                Ok(json!({ "id": id }))
            }
            "edit.extend_way" => {
                let Prim::Way(w) = self.resolve(str_param(p, "way")?)? else { return Err("\"way\" is not a way".into()) };
                let specs = p.get("nodes").and_then(Value::as_array).ok_or("missing \"nodes\"")?.clone();
                let at_start = p.get("at_start").and_then(Value::as_bool).unwrap_or(false);
                let mut cmd = Command::new("Extend way");
                let mut extra = self.node_specs(&specs, &mut cmd)?;
                let l = self.layer_mut().ok_or("no layer")?;
                let mut nodes = l.ds.way(w).nodes.clone();
                if at_start {
                    extra.reverse();
                    extra.extend(nodes);
                    nodes = extra;
                } else {
                    nodes.extend(extra);
                }
                // A node twice in a row (or the way's end given again) is a
                // zero-length segment.
                nodes.dedup();
                cmd.push(Edit::WayNodes { way: w, nodes });
                Ok(json!({ "changed": self.commit(cmd, Some(vec![Prim::Way(w)])) }))
            }
            "preset.search" => {
                let q = str_param(p, "query")?;
                let geometry = match p.get("geometry").and_then(Value::as_str) {
                    None => None,
                    Some(g) => Some(serde_json::from_value::<mapache_presets::Geometry>(json!(g)).map_err(|_| format!("unknown geometry \"{g}\" (point, vertex, line, area, relation)"))?),
                };
                let limit = p.get("limit").and_then(Value::as_u64).unwrap_or(20) as usize;
                let found: Vec<Value> = self.presets.search(q, geometry).into_iter().take(limit).map(|r| {
                    let pr = self.presets.get(r);
                    json!({ "id": pr.id, "name": pr.name, "tags": pr.tags, "geometry": pr.geometry })
                }).collect();
                Ok(json!(found))
            }
            "preset.get" => {
                let id = str_param(p, "id")?;
                let r = self.presets.find(id).ok_or_else(|| format!("unknown preset: {id}"))?;
                let pr = self.presets.get(r);
                let pack = self.presets.pack_of(r);
                let field = |fid: &String| pack.fields.get(fid).map(|f| json!({ "id": fid, "key": f.key, "keys": f.keys, "label": f.label, "type": f.kind, "options": f.options }));
                Ok(json!({
                    "id": pr.id, "name": pr.name, "terms": pr.terms, "geometry": pr.geometry,
                    "tags": pr.tags, "add_tags": pr.add_tags,
                    "fields": pr.fields.iter().filter_map(field).collect::<Vec<_>>(),
                    "more_fields": pr.more_fields.iter().filter_map(field).collect::<Vec<_>>(),
                }))
            }
            "preset.apply" => {
                let targets = self.ids_param(p, true)?;
                let pid = str_param(p, "preset")?;
                let new = self.presets.find(pid).ok_or_else(|| format!("unknown preset: {pid}"))?;
                let name = self.presets.get(new).name.clone();
                let mut cmd = Command::new(format!("Apply preset \"{name}\""));
                for &t in &targets {
                    let l = self.layer().ok_or("no layer")?;
                    let old = self.presets.match_prim(&l.ds, t);
                    let changes = self.presets.apply_changes(old, new);
                    let l = self.layer_mut().ok_or("no layer")?;
                    let tags = l.ds.tags_with(t, changes.iter());
                    cmd.push(Edit::Tags { prim: t, tags });
                }
                Ok(json!({ "changed": self.commit(cmd, None) }))
            }
            "data.get" => {
                let targets = self.ids_param(p, true)?;
                let l = self.layer().ok_or("no layer")?;
                Ok(Value::Array(targets.iter().map(|&t| prim_json(&l.ds, t)).collect()))
            }
            "data.changes" => {
                let l = self.layer().ok_or("no layer")?;
                let c = l.ds.changes();
                let count = |v: &[Prim]| {
                    let (mut n, mut w, mut r) = (0, 0, 0);
                    for p in v {
                        match p {
                            Prim::Node(_) => n += 1,
                            Prim::Way(_) => w += 1,
                            Prim::Relation(_) => r += 1,
                        }
                    }
                    json!({ "nodes": n, "ways": w, "relations": r })
                };
                Ok(json!({ "created": count(&c.created), "modified": count(&c.modified), "deleted": count(&c.deleted), "total": c.len() }))
            }
            "data.export_geojson" => {
                let path = PathBuf::from(str_param(p, "path")?);
                let targets = self.ids_param(p, true)?;
                let l = self.layer().ok_or("no layer")?;
                let is_area = |ds: &mapache_core::DataSet, w: mapache_core::WayIdx| mapache_presets::geometry_of(ds, Prim::Way(w)) == mapache_presets::Geometry::Area;
                let fc = mapache_io::geojson::features(&l.ds, &targets, &is_area);
                let n = fc["features"].as_array().map_or(0, Vec::len);
                if n == 0 {
                    return Err("nothing to export".into());
                }
                let text = serde_json::to_string_pretty(&fc).map_err(|e| e.to_string())?;
                mapache_io::atomic::write_bytes(&path, mapache_io::atomic::Keep::Durable, text.as_bytes())?;
                self.emit(Event::Message(format!("Exported {} objects to {}", n, path.display())));
                Ok(json!({ "path": path, "features": n }))
            }
            "file.export_changes" => {
                let path = PathBuf::from(str_param(p, "path")?);
                let l = self.layer().ok_or("no layer")?;
                let c = l.ds.changes();
                if c.is_empty() {
                    return Err("there are no changes to export".into());
                }
                mapache_io::atomic::write_bytes(&path, mapache_io::atomic::Keep::Durable, mapache_io::osmchange::to_string(&l.ds, &c, 0).as_bytes())?;
                self.emit(Event::Message(format!("{} changes exported to {}", c.len(), path.display())));
                Ok(json!({ "path": path, "changes": c.len() }))
            }
            "relation.add_member" | "relation.remove_member" | "relation.set_role" | "relation.move_member" | "relation.move_members" | "relation.remove_members" => {
                let Prim::Relation(r) = self.resolve(str_param(p, "relation")?)? else {
                    return Err("\"relation\" must be a relation id like r123".into());
                };
                let idx = |k: &str| p.get(k).and_then(Value::as_u64).map(|v| v as usize);
                let targets = if id == "relation.add_member" { self.ids_param(p, true)? } else { Vec::new() };
                let indices: Vec<usize> = p.get("indices").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_u64).map(|v| v as usize).collect()).unwrap_or_default();
                let l = self.layer_mut().ok_or("no layer")?;
                let mut members = l.ds.relation(r).members.clone();
                let n = members.len();
                let name = match id {
                    "relation.add_member" => {
                        if targets.contains(&Prim::Relation(r)) {
                            return Err("a relation can't be its own member".into());
                        }
                        let role = l.ds.intern(p.get("role").and_then(Value::as_str).unwrap_or(""));
                        let at = idx("index").unwrap_or(n).min(n);
                        for (k, &prim) in targets.iter().enumerate() {
                            members.insert(at + k, mapache_core::Member { prim, role });
                        }
                        crate::trn("Add {n} member", "Add {n} members", targets.len())
                    }
                    "relation.remove_member" => {
                        let i = idx("index").filter(|&i| i < n).ok_or("no member at that position")?;
                        members.remove(i);
                        "Remove member".into()
                    }
                    "relation.set_role" => {
                        let i = idx("index").filter(|&i| i < n).ok_or("no member at that position")?;
                        members[i].role = l.ds.intern(str_param(p, "role")?.trim());
                        "Change role".into()
                    }
                    "relation.move_members" | "relation.remove_members" => {
                        if indices.is_empty() || indices.iter().any(|&i| i >= n) {
                            return Err("\"indices\" must be member positions".into());
                        }
                        let mut set = indices.clone();
                        set.sort_unstable();
                        set.dedup();
                        let taken: Vec<mapache_core::Member> = set.iter().map(|&i| members[i]).collect();
                        let mut rest: Vec<mapache_core::Member> = members.iter().enumerate().filter(|(i, _)| set.binary_search(i).is_err()).map(|(_, m)| *m).collect();
                        if id == "relation.move_members" {
                            let to = idx("to").ok_or("missing \"to\"")?.min(rest.len());
                            rest.splice(to..to, taken);
                            members = rest;
                            format!("Move {} members", set.len())
                        } else {
                            members = rest;
                            format!("Remove {} members", set.len())
                        }
                    }
                    _ => {
                        let from = idx("from").filter(|&i| i < n).ok_or("no member at \"from\"")?;
                        let to = idx("to").ok_or("missing \"to\"")?.min(n - 1);
                        let m = members.remove(from);
                        members.insert(to, m);
                        "Move member".into()
                    }
                };
                let mut cmd = mapache_core::Command::new(name);
                cmd.push(mapache_core::Edit::Members { rel: r, members });
                let changed = self.commit(cmd, None);
                Ok(json!({ "changed": changed }))
            }
            "validator.catalog" => {
                let on = mapache_validator::is_enabled;
                if let Some(name) = p.get("set").and_then(Value::as_str) {
                    let set = mapache_validator::rule_sets().into_iter().find(|s| s.name == name).ok_or("no such rule file")?;
                    return Ok(Value::Array(
                        set.rules()
                            .into_iter()
                            .map(|r| {
                                let id = format!("rule:{name}:{}", r.id);
                                json!({ "id": id, "enabled": on(&id), "selector": r.selector, "message": r.message, "group": r.group, "severity": r.severity })
                            })
                            .collect(),
                    ));
                }
                let checks = |list: Vec<(&str, &str)>| list.into_iter().map(|(c, t)| json!({ "id": c, "title": t, "enabled": on(c) })).collect::<Vec<_>>();
                Ok(json!({
                    "builtin": checks(mapache_validator::BUILTIN.to_vec()),
                    "modules": checks(mapache_validator::module_catalog()),
                    "sets": mapache_validator::rule_sets().iter().map(|s| json!({ "id": format!("set:{}", s.name), "name": s.name, "rules": s.len(), "skipped": s.skipped, "enabled": on(&format!("set:{}", s.name)) })).collect::<Vec<_>>(),
                }))
            }
            "validator.set_enabled" => {
                let id = str_param(p, "id")?.to_string();
                let enabled = bool_param(p, "enabled")?;
                mapache_validator::set_enabled(&id, enabled);
                self.issues_for = None;
                Ok(json!({ "id": id, "enabled": enabled }))
            }
            "validator.test_rule" => {
                let src = match (p.get("mapcss").and_then(Value::as_str), p.get("rule")) {
                    (Some(m), _) => m.to_string(),
                    (None, Some(r)) => serde_json::from_value::<crate::config::MyRule>(r.clone()).map_err(|e| format!("bad rule: {e}"))?.to_mapcss()?,
                    _ => return Err("give \"rule\" or \"mapcss\"".into()),
                };
                let set = mapache_validator::mapcss::RuleSet::parse("test", &src);
                if set.is_empty() {
                    return Err(format!("no usable rule ({} not supported)", set.skipped));
                }
                let l = self.layer().ok_or("no layer")?;
                let ds = &l.ds;
                use rayon::prelude::*;
                let all: Vec<Prim> = ds.prims().filter(|&q| ds.is_live(q) && !ds.tags(q).is_empty()).collect();
                let hits: Vec<Prim> = all.par_iter().copied().filter(|&q| !set.check(ds, q).is_empty()).collect();
                Ok(json!({ "count": hits.len(), "ids": ds.id_strings(hits.iter().take(1000).copied()), "mapcss": src }))
            }
            "validator.rules" => Ok(Value::Array(
                mapache_validator::rule_sets().iter().map(|s| json!({ "name": s.name, "rules": s.len(), "skipped": s.skipped })).collect(),
            )),
            "validator.load_rules" => {
                let src = PathBuf::from(str_param(p, "path")?);
                let text = std::fs::read_to_string(&src).map_err(|e| format!("{}: {e}", src.display()))?;
                let parsed = mapache_validator::mapcss::RuleSet::parse("check", &text);
                if parsed.is_empty() {
                    return Err(format!("no usable rules in {} ({} skipped)", src.display(), parsed.skipped));
                }
                let d = crate::config::rules_dir().ok_or("no config folder")?;
                std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
                std::fs::copy(&src, d.join(src.file_name().ok_or("bad path")?)).map_err(|e| e.to_string())?;
                let (files, rules, skipped) = crate::config::load_rule_files();
                self.issues_for = None;
                Ok(json!({ "files": files, "rules": rules, "skipped": skipped }))
            }
            "validator.get_josm_rules" => {
                let n = crate::config::download_josm_rules()?;
                let (files, rules, skipped) = crate::config::load_rule_files();
                self.issues_for = None;
                Ok(json!({ "downloaded": n, "files": files, "rules": rules, "skipped": skipped }))
            }
            "module.list" => Ok(Value::Array(self.modules().map(|(i, on)| json!({ "id": i.id, "name": i.name, "description": i.description, "enabled": on })).collect())),
            "module.set" => {
                let id = str_param(p, "id")?.to_string();
                let on = bool_param(p, "enabled")?;
                self.set_module_enabled(&id, on)?;
                Ok(json!({ "id": id, "enabled": on }))
            }
            "data.inspect" => {
                let l = self.layer().ok_or("no layer")?;
                let ds = &l.ds;
                Ok(Value::Array(
                    self.inspectors()
                        .into_iter()
                        .map(|i| {
                            let mut v = serde_json::to_value(&i).unwrap_or(Value::Null);
                            let ids = |prims: &[Prim]| json!(ds.id_strings(prims.iter().copied()));
                            if let Some(rows) = v["rows"].as_array_mut() {
                                for (r, row) in rows.iter_mut().zip(&i.rows) {
                                    r["ids"] = ids(&row.prims);
                                }
                            }
                            if let Some(lists) = v["lists"].as_array_mut() {
                                for (lv, list) in lists.iter_mut().zip(&i.lists) {
                                    if let Some(items) = lv["items"].as_array_mut() {
                                        for (iv, item) in items.iter_mut().zip(&list.items) {
                                            iv["ids"] = ids(&item.prims);
                                        }
                                    }
                                }
                            }
                            v
                        })
                        .collect(),
                ))
            }
            "map.style" => {
                let style = str_param(p, "style")?.trim().to_string();
                if !matches!(style.as_str(), "dark" | "light" | "wireframe") && !std::path::Path::new(&style).is_file() {
                    return Err(format!("no such style: {style} (use dark, light or a .mapcss file)"));
                }
                self.view.style = style.clone();
                self.view.version += 1;
                Ok(json!({ "style": style }))
            }
            "filter.add" => {
                use mapache_core::filter::{Filter, FilterMode};
                let q = str_param(p, "query")?;
                let mode = match p.get("mode").and_then(Value::as_str) {
                    None => FilterMode::Hide,
                    Some(m) => FilterMode::parse(m).ok_or("mode is \"hide\" or \"dim\"")?,
                };
                let invert = p.get("invert").and_then(Value::as_bool).unwrap_or(false);
                let f = Filter::new(q, mode, invert)?;
                // The same filter again: that one, on (not a second copy).
                let i = match self.view.filters.filters.iter().position(|x| x.text == f.text && x.mode == f.mode && x.invert == f.invert) {
                    Some(i) => {
                        self.view.filters.filters[i].enabled = true;
                        i
                    }
                    None => {
                        self.view.filters.filters.push(f);
                        self.view.filters.filters.len() - 1
                    }
                };
                self.view.version += 1;
                self.drop_filtered_selection();
                Ok(json!({ "index": i }))
            }
            "filter.set" => {
                use mapache_core::filter::FilterMode;
                let i = u64_param(p, "index")? as usize;
                let f = self.view.filters.filters.get_mut(i).ok_or("no such filter")?;
                f.enabled = p.get("enabled").and_then(Value::as_bool).unwrap_or(!f.enabled);
                if let Some(m) = p.get("mode").and_then(Value::as_str) {
                    f.mode = FilterMode::parse(m).ok_or("mode is \"hide\" or \"dim\"")?;
                }
                if let Some(inv) = p.get("invert").and_then(Value::as_bool) {
                    f.invert = inv;
                }
                let enabled = f.enabled;
                self.view.version += 1;
                self.drop_filtered_selection();
                Ok(json!({ "enabled": enabled }))
            }
            "filter.remove" => {
                let i = u64_param(p, "index")? as usize;
                if i >= self.view.filters.filters.len() {
                    return Err("no such filter".into());
                }
                self.view.filters.filters.remove(i);
                self.view.version += 1;
                Ok(Value::Null)
            }
            "tag.wiki_card" => {
                let key = str_param(p, "key")?;
                let value = p.get("value").and_then(Value::as_str).filter(|v| !v.is_empty());
                let lang = p.get("lang").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| self.presets.lang.to_string());
                let pack = crate::config::load_wiki_pack().ok_or("the OSM wiki isn't downloaded for offline use (tag.wiki_offline)")?;
                let w = pack.lookup(key, value, &lang).ok_or_else(|| format!("the wiki has no page for {key}{}", value.map(|v| format!("={v}")).unwrap_or_default()))?;
                serde_json::to_value(&w).map_err(|e| e.to_string())
            }
            "filter.only" => {
                // Ids (or one "id"): show only them; none: everything.
                let mut texts: Vec<String> = p.get("ids").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
                if let Some(s) = p.get("id").and_then(Value::as_str) {
                    texts.push(s.to_string());
                }
                let mut ids = Vec::new();
                for s in &texts {
                    let prim = self.resolve(s)?;
                    ids.push(self.layer().ok_or("no layer")?.ds.osm_id(prim));
                }
                self.view.filters.only = ids.clone();
                self.view.version += 1;
                self.drop_filtered_selection();
                Ok(json!({ "only": ids.iter().map(|i| i.to_string()).collect::<Vec<_>>() }))
            }
            "filter.levels" => {
                if let Some(h) = p.get("hidden").and_then(Value::as_array) {
                    let mut levels: Vec<i32> = h.iter().filter_map(|v| v.as_i64()).map(|v| v as i32).collect();
                    levels.sort_unstable();
                    levels.dedup();
                    self.view.filters.hidden_levels = levels;
                    self.view.version += 1;
                    self.drop_filtered_selection();
                }
                let present: std::collections::BTreeSet<i32> = match self.layer() {
                    Some(l) => l.ds.way_indices().map(|w| mapache_core::filter::level(&l.ds, Prim::Way(w))).collect(),
                    None => Default::default(),
                };
                Ok(json!({ "hidden": self.view.filters.hidden_levels, "present": present.into_iter().collect::<Vec<_>>() }))
            }
            "filter.clear" => {
                self.view.filters.filters.clear();
                self.view.filters.only.clear();
                self.view.filters.hidden_levels.clear();
                self.view.version += 1;
                Ok(Value::Null)
            }
            "filter.list" => Ok(Value::Array(
                self.view
                    .filters
                    .filters
                    .iter()
                    .map(|f| json!({ "query": f.text, "mode": f.mode.name(), "invert": f.invert, "enabled": f.enabled }))
                    .collect(),
            )),
            "osm.conflicts" => {
                let (api, objs) = self.conflict_query().ok_or("no layer")?;
                let fetched = mapache_io::conflicts::fetch(&api, &objs)?;
                let (merged, open) = self.load_conflicts(fetched);
                Ok(json!({ "checked": objs.len(), "merged": merged, "conflicts": open }))
            }
            "conflict.list" => Ok(Value::Array(
                self.conflicts
                    .iter()
                    .map(|c| json!({ "id": c.id.to_string(), "server_version": c.theirs.version, "clashes": c.clashes.iter().map(|k| json!({ "part": k.part.name(), "mine": k.mine, "theirs": k.theirs, "choice": k.choice })).collect::<Vec<_>>() }))
                    .collect(),
            )),
            "conflict.choose" => {
                use crate::conflict::{Part, Side};
                let i = u64_param(p, "index")? as usize;
                let side = match str_param(p, "side")? {
                    "mine" => Side::Mine,
                    "theirs" => Side::Theirs,
                    _ => return Err("side is \"mine\" or \"theirs\"".into()),
                };
                let part = p.get("part").and_then(Value::as_str).map(|s| Part::parse(s).ok_or(format!("unknown part {s}"))).transpose()?;
                let c = self.conflicts.get_mut(i).ok_or("no such conflict")?;
                let mut n = 0;
                for cl in &mut c.clashes {
                    if part.as_ref().is_none_or(|p| *p == cl.part) {
                        cl.choice = Some(side);
                        n += 1;
                    }
                }
                if n == 0 {
                    return Err("no such part in this conflict".into());
                }
                Ok(json!({ "decided": c.decided() }))
            }
            "conflict.apply" => {
                let n = self.apply_conflicts();
                Ok(json!({ "applied": n, "remaining": self.conflicts.len() }))
            }
            "osm.upload" => {
                let up = self.plan_upload(p)?;
                let server = up.account.server().web;
                let sent = up.send(&mut |_, _| {})?;
                self.upload_done(up.total, sent, &server).into_result()
            }
            "osm.upload_check" => {
                let server = self.server.clone();
                let Some(u) = crate::config::unsure_uploads().into_iter().find(|u| u.server == server.web) else {
                    return Ok(json!({ "pending": false }));
                };
                if p.get("discard").and_then(Value::as_bool) == Some(true) {
                    crate::config::forget_unsure(&server.web, u.changeset)?;
                    self.emit(Event::Message(format!("Changeset {}: uploads can go on", u.changeset)));
                    return Ok(json!({ "pending": false, "discarded": true }));
                }
                let token = self.account_param(p).map(|a| a.token).unwrap_or_default();
                match mapache_io::upload::check(&server, &token, &u)? {
                    mapache_io::osmchange::Recovered::Applied(results) => {
                        // The active layer gets the ids if it holds those
                        // objects still to upload (else it's another copy).
                        let holds = self.layer().is_some_and(|l| results.iter().all(|r| l.ds.find(mapache_core::OsmId { kind: r.kind, id: r.old_id }).is_some_and(|p| !l.ds.changes_of([p]).is_empty())));
                        if holds {
                            self.finish_upload(&[u.changeset], &results);
                        }
                        crate::config::forget_unsure(&server.web, u.changeset)?;
                        Ok(json!({ "pending": false, "arrived": true, "applied": holds, "changes": results.len(), "changeset": u.changeset }))
                    }
                    mapache_io::osmchange::Recovered::NotApplied => {
                        crate::config::forget_unsure(&server.web, u.changeset)?;
                        self.emit(Event::Message(format!("Changeset {} didn't take that part: uploads can go on", u.changeset)));
                        Ok(json!({ "pending": false, "arrived": false, "changeset": u.changeset }))
                    }
                    mapache_io::osmchange::Recovered::Unknown => Err(format!(
                        "changeset {} still doesn't tell whether it took that part: look at it ({}), then discard the check (\"discard\": true) once you know",
                        u.changeset, mapache_io::url::changeset_page(&server.web, u.changeset)
                    )),
                }
            }
            "data.review" => {
                let l = self.layer().ok_or("no layer")?;
                let changes = l.ds.changes();
                let r = crate::review::review(&l.ds, &self.presets, &changes);
                let issues = mapache_validator::validate(&l.ds, mapache_validator::Scope::Changes);
                let mut v = serde_json::to_value(&r).map_err(|e| e.to_string())?;
                v["issues"] = mapache_validator::to_json(&l.ds, &issues);
                if let Some((task, outside)) = self.task_check() {
                    v["task"] = json!({ "project": task.project, "tasks": task.tasks, "page": task.page() });
                    v["outside_task"] = json!(outside.iter().filter_map(|&p| self.osm_id(p)).map(|i| i.to_string()).collect::<Vec<_>>());
                }
                Ok(v)
            }
            "data.validate" => {
                let scope = match p.get("scope").and_then(Value::as_str) {
                    None | Some("changes") => mapache_validator::Scope::Changes,
                    Some("all") => mapache_validator::Scope::All,
                    Some(s) => return Err(format!("unknown scope \"{s}\" (use \"changes\" or \"all\")")),
                };
                self.layer().ok_or("no layer")?;
                self.validate(scope);
                let l = self.layer().ok_or("no layer")?;
                Ok(mapache_validator::to_json(&l.ds, &self.issues))
            }
            "issue.fix" => {
                let i = u64_param(p, "index")? as usize;
                if self.issues_stale() {
                    return Err("the data changed since the last validation; validate again".into());
                }
                let issue = self.issues().get(i).cloned().ok_or("no such issue")?;
                let fix = issue.fix.ok_or("this issue has no automatic fix")?;
                // Journal what actually ran, so a replay doesn't depend on
                // a validation result.
                let ids: Vec<String> = issue.prims.iter().filter_map(|&p| self.osm_id(p)).map(|i| i.to_string()).collect();
                self.set_selection(issue.prims.clone());
                // A choice to make (the feature type): only the selection;
                // the app asks, a script applies a preset next.
                if fix.action == mapache_validator::CHOOSE_TYPE {
                    self.journal.push(ActionCall::new("selection.set", json!({ "ids": ids })));
                    return Ok(json!({ "choose_type": true, "ids": ids, "next": "preset.apply" }));
                }
                let r = self.dispatch(&fix.action, &fix.params)?;
                self.journal.push(ActionCall::new("selection.set", json!({ "ids": ids })));
                self.journal.push(ActionCall::new(fix.action, fix.params));
                self.issues_for = None; // the data changed
                Ok(r)
            }
            "issue.ignore" => {
                let i = u64_param(p, "index")? as usize;
                let all = p.get("all").and_then(Value::as_bool).unwrap_or(false);
                let issue = self.issues().get(i).cloned().ok_or("no such issue")?;
                if issue.severity == mapache_validator::Severity::Error {
                    return Err("Errors can't be ignored: fix them before uploading".into());
                }
                let l = self.layer().ok_or("no layer")?;
                let key = crate::issue_key(&l.ds, &issue, all);
                self.ignored.insert(key.clone());
                self.issues_for = None;
                self.emit(Event::Message(if all { format!("Ignoring every “{}”", issue.message) } else { format!("Ignoring “{}” here", issue.message) }));
                Ok(json!({ "key": key }))
            }
            "issue.unignore" => {
                let n = match p.get("key").and_then(Value::as_str) {
                    Some(k) => usize::from(self.ignored.remove(k)),
                    None => std::mem::take(&mut self.ignored).len(),
                };
                self.issues_for = None;
                Ok(json!({ "restored": n }))
            }
            "data.info" => {
                let l = self.layer().ok_or("no layer")?;
                let (n, w, r) = l.ds.live_counts();
                Ok(json!({
                    "layer": l.name, "nodes": n, "ways": w, "relations": r,
                    "selected": l.selection.len(), "dirty": l.is_dirty(),
                    "undo": l.history.len_done(),
                }))
            }
            "app.actions" => serde_json::to_value(self.actions()).map_err(|e| e.to_string()),
            // The app moves its map; a session without one has none.
            "view.go_to" => Err("view.go_to moves the map: only with Mapache open".into()),
            _ => {
                let i = self.module_with_action(id).ok_or_else(|| format!("unknown action: {id}"))?;
                let l = self.layer();
                let meshes = |a: &crate::module::Area3d, on: &dyn Fn(&str) -> bool| self.mesh_jobs(a, on);
                let cx = crate::module::ActionContext { ds: l.map(|l| &l.ds), selection: l.map_or(&[], |l| l.selection.as_slice()), presets: &self.presets, ignored: &self.ignored, references: &self.references, meshes: Some(&meshes) };
                let out = self.modules[i].0.run_action(id, p, &cx)?;
                if out.refresh {
                    self.issues_for = None;
                    self.emit(Event::DataChanged);
                }
                if out.show {
                    self.emit(Event::Show(id.to_string(), out.value.clone()));
                }
                Ok(out.value)
            }
        }
    }

    /// Filtered objects can't stay selected (you couldn't see what you edit).
    fn drop_filtered_selection(&mut self) {
        let Some(l) = self.layer() else { return };
        let keep: Vec<Prim> = l.selection.iter().copied().filter(|&p| self.view.filters.pickable(&l.ds, p)).collect();
        if keep.len() != l.selection.len() {
            self.set_selection(keep);
        }
    }

    /// `ids` param resolved to live primitives; with `default_selection`,
    /// a missing param means "the current selection".
    /// The objects `ids` names in the active layer (`tools::prims_param`:
    /// a bad id, or `ids` not a list, is an error), else the selection
    /// when `default_selection`.
    pub(crate) fn ids_param(&self, p: &Value, default_selection: bool) -> Result<Vec<Prim>, String> {
        if !default_selection && p.get("ids").is_none_or(Value::is_null) {
            return Err("missing \"ids\"".into());
        }
        let l = self.layer().ok_or("no data open")?;
        mapache_tools::prims_param(&l.ds, &l.selection, p, "ids")
    }

    /// Node specs, each one of:
    /// - `"n12"`: an existing node;
    /// - `[lat, lon]`: a new node;
    /// - `{"way": "w3", "between": ["n1", "n2"], "lat": .., "lon": ..}`: a
    ///   new node also inserted into that way between two adjacent nodes
    ///   (a junction).
    ///
    /// Node creations and way insertions are added to `cmd`.
    fn node_specs(&mut self, specs: &[Value], cmd: &mut Command) -> Result<Vec<NodeIdx>, String> {
        let mut out = Vec::new();
        let mut pending: Vec<(mapache_core::WayIdx, Vec<NodeIdx>)> = Vec::new();
        for s in specs {
            let n = match s {
                Value::String(id) => match self.resolve(id)? {
                    Prim::Node(n) => n,
                    _ => return Err(format!("{id} is not a node")),
                },
                Value::Object(o) => {
                    let wid = o.get("way").and_then(Value::as_str).ok_or("missing \"way\"")?;
                    let Prim::Way(w) = self.resolve(wid)? else { return Err(format!("{wid} is not a way")) };
                    let between = o.get("between").and_then(Value::as_array).filter(|a| a.len() == 2).ok_or("missing \"between\"")?;
                    let mut ends = Vec::new();
                    for b in between {
                        match self.resolve(b.as_str().ok_or("\"between\" must contain ids")?)? {
                            Prim::Node(n) => ends.push(n),
                            _ => return Err("\"between\" must contain nodes".into()),
                        }
                    }
                    let ll = mapache_tools::lat_lon_params(s)?;
                    let l = self.layer_mut().ok_or("no layer")?;
                    let n = cmd.add_node(&mut l.ds, ll);
                    let slot = match pending.iter().position(|(pw, _)| *pw == w) {
                        Some(i) => i,
                        None => {
                            pending.push((w, l.ds.way(w).nodes.clone()));
                            pending.len() - 1
                        }
                    };
                    let list = &mut pending[slot].1;
                    let at = list
                        .windows(2)
                        .position(|p| (p[0] == ends[0] && p[1] == ends[1]) || (p[0] == ends[1] && p[1] == ends[0]))
                        .ok_or("the \"between\" nodes are not adjacent in the way")?;
                    list.insert(at + 1, n);
                    n
                }
                other => {
                    let ll = latlon(other)?;
                    let l = self.layer_mut().ok_or("no layer")?;
                    let n = cmd.add_node(&mut l.ds, ll);
                    n
                }
            };
            out.push(n);
        }
        for (way, nodes) in pending {
            cmd.push(Edit::WayNodes { way, nodes });
        }
        Ok(out)
    }
}

pub(crate) use mapache_tools::{bool_param, str_param, u64_param};

/// The work of an action that only reaches servers or files, not the
/// data or the editor's state, ready to be done anywhere: on another
/// thread for a caller the window mustn't wait for (an agent, ADR 0014).
pub type Detached = Box<dyn FnOnce() -> Result<Value, String> + Send>;

impl Editor {
    /// `id`'s work as a `Detached`, for the actions that are only that,
    /// reaching servers or files and nothing of the session: `tag.wiki`,
    /// `tag.wiki_offline`, `osm.history`, `changeset.*`, `note.*`. None for
    /// the others. `Editor::run` runs it in place; the app on a thread of
    /// its own (its changeset and note windows too, so their work is the
    /// action's).
    pub fn detached(&self, id: &str, p: &Value) -> Option<Detached> {
        if !matches!(id, "gpx.mine" | "place.search" | "tag.wiki" | "tag.wiki_offline" | "osm.history" | "changeset.list" | "changeset.get" | "changeset.close" | "changeset.comment" | "note.list" | "note.create" | "note.comment" | "note.close" | "note.reopen") {
            return None;
        }
        let p = p.clone();
        Some(match id {
            "gpx.mine" => {
                let account = self.account_param(&p);
                Box::new(move || {
                    let account = account?;
                    let list = mapache_io::traces::mine(&account.server(), &account.token)?;
                    Ok(Value::Array(list.iter().map(mapache_io::traces::Trace::to_json).collect()))
                })
            }
            "place.search" => Box::new(move || {
                let query = str_param(&p, "query")?;
                let outline = p.get("outline").and_then(Value::as_bool).unwrap_or(false);
                let places = mapache_io::geocode::search_with(query, outline)?;
                Ok(Value::Array(places.iter().map(mapache_io::geocode::Place::to_json).collect()))
            }),
            "tag.wiki" => {
                let lang = p.get("lang").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| self.presets.lang.to_string());
                Box::new(move || tag_wiki(&p, &lang))
            }
            "tag.wiki_offline" => Box::new(move || {
                let path = crate::config::wiki_pack_path().ok_or("no config folder")?;
                if p.get("remove").and_then(Value::as_bool).unwrap_or(false) {
                    let _ = std::fs::remove_file(&path);
                    return Ok(Value::Null);
                }
                let work = std::env::temp_dir().join(format!("mapache-wiki-{}", std::process::id()));
                let pack = mapache_io::wiki_pack::build(&work, &|_, _| {});
                let _ = std::fs::remove_dir_all(&work);
                let pack = pack?;
                pack.save(&path)?;
                Ok(json!({ "entries": pack.entries.len(), "data_until": pack.data_until }))
            }),
            "osm.history" => {
                let api = self.data_server().api();
                Box::new(move || {
                    let id: mapache_core::OsmId = str_param(&p, "id")?.parse().map_err(|_| "id like n123, w123 or r123")?;
                    serde_json::to_value(mapache_io::history::fetch(&api, id.kind, id.id)?).map_err(|e| e.to_string())
                })
            }
            "changeset.list" => {
                let account = self.account_param(&p);
                Box::new(move || {
                    let account = account?;
                    let limit = p.get("limit").and_then(Value::as_u64).unwrap_or(20) as usize;
                    let list = mapache_io::changesets::mine(&account.server(), account.uid, &account.user, limit)?;
                    Ok(Value::Array(list.iter().map(mapache_io::changesets::Changeset::to_json).collect()))
                })
            }
            "changeset.get" => {
                let server = self.server.clone();
                Box::new(move || {
                    let id = u64_param(&p, "id")?;
                    let (cs, comments) = mapache_io::changesets::discussion(&server, id)?;
                    let mut v = cs.to_json();
                    v["discussion"] = comments.iter().map(mapache_io::changesets::Comment::to_json).collect();
                    Ok(v)
                })
            }
            "changeset.close" | "changeset.comment" => {
                let (account, close) = (self.account_param(&p), id == "changeset.close");
                Box::new(move || {
                    let id = u64_param(&p, "id")?;
                    let account = account?;
                    if close {
                        mapache_io::changesets::close(&account.server(), &account.token, id)?;
                        return Ok(json!({ "closed": id }));
                    }
                    let text = str_param(&p, "text")?.trim().to_string();
                    if text.is_empty() {
                        return Err("the comment is empty".into());
                    }
                    mapache_io::changesets::comment(&account.server(), &account.token, id, &text)?;
                    Ok(json!({ "commented": id }))
                })
            }
            "note.list" => {
                let api = self.server.api();
                Box::new(move || {
                    let b = crate::download::bbox_param(&p)?;
                    let notes = mapache_io::notes::fetch(&api, &b)?;
                    Ok(Value::Array(notes.iter().map(mapache_io::notes::Note::to_json).collect()))
                })
            }
            "note.create" | "note.comment" | "note.close" | "note.reopen" => {
                let (account, what) = (self.account_param(&p), id.trim_start_matches("note.").to_string());
                Box::new(move || {
                    let account = account?;
                    let api = account.server().api();
                    let text = p.get("text").and_then(Value::as_str).unwrap_or("").trim().to_string();
                    let note = if what == "create" {
                        let at = mapache_tools::lat_lon_params(&p)?;
                        if text.is_empty() {
                            return Err("a note needs a text".into());
                        }
                        mapache_io::notes::create(&api, &account.token, at, &text)?
                    } else {
                        let id = p.get("id").and_then(Value::as_i64).ok_or("missing \"id\"")?;
                        if what == "comment" && text.is_empty() {
                            return Err("the comment is empty".into());
                        }
                        mapache_io::notes::act(&api, &account.token, id, &text, &what)?
                    };
                    Ok(note.to_json())
                })
            }
            _ => return None,
        })
    }
}

impl Editor {
    /// For an action whose network part can go first, apart (an agent's
    /// call, on a thread): that part, giving the params to run the action
    /// with afterwards, on the interface's thread. `preset.add_pack` from
    /// an address: its text fetched.
    pub fn prefetch(&self, id: &str, p: &Value) -> Option<Detached> {
        match id {
            "gpx.open" | "gpx.area" if p.get("text").is_none() && p.get("texts").is_none() => Some(self.gpx_fetch(id, p)),
            "preset.add_pack" if p.get("path").is_none() && p.get("text").is_none() => {
                let p = p.clone();
                Some(Box::new(move || {
                    let url = str_param(&p, "url")?;
                    let body = mapache_io::http::get_text(url, "download failed")?;
                    let mut then = p.clone();
                    then["text"] = json!(body);
                    Ok(then)
                }))
            }
            _ => None,
        }
    }
}

impl Editor {
    /// The network part of `gpx.open` (the trace, with the account's
    /// token) and `gpx.area` (the area's pages): the params again with
    /// `text` or `texts` set.
    fn gpx_fetch(&self, id: &str, p: &Value) -> Detached {
        let p = p.clone();
        if id == "gpx.open" {
            let account = self.account_param(&p);
            Box::new(move || {
                let account = account?;
                let tid = u64_param(&p, "id")?;
                let text = mapache_io::traces::data(&account.server(), &account.token, tid)?;
                let mut then = p.clone();
                then["text"] = json!(text);
                Ok(then)
            })
        } else {
            let server = self.data_server();
            Box::new(move || {
                let bbox = mapache_tools::bbox_param(&p, "bbox")?.ok_or("missing \"bbox\": [min_lat, min_lon, max_lat, max_lon]")?;
                let pages = p.get("pages").and_then(Value::as_u64).unwrap_or(10).clamp(1, 50) as usize;
                let texts = mapache_io::traces::in_area(&server, bbox, pages)?;
                let mut then = p.clone();
                then["texts"] = json!(texts);
                Ok(then)
            })
        }
    }
}

/// `tag.wiki`'s answer (network: run it off the interface's thread):
/// the offline copy first, with usage from taginfo, else the wiki.
pub fn tag_wiki(p: &Value, lang: &str) -> Result<Value, String> {
    let key = str_param(p, "key")?;
    let value = p.get("value").and_then(Value::as_str).filter(|v| !v.is_empty());
    let offline = crate::config::load_wiki_pack().and_then(|pack| pack.lookup(key, value, lang));
    let w = match offline {
        Some(mut w) => {
            w.count = mapache_io::taginfo::usage(key, value);
            w
        }
        None => mapache_io::wiki::lookup(key, value, lang)?,
    };
    serde_json::to_value(&w).map_err(|e| e.to_string())
}


/// A rectangle on side a–b reaching to c: the way across it (1 long) and
/// how far, or why there is none.
fn across(a: mapache_core::EastNorth, b: mapache_core::EastNorth, c: mapache_core::EastNorth) -> Result<([f64; 2], f64), String> {
    use mapache_core::plane;
    let side = plane::sub(b.xy(), a.xy());
    if plane::len(side) < 1e-6 {
        return Err("a and b are the same point".into());
    }
    let n = plane::left_of(plane::unit(side).unwrap_or([1.0, 0.0]));
    let w = plane::dot(plane::sub(c.xy(), a.xy()), n);
    if w.abs() < 1e-6 {
        return Err("c is on the line a–b: the rectangle would be flat".into());
    }
    Ok((n, w))
}

fn tags_param(ds: &mut DataSet, p: &Value) -> Option<mapache_core::Tags> {
    let pairs = mapache_core::json::string_pairs(p.get("tags").filter(|t| t.is_object())?);
    Some(ds.make_tags(pairs.iter()))
}

/// JSON view of a primitive for scripts and the CLI.
pub fn prim_json(ds: &DataSet, p: Prim) -> Value {
    let m = ds.meta(p);
    let mut o = Map::new();
    o.insert("id".into(), json!(ds.osm_id(p).to_string()));
    o.insert("version".into(), json!(m.version));
    o.insert("modified".into(), json!(m.is_modified()));
    let tags: Map<String, Value> = ds.tag_pairs(p).map(|(k, v)| (k.to_string(), json!(v))).collect();
    o.insert("tags".into(), Value::Object(tags));
    match p {
        Prim::Node(n) => {
            let c = ds.coord(n);
            o.insert("lat".into(), json!(c.lat()));
            o.insert("lon".into(), json!(c.lon()));
        }
        Prim::Way(w) => {
            let ids: Vec<String> = ds.way(w).nodes.iter().map(|&n| ds.osm_id(Prim::Node(n)).to_string()).collect();
            o.insert("nodes".into(), json!(ids));
        }
        Prim::Relation(r) => {
            let ms: Vec<Value> = ds
                .relation(r)
                .members
                .iter()
                .map(|m| json!({ "id": ds.osm_id(m.prim).to_string(), "role": ds.str(m.role) }))
                .collect();
            o.insert("members".into(), json!(ms));
        }
    }
    Value::Object(o)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ed() -> Editor {
        let mut e = Editor::new();
        e.run_id("file.new", json!({})).unwrap();
        e
    }

    #[test]
    fn a_rectangle_against_a_neighbour_shares_its_corners() {
        let mut e = ed();
        let r = e.run_id("draw.way", json!({"nodes": [[0.0, 0.0], [0.0, 0.0001], [0.0001, 0.0001], [0.0001, 0.0]], "closed": true, "tags": {"building": "yes"}})).unwrap();
        let first = e.run_id("data.get", json!({"ids": [r["id"]]})).unwrap();
        let nodes: Vec<String> = first[0]["nodes"].as_array().unwrap().iter().map(|n| n.as_str().unwrap().to_string()).collect();
        // Its east wall (corners 1 and 2) for the next house's west wall.
        let r = e.run_id("draw.rectangle", json!({"a": [0.0, 0.0], "b": [0.0, 0.0], "c": [0.0, 0.0002], "a_node": nodes[1], "b_node": nodes[2]})).unwrap();
        let next = e.run_id("data.get", json!({"ids": [r["id"]]})).unwrap();
        let next_nodes: Vec<&str> = next[0]["nodes"].as_array().unwrap().iter().map(|n| n.as_str().unwrap()).collect();
        assert!(next_nodes.contains(&nodes[1].as_str()) && next_nodes.contains(&nodes[2].as_str()), "{next_nodes:?}");
        assert_eq!(next_nodes.len(), 5);
    }

    #[test]
    fn a_rectangle_on_a_neighbours_wall_puts_a_node_there() {
        let mut e = ed();
        let r = e.run_id("draw.way", json!({"nodes": [[0.0, 0.0], [0.0, 0.0002], [0.0001, 0.0002], [0.0001, 0.0]], "closed": true, "tags": {"building": "yes"}})).unwrap();
        let wid = r["id"].as_str().unwrap().to_string();
        // Corner a halfway along its south wall (between nodes 0 and 1).
        let r = e.run_id("draw.rectangle", json!({"a": [0.0, 0.0001], "b": [0.0, 0.0002], "c": [-0.0001, 0.0001], "a_on": {"way": wid, "index": 1}})).unwrap();
        let first = e.run_id("data.get", json!({"ids": [wid]})).unwrap();
        let next = e.run_id("data.get", json!({"ids": [r["id"]]})).unwrap();
        let wall: Vec<&str> = first[0]["nodes"].as_array().unwrap().iter().map(|n| n.as_str().unwrap()).collect();
        let house: Vec<&str> = next[0]["nodes"].as_array().unwrap().iter().map(|n| n.as_str().unwrap()).collect();
        assert_eq!(wall.len(), 6, "the wall got a node");
        assert!(house.contains(&wall[1]), "the new house starts on it");
        // One undo takes both back.
        e.run_id("edit.undo", Value::Null).unwrap();
        let first = e.run_id("data.get", json!({"ids": [wid]})).unwrap();
        assert_eq!(first[0]["nodes"].as_array().unwrap().len(), 5);
    }

    #[test]
    fn draw_tag_undo_redo_roundtrip() {
        let mut e = ed();
        let r = e.run_id("draw.way", json!({"nodes": [[0.0, 0.0], [0.0, 0.001], [0.001, 0.001], [0.001, 0.0]], "closed": true, "tags": {"building": "yes"}})).unwrap();
        let wid = r["id"].as_str().unwrap().to_string();
        assert_eq!(e.selection().len(), 1);
        e.run_id("tool.orthogonalize", Value::Null).unwrap();
        e.run_id("preset.apply", json!({"preset": "building/house"})).unwrap();
        let got = e.run_id("data.get", json!({"ids": [wid]})).unwrap();
        assert_eq!(got[0]["tags"]["building"], "house");
        e.run_id("edit.undo", Value::Null).unwrap();
        let got = e.run_id("data.get", json!({"ids": [wid]})).unwrap();
        assert_eq!(got[0]["tags"]["building"], "yes");
        e.run_id("edit.redo", Value::Null).unwrap();
        assert_eq!(e.journal().len(), 6); // file.new, draw, tool, preset, undo, redo
        assert!(e.layer().unwrap().is_dirty());
    }

    #[test]
    fn query_select_and_set_tags() {
        let mut e = ed();
        e.run_id("draw.way", json!({"nodes": [[0.0, 0.0], [0.0, 0.001]], "tags": {"highway": "residential", "name": "Main Street"}})).unwrap();
        e.run_id("draw.way", json!({"nodes": [[0.1, 0.0], [0.1, 0.001]], "tags": {"highway": "service"}})).unwrap();
        let r = e.run_id("selection.query", json!({"query": "highway=residential name~main"})).unwrap();
        assert_eq!(r["count"], 1);
        e.run_id("edit.set_tags", json!({"tags": {"maxspeed": "30", "name": null}})).unwrap();
        let got = e.run_id("data.get", Value::Null).unwrap();
        assert_eq!(got[0]["tags"]["maxspeed"], "30");
        assert!(got[0]["tags"].get("name").is_none());
    }

    #[test]
    fn an_untagged_point_is_fixed_by_choosing_its_type() {
        let mut e = ed();
        e.run_id("draw.node", json!({"lat": 0.01, "lon": 0.01})).unwrap();
        e.run_id("selection.clear", Value::Null).unwrap();
        let issues = e.run_id("data.validate", Value::Null).unwrap();
        let i = issues.as_array().unwrap().iter().position(|i| i["code"] == "untagged_node").expect("untagged_node");
        assert_eq!(issues[i]["fix"]["action"], mapache_validator::CHOOSE_TYPE);
        let history = e.layer().unwrap().history.len_done();
        let r = e.run_id("issue.fix", json!({"index": i})).unwrap();
        assert_eq!(r["choose_type"], true);
        assert_eq!(r["next"], "preset.apply");
        // Selected, nothing edited (the point stays until a type is chosen).
        assert_eq!(e.selection().len(), 1);
        assert_eq!(e.layer().unwrap().history.len_done(), history);
        assert_eq!(e.run_id("data.get", Value::Null).unwrap().as_array().unwrap().len(), 1);
    }

    #[test]
    fn validate_and_fix() {
        let mut e = ed();
        e.run_id("draw.way", json!({"nodes": [[0.0, -0.001], [0.0, 0.001]], "tags": {"highway": "residential"}})).unwrap();
        e.run_id("draw.way", json!({"nodes": [[-0.001, 0.0], [0.001, 0.0]], "tags": {"highway": "residential"}})).unwrap();
        e.run_id("draw.node", json!({"lat": 0.01, "lon": 0.01, "tags": {"artwork": "statue", "tourism": "artwork"}})).unwrap();
        let issues = e.run_id("data.validate", Value::Null).unwrap();
        let codes: Vec<&str> = issues.as_array().unwrap().iter().map(|i| i["code"].as_str().unwrap()).collect();
        assert!(codes.contains(&"crossing_ways") && codes.contains(&"deprecated_tags"), "{codes:?}");
        let i = codes.iter().position(|c| *c == "deprecated_tags").unwrap();
        e.run_id("issue.fix", json!({"index": i})).unwrap();
        assert!(e.issues_stale());
        assert!(e.run_id("issue.fix", json!({"index": i})).is_err(), "stale issues are refused");
        let got = e.run_id("data.get", Value::Null).unwrap();
        assert_eq!(got[0]["tags"]["artwork_type"], "statue");
        let after = e.run_id("data.validate", Value::Null).unwrap();
        assert!(after.as_array().unwrap().iter().all(|i| i["code"] != "deprecated_tags"));
        // Replayable journal: the fix is recorded as selection + tag change.
        let j: Vec<&str> = e.journal().iter().map(|c| c.action.as_str()).collect();
        assert!(j.ends_with(&["selection.set", "edit.set_tags"]), "{j:?}");
    }

    #[test]
    fn review_suggests_a_comment() {
        let mut e = ed();
        for i in 0..3 {
            let o = i as f64 * 0.001;
            e.run_id("draw.way", json!({"nodes": [[o, 0.0], [o, 0.0005], [o + 0.0005, 0.0005], [o + 0.0005, 0.0]], "closed": true, "tags": {"building": "yes"}})).unwrap();
        }
        e.run_id("draw.way", json!({"nodes": [[0.01, 0.0], [0.01, 0.001]], "tags": {"highway": "residential"}})).unwrap();
        let r = e.run_id("data.review", Value::Null).unwrap();
        assert_eq!(r["comment"], "Added 3 buildings, 1 residential road", "{r}");
        // Vertices are counted, not listed.
        assert_eq!(r["items"].as_array().unwrap().len(), 4);
        assert_eq!(r["counts"][0], 3 * 4 + 2 + 4);
    }

    fn server_data() -> DataSet {
        let xml = "<osm version='0.6'><node id='5' lat='1' lon='1' version='1'><tag k='amenity' v='bench'/></node></osm>";
        mapache_io::osm_xml::read(xml.as_bytes()).unwrap().0
    }

    #[test]
    fn data_only_goes_back_to_the_server_it_came_from() {
        use mapache_io::osm_auth::Server;
        let (dev, live) = (Server::dev(), Server::live());
        let mut e = Editor::new();
        e.server = dev.clone();
        e.add_downloaded(server_data(), "live", true, &live);
        let l = e.layer().unwrap();
        assert_eq!(l.server(), Some(live.web.as_str()));
        assert!(l.upload_blocker(&dev).unwrap().contains("openstreetmap.org"));
        assert!(l.upload_blocker(&live).is_none());
        // Data from the development server doesn't merge into it.
        let r = e.add_downloaded(server_data(), "dev", false, &dev);
        assert_eq!(r["merged"], json!(false));
        assert_eq!(e.layers().len(), 2);
        assert!(e.layer().unwrap().upload_blocker(&dev).is_none());
        // It does merge into a layer with only new objects, which then
        // belongs to that server.
        let mut e = ed();
        e.server = dev.clone();
        e.run_id("draw.node", json!({"lat": 0.0, "lon": 0.0})).unwrap();
        assert!(e.layer().unwrap().upload_blocker(&dev).is_none());
        let r = e.add_downloaded(server_data(), "dev", false, &dev);
        assert_eq!(r["merged"], json!(true));
        assert_eq!(e.layer().unwrap().server(), Some(dev.web.as_str()));
    }

    #[test]
    fn connect_node_merges_or_joins_a_way() {
        let mut e = ed();
        let a = e.run_id("draw.node", json!({"lat": 0.0, "lon": 0.0})).unwrap()["id"].as_str().unwrap().to_string();
        let way = e.run_id("draw.way", json!({"nodes": [[0.001, -0.001], [0.001, 0.001]]})).unwrap();
        let wid = way["id"].as_str().unwrap().to_string();
        let ends: Vec<String> = {
            let l = e.layer().unwrap();
            let Prim::Way(w) = e.resolve(&wid).unwrap() else { panic!() };
            l.ds.way(w).nodes.iter().map(|&n| l.ds.osm_id(Prim::Node(n)).to_string()).collect()
        };
        e.run_id("edit.connect_node", json!({"node": a, "to": wid, "between": ends, "lat": 0.001, "lon": 0.0})).unwrap();
        let Prim::Way(w) = e.resolve(&wid).unwrap() else { panic!() };
        assert_eq!(e.layer().unwrap().ds.way(w).nodes.len(), 3);
        // One undo step for the move and the join.
        e.run_id("edit.undo", Value::Null).unwrap();
        assert_eq!(e.layer().unwrap().ds.way(w).nodes.len(), 2);
        // Onto a node: merged.
        let b = e.run_id("draw.node", json!({"lat": 0.0005, "lon": 0.0})).unwrap()["id"].as_str().unwrap().to_string();
        e.run_id("edit.connect_node", json!({"node": b, "to": ends[0]})).unwrap();
        assert!(e.resolve(&b).is_err() || e.resolve(&ends[0]).is_err(), "one of the two is gone");
    }

    #[test]
    fn copy_and_paste_between_layers() {
        let mut e = ed();
        e.run_id("draw.way", json!({"nodes": [[0.0, 0.0], [0.0, 0.001], [0.001, 0.001]], "closed": true})).unwrap();
        e.run_id("edit.set_tags", json!({"tags": {"building": "yes"}})).unwrap();
        e.run_id("draw.node", json!({"lat": 0.002, "lon": 0.002, "tags": {"amenity": "bench"}})).unwrap();
        e.run_id("selection.query", json!({"query": "building | amenity"})).unwrap();
        let c = e.run_id("data.copy", Value::Null).unwrap();
        assert_eq!((c["nodes"].as_u64(), c["ways"].as_u64()), (Some(4), Some(1)));
        // Into another layer, centered elsewhere: new objects, same shape.
        e.run_id("file.new", json!({})).unwrap();
        let r = e.run_id("edit.paste", json!({"at": [10.0, 20.0]})).unwrap();
        assert_eq!(r["pasted"], json!(5));
        let l = e.layer().unwrap();
        let ways: Vec<_> = l.ds.way_indices().filter(|&w| l.ds.is_live(Prim::Way(w))).collect();
        assert_eq!(ways.len(), 1);
        let w = ways[0];
        assert!(l.ds.way(w).is_closed() && l.ds.meta(Prim::Way(w)).is_new());
        assert_eq!(l.ds.tag(Prim::Way(w), "building"), Some("yes"));
        let c = l.ds.coord(l.ds.way(w).nodes[0]);
        assert!((c.lat() - 10.0).abs() < 0.01 && (c.lon() - 20.0).abs() < 0.01, "moved to the point");
        assert_eq!(e.selection().len(), 2, "the way and the bench");
        // One undo step.
        e.run_id("edit.undo", Value::Null).unwrap();
        assert!(!e.layer().unwrap().ds.is_live(Prim::Way(w)));
    }

    #[test]
    fn data_from_a_file_is_not_uploaded() {
        let mut e = Editor::new();
        e.add_layer(Layer::new("file", server_data(), None));
        assert!(e.layer().unwrap().upload_blocker(&mapache_io::osm_auth::Server::dev()).unwrap().contains("file"));
        // Marked never to upload (a task's boundary): not anywhere.
        e.layer_mut().unwrap().ds.upload_never = true;
        assert!(e.layer().unwrap().upload_blocker(&mapache_io::osm_auth::Server::dev()).unwrap().contains("never"));
    }

    #[test]
    fn upload_needs_an_account_and_a_comment() {
        let mut e = ed();
        e.run_id("draw.node", json!({"lat": 0.0, "lon": 0.0, "tags": {"amenity": "bench"}})).unwrap();
        assert!(e.run_id("osm.upload", json!({"comment": " "})).unwrap_err().contains("comment"));
        assert!(e.run_id("osm.upload", json!({"comment": "Added a bench"})).unwrap_err().contains("sign in"));
        assert!(e.journal().iter().all(|c| c.action != "osm.upload"));
    }

    #[test]
    fn every_param_has_a_type() {
        let e = ed();
        let untyped: Vec<String> = e.actions().iter().flat_map(|a| a.params.iter().filter(|p| p.schema.is_none() && p.name != "…").map(move |p| format!("{}.{}", a.id, p.name))).collect();
        assert!(untyped.is_empty(), "add them to param_schema: {untyped:?}");
        let s = e.actions().into_iter().find(|a| a.id == "draw.node").unwrap().input_schema();
        assert_eq!(s["properties"]["lat"]["type"], "number");
        assert_eq!(s["required"], json!(["lat", "lon"]));
        let t = e.actions().into_iter().find(|a| a.id == "tool.simplify_way").unwrap();
        assert!(t.params.iter().all(|p| p.schema.is_some()), "tools' from their kinds");
    }

    #[test]
    fn actions_say_what_they_reach() {
        let e = ed();
        let acc = |id: &str| e.actions().into_iter().find(|a| a.id == id).map(|a| a.access).unwrap();
        assert_eq!(acc("osm.upload"), ["network", "upload"]);
        assert_eq!(acc("file.save"), ["files"]);
        assert!(acc("edit.set_tags").is_empty());
        assert!(acc("tag.replace").is_empty());
        // Every action that talks to OSM says so.
        for a in e.actions() {
            if a.id.starts_with("osm.") {
                assert!(a.access.iter().any(|x| x == "network"), "{}", a.id);
            }
        }
    }

    #[test]
    fn a_batch_is_one_undo_step_and_all_or_nothing() {
        let mut e = ed();
        for lon in [0.0, 0.001, 0.002] {
            e.run_id("draw.node", json!({"lat": 0.0, "lon": lon, "tags": {"amenity": "bench"}})).unwrap();
        }
        let found = e.run_id("data.query", json!({"query": "amenity=bench"})).unwrap();
        assert_eq!(found["count"], 3);
        let ids: Vec<String> = found["ids"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
        let before = e.layer().unwrap().history.len_done();
        // Each its own name, and a common tag, in one step.
        let changes: serde_json::Map<String, Value> = ids.iter().enumerate().map(|(i, id)| (id.clone(), json!({"name": format!("Bench {i}")}))).collect();
        e.run_id("edit.batch", json!({"name": "Benches", "calls": [
            {"action": "edit.set_tags_each", "params": {"changes": changes}},
            {"action": "edit.set_tags", "params": {"ids": ids, "tags": {"backrest": "yes"}}},
        ]})).unwrap();
        assert_eq!(e.layer().unwrap().history.len_done(), before + 1);
        assert_eq!(e.run_id("data.query", json!({"query": "backrest=yes name~Bench"})).unwrap()["count"], 3);
        e.run_id("edit.undo", Value::Null).unwrap();
        assert_eq!(e.run_id("data.query", json!({"query": "backrest=yes"})).unwrap()["count"], 0);
        // A failing call undoes the ones before it.
        let err = e.run_id("edit.batch", json!({"calls": [
            {"action": "edit.set_tags", "params": {"ids": [ids[0]], "tags": {"x": "1"}}},
            {"action": "edit.set_tags", "params": {"ids": ["n999999"], "tags": {"x": "1"}}},
        ]}));
        assert!(err.is_err());
        assert_eq!(e.run_id("data.query", json!({"query": "x=1"})).unwrap()["count"], 0);
        assert!(!e.layer().unwrap().history.can_redo(), "nothing half-done to redo");
        // The query left the selection alone.
        assert!(e.selection().len() <= 1);
    }

    #[test]
    fn a_failed_batch_puts_the_layers_back() {
        let mut e = ed();
        e.run_id("file.new", json!({ "name": "B" })).unwrap();
        e.run_id("draw.node", json!({"lat": 0.0, "lon": 0.0, "tags": {"amenity": "bench"}})).unwrap();
        e.run_id("layer.activate", json!({ "index": 0 })).unwrap();
        let names = |e: &Editor| e.layers().iter().map(|l| l.name.clone()).collect::<Vec<_>>();
        let before = names(&e);
        let err = e.run_id("edit.batch", json!({"calls": [
            {"action": "layer.rename", "params": {"index": 0, "name": "Renamed"}},
            {"action": "layer.close", "params": {"index": 1}},
            {"action": "file.new", "params": {"name": "New"}},
            {"action": "draw.node", "params": {"lat": 0.0, "lon": 0.0}},
            {"action": "layer.close", "params": {"index": 0}},
            {"action": "edit.set_tags", "params": {"ids": ["n999999"], "tags": {"x": "1"}}},
        ]}));
        assert!(err.unwrap_err().contains("nothing of the batch was kept"));
        assert_eq!(names(&e), before);
        assert_eq!(e.layer().unwrap().name, before[0], "the active layer too");
        e.run_id("layer.activate", json!({ "index": 1 })).unwrap();
        assert_eq!(e.run_id("data.query", json!({"query": "amenity=bench"})).unwrap()["count"], 1, "a closed layer back with its data");
        // Merging can't be taken back: refused.
        assert!(e.run_id("edit.batch", json!({"calls": [{"action": "layer.merge", "params": {"from": 1, "into": 0}}]})).is_err());
        assert_eq!(e.layers().len(), 2);
        // A batch that works closes for good.
        e.run_id("edit.batch", json!({"calls": [{"action": "layer.close", "params": {"index": 0}}]})).unwrap();
        assert_eq!(names(&e), [before[1].clone()]);
    }

    #[test]
    fn filters_hide_and_deselect() {
        let mut e = ed();
        e.run_id("draw.way", json!({"nodes": [[0.0, 0.0], [0.0, 0.001], [0.001, 0.001], [0.001, 0.0]], "closed": true, "tags": {"building": "yes"}})).unwrap();
        assert_eq!(e.selection().len(), 1);
        e.run_id("filter.add", json!({"query": "building"})).unwrap();
        assert!(e.selection().is_empty(), "a hidden building can't stay selected");
        e.run_id("filter.set", json!({"index": 0})).unwrap();
        assert_eq!(e.run_id("filter.list", Value::Null).unwrap()[0]["enabled"], false);
        assert!(e.run_id("filter.add", json!({"query": "a |"})).is_err());
        assert!(e.run_id("map.style", json!({"style": "light"})).is_ok());
        assert!(e.run_id("map.style", json!({"style": "/nope.mapcss"})).is_err());
    }

    #[test]
    fn deleted_on_the_server_leaves_its_local_parents() {
        use mapache_core::{flags, LatLon, Member, Meta, Prim, Tags};
        // Local: a street of three nodes, the middle one a crossing in a
        // route; we retagged the crossing.
        let mut ds = mapache_core::DataSet::new();
        let v1 = |id| Meta { id, version: 1, ..Default::default() };
        let ns: Vec<_> = (1..=3).map(|i| ds.load_node(v1(i), Tags::default(), LatLon::from_degrees(1.0, 1.0 + i as f64 * 0.001))).collect();
        let w = ds.load_way(v1(10), Tags::default(), ns.clone());
        let r = ds.load_relation(v1(20), Tags::default(), vec![Member { prim: Prim::Node(ns[1]), role: mapache_core::Sym::EMPTY }, Member { prim: Prim::Way(w), role: mapache_core::Sym::EMPTY }]);
        ds.finish_load();
        let mut e = Editor::new();
        e.add_layer(crate::Layer::new("t", ds, None));
        e.run_id("edit.set_tags", json!({"ids": ["n2"], "tags": {"highway": "crossing"}})).unwrap();
        // Server: someone deleted it (version 2, no position).
        let server = |ver: u32, gone: bool| {
            let mut s = mapache_core::DataSet::new();
            let meta = Meta { id: 2, version: ver, flags: if gone { flags::DELETED } else { 0 }, ..Default::default() };
            let at = if gone { LatLon::from_degrees(0.0, 0.0) } else { LatLon::from_degrees(1.0, 1.002) };
            s.load_node(meta, Tags::default(), at);
            s.finish_load();
            s
        };
        let (merged, open) = e.load_conflicts(mapache_io::conflicts::Fetched { current: server(2, true), base: server(1, false) });
        assert_eq!((merged, open), (0, 1));
        e.run_id("conflict.choose", json!({"index": 0, "side": "theirs"})).unwrap();
        e.run_id("conflict.apply", Value::Null).unwrap();
        let l = e.layer().unwrap();
        let n2 = Prim::Node(ns[1]);
        assert!(l.ds.meta(n2).is_deleted() && !l.ds.meta(n2).is_modified(), "deleted as on the server, nothing to upload");
        assert_eq!(l.ds.coord(ns[1]), LatLon::from_degrees(1.0, 1.002), "not moved to 0, 0");
        assert_eq!(l.ds.way(w).nodes, [ns[0], ns[2]]);
        assert_eq!(l.ds.relation(r).members.iter().map(|m| m.prim).collect::<Vec<_>>(), [Prim::Way(w)]);
        assert!(l.ds.changes().deleted.is_empty());
        // One step: undone, the street and route have it again.
        e.run_id("edit.undo", Value::Null).unwrap();
        let l = e.layer().unwrap();
        assert_eq!(l.ds.way(w).nodes, ns);
        assert_eq!(l.ds.relation(r).members.len(), 2);
        assert!(!l.ds.meta(n2).is_deleted());
    }

    #[test]
    fn conflicts_merge_and_choose() {
        use mapache_core::{LatLon, Meta, Prim};
        // Local: a bench (version 1) we edited.
        let mut ds = mapache_core::DataSet::new();
        let t = ds.make_tags([("amenity", "bench"), ("name", "Old")]);
        let n = ds.load_node(Meta { id: 5, version: 1, ..Default::default() }, t, LatLon::from_degrees(1.0, 1.0));
        ds.finish_load();
        let mut e = Editor::new();
        e.add_layer(crate::Layer::new("t", ds, None));
        e.run_id("edit.set_tags", json!({"ids": ["n5"], "tags": {"backrest": "yes", "name": "Mine"}})).unwrap();
        // Server: version 2 renamed it; base is version 1.
        let server = |ver: u32, name: &str| {
            let mut s = mapache_core::DataSet::new();
            let t = s.make_tags([("amenity", "bench"), ("name", name)]);
            s.load_node(Meta { id: 5, version: ver, ..Default::default() }, t, LatLon::from_degrees(1.0, 1.0));
            s.finish_load();
            s
        };
        let (merged, open) = e.load_conflicts(mapache_io::conflicts::Fetched { current: server(2, "Theirs"), base: server(1, "Old") });
        assert_eq!((merged, open), (0, 1));
        assert_eq!(e.conflicts[0].clashes.len(), 1, "only the name clashes; backrest merges");
        let err = e.run_id("osm.upload", json!({"comment": "A bench"})).unwrap_err();
        assert!(err.contains("conflicts"), "no upload while conflicts wait: {err}");
        e.run_id("conflict.choose", json!({"index": 0, "side": "theirs"})).unwrap();
        assert_eq!(e.run_id("conflict.apply", Value::Null).unwrap()["applied"], 1);
        let l = e.layer().unwrap();
        assert_eq!(l.ds.tag(Prim::Node(n), "name"), Some("Theirs"));
        assert_eq!(l.ds.tag(Prim::Node(n), "backrest"), Some("yes"));
        assert_eq!(l.ds.meta(Prim::Node(n)).version, 2);
        assert!(l.ds.meta(Prim::Node(n)).is_modified(), "backrest still to upload");
        // Undone: our content back, on the version it was based on (so the
        // next upload meets the conflict again).
        e.run_id("edit.undo", Value::Null).unwrap();
        let l = e.layer().unwrap();
        assert_eq!(l.ds.tag(Prim::Node(n), "name"), Some("Mine"));
        assert_eq!(l.ds.meta(Prim::Node(n)).version, 1);
        assert!(l.ds.meta(Prim::Node(n)).is_modified());
        // Redone: resolved again.
        e.run_id("edit.redo", Value::Null).unwrap();
        let l = e.layer().unwrap();
        assert_eq!((l.ds.tag(Prim::Node(n), "name"), l.ds.meta(Prim::Node(n)).version), (Some("Theirs"), 2));
    }

    #[test]
    fn relation_members() {
        let mut e = ed();
        e.run_id("draw.node", json!({"lat": 0.0, "lon": 0.0, "tags": {"highway": "bus_stop"}})).unwrap();
        e.run_id("draw.way", json!({"nodes": [[0.0, 0.0], [0.0, 0.001]], "tags": {"highway": "residential"}})).unwrap();
        e.run_id("selection.query", json!({"query": "highway"})).unwrap();
        e.run_id("tool.create_relation", Value::Null).unwrap();
        let rel = e.osm_id(e.selection()[0]).unwrap().to_string();
        e.run_id("edit.set_tags", json!({"tags": {"type": "route", "route": "bus"}})).unwrap();
        e.run_id("relation.set_role", json!({"relation": rel, "index": 0, "role": "stop"})).unwrap();
        e.run_id("relation.move_member", json!({"relation": rel, "from": 0, "to": 1})).unwrap();
        let got = e.run_id("data.get", json!({"ids": [rel]})).unwrap();
        let members = got[0]["members"].as_array().unwrap();
        assert_eq!(members.len(), 2);
        assert_eq!(members[1]["role"], "stop");
        e.run_id("relation.remove_member", json!({"relation": rel, "index": 0})).unwrap();
        let got = e.run_id("data.get", json!({"ids": [rel]})).unwrap();
        assert_eq!(got[0]["members"].as_array().unwrap().len(), 1);
        assert!(e.run_id("relation.add_member", json!({"relation": rel, "ids": [rel]})).is_err());
    }

    #[test]
    fn missing_relation_members() {
        use mapache_core::{Member, Meta, Tags};
        let mut ds = DataSet::new();
        let a = ds.load_node(Meta { id: 1, version: 1, ..Default::default() }, Tags::default(), LatLon::from_degrees(0.0, 0.0));
        let b = ds.load_node_ref(2);
        let w = ds.load_way(Meta { id: 10, version: 1, ..Default::default() }, Tags::default(), vec![a, b]);
        let role = ds.intern("outer");
        ds.load_relation(Meta { id: 5, version: 1, ..Default::default() }, Tags::default(), vec![Member { prim: Prim::Way(w), role }]);
        ds.finish_load();
        let mut e = Editor::new();
        e.open_loaded(PathBuf::from("x.osm"), ds, Default::default(), 0);
        assert_eq!(e.check("relation.download_members").unwrap_err(), "Select a relation first");
        e.run_id("selection.set", json!({"ids": ["r5"]})).unwrap();
        let (rels, missing, _) = e.missing_members(&Value::Null).unwrap();
        assert_eq!((rels[0].to_string(), missing[0].to_string()), ("r5".into(), "w10".into()));

        // What the server sends back: the way and its nodes.
        let mut got = DataSet::new();
        let a2 = got.load_node(Meta { id: 1, version: 1, ..Default::default() }, Tags::default(), LatLon::from_degrees(0.0, 0.0));
        let b2 = got.load_node(Meta { id: 2, version: 1, ..Default::default() }, Tags::default(), LatLon::from_degrees(0.0, 0.001));
        got.load_way(Meta { id: 10, version: 1, ..Default::default() }, Tags::default(), vec![a2, b2]);
        got.finish_load();
        let v = e.add_members(&rels, got, 0);
        assert_eq!((v["downloaded"].as_u64(), v["still_missing"].as_u64()), (Some(1), Some(0)));
        assert!(e.layer().unwrap().ds.node(b).meta.is_live());
        assert_eq!(e.check("relation.download_members").unwrap_err(), "All members are already downloaded");
    }

    #[test]
    fn update_selection_brings_newer_versions_and_drops_deleted_ones() {
        use mapache_core::{Meta, Tags};
        let m = |id, version| Meta { id, version, ..Default::default() };
        let mut ds = DataSet::new();
        ds.load_node(m(1, 1), Tags::default(), LatLon::from_degrees(0.0, 0.0));
        ds.load_node(m(2, 1), Tags::default(), LatLon::from_degrees(0.0, 0.001));
        ds.load_node(m(3, 1), Tags::default(), LatLon::from_degrees(0.0, 0.002));
        ds.finish_load();
        let mut e = Editor::new();
        e.open_loaded(PathBuf::from("x.osm"), ds, Default::default(), 0);
        assert_eq!(e.check("osm.update").unwrap_err(), "Select something first");
        e.run_id("selection.set", json!({"ids": ["n1", "n2", "n3"]})).unwrap();
        assert!(e.check("osm.update").unwrap_err().contains("from a file"));
        e.layer_mut().unwrap().ds.server = Some(mapache_io::osm_auth::Server::dev().web);
        assert_eq!(e.server_objects(&Value::Null).unwrap().len(), 3);
        // Node 3 was moved here; the server has node 1 at version 2, and
        // node 2 deleted.
        e.run_id("edit.set_coords", json!({"coords": {"n3": [0.0, 0.003]}})).unwrap();
        let mut fresh = DataSet::new();
        fresh.load_node(m(1, 2), Tags::default(), LatLon::from_degrees(0.5, 0.0));
        fresh.finish_load();
        let v = e.apply_update(fresh, &["n2".parse().unwrap()]);
        assert_eq!((v["updated"].as_u64(), v["deleted"].as_u64()), (Some(1), Some(1)), "{v}");
        let l = e.layer().unwrap();
        assert_eq!(l.ds.node(l.ds.find_node(1).unwrap()).meta.version(), 2);
        assert!(!l.ds.is_live(Prim::Node(l.ds.find_node(2).unwrap())));
        assert_eq!(l.selection.len(), 2, "the deleted node leaves the selection");
        assert_eq!(l.ds.changes().modified.len(), 1, "the edit is kept, nothing new to upload");
    }

    #[test]
    fn lasso_selects_inside_and_layers_merge() {
        use mapache_core::{Meta, Tags};
        let m = |id| Meta { id, version: 1, ..Default::default() };
        let mut ds = DataSet::new();
        let a = ds.load_node(m(1), Tags::default(), LatLon::from_degrees(0.0, 0.0));
        let b = ds.load_node(m(2), Tags::default(), LatLon::from_degrees(0.0, 0.001));
        ds.load_way(m(10), Tags::default(), vec![a, b]);
        ds.load_node(m(3), Tags::default(), LatLon::from_degrees(0.01, 0.01));
        ds.finish_load();
        let mut e = Editor::new();
        e.open_loaded(PathBuf::from("a.osm"), ds, Default::default(), 0);
        // A triangle around the way, not around node 3.
        let v = e.run_id("selection.polygon", json!({"polygon": [[-0.001, -0.001], [-0.001, 0.003], [0.002, 0.001]]})).unwrap();
        assert_eq!(v["count"], 1);
        assert_eq!(e.selection(), [Prim::Way(e.layer().unwrap().ds.find_way(10).unwrap())]);
        let v = e.run_id("selection.polygon", json!({"polygon": [[0.009, 0.009], [0.009, 0.011], [0.011, 0.011], [0.011, 0.009]], "add": true})).unwrap();
        assert_eq!(v["count"], 2);

        assert_eq!(e.check("layer.merge").unwrap_err(), "There is only one layer");
        e.run_id("file.new", json!({"name": "drawn"})).unwrap();
        e.run_id("draw.node", json!({"lat": 0.5, "lon": 0.5})).unwrap();
        assert!(e.run_id("layer.merge", json!({"from": 1, "into": 1})).is_err());
        let v = e.run_id("layer.merge", json!({"from": 1, "into": 0})).unwrap();
        assert_eq!(v["added"], 1);
        assert_eq!(e.layers().len(), 1);
        let l = e.layer().unwrap();
        assert_eq!(l.ds.changes().created.len(), 1, "the drawn point comes as a new object");
        assert!(l.is_dirty(), "something to save");
    }

    #[test]
    fn notes_and_changesets_are_actions_of_servers() {
        // Their work is detached (the app runs it on a thread), the same
        // that `run` does; writing needs an account, and agents' grants
        // see them as uploads.
        let mut e = Editor::new();
        for id in ["note.list", "note.create", "note.comment", "note.close", "note.reopen", "changeset.close", "changeset.comment"] {
            assert!(e.detached(id, &json!({})).is_some(), "{id}");
            let spec = e.actions().into_iter().find(|a| a.id == id).unwrap_or_else(|| panic!("{id} listed"));
            assert!(spec.access.iter().any(|a| a == "network"), "{id} reaches the network");
            assert_eq!(spec.access.iter().any(|a| a == "upload"), id != "note.list", "{id}: writes to OSM are uploads");
        }
        for id in ["note.create", "note.comment", "note.close", "changeset.close"] {
            let err = e.run_id(id, json!({ "id": 1, "lat": 0.0, "lon": 0.0, "text": "x" })).unwrap_err();
            assert!(err.contains("sign in"), "{id}: {err}");
        }
        assert!(e.run_id("note.list", json!({})).unwrap_err().contains("bbox"));
    }

    #[test]
    fn merged_layers_keep_their_objects_server() {
        use mapache_core::Meta;
        let layer = |id: i64, server: Option<&str>| {
            let mut ds = DataSet::new();
            ds.load_node(Meta { id, version: 1, ..Default::default() }, Default::default(), LatLon::from_degrees(0.0, 0.0));
            ds.finish_load();
            ds.server = server.map(str::to_string);
            ds
        };
        let dev = mapache_io::osm_auth::Server::dev().web;
        // A file that doesn't say its server, and a download: not merged,
        // the file's objects would go to that server.
        let mut e = Editor::new();
        e.open_loaded(PathBuf::from("a.osm"), layer(1, None), Default::default(), 0);
        e.open_loaded(PathBuf::from("b.osm"), layer(2, Some(&dev)), Default::default(), 0);
        let err = e.run_id("layer.merge", json!({"from": 1, "into": 0})).unwrap_err();
        assert!(err.contains("doesn't say its server"), "{err}");
        assert!(e.run_id("layer.merge", json!({"from": 0, "into": 1})).is_err(), "nor the other way");
        // Drawn objects only, on a layer that names a server: the
        // downloaded objects merged in keep theirs, not the target's.
        let mut e = Editor::new();
        let mut drawn = DataSet::new();
        drawn.server = Some("https://example.org".into());
        e.open_loaded(PathBuf::from("drawn.osm"), drawn, Default::default(), 0);
        e.open_loaded(PathBuf::from("b.osm"), layer(2, Some(&dev)), Default::default(), 0);
        e.run_id("layer.merge", json!({"from": 1, "into": 0})).unwrap();
        assert_eq!(e.layer().unwrap().server(), Some(dev.as_str()));
        // Two files that don't say: still no server, uploads refused.
        let mut e = Editor::new();
        e.open_loaded(PathBuf::from("a.osm"), layer(1, None), Default::default(), 0);
        e.open_loaded(PathBuf::from("c.osm"), layer(3, None), Default::default(), 0);
        e.run_id("layer.merge", json!({"from": 1, "into": 0})).unwrap();
        assert_eq!(e.layer().unwrap().server(), None);
    }

    #[test]
    fn downloads_are_named_after_the_place() {
        use mapache_core::{BBox, Meta};
        let m = |id| Meta { id, version: 1, ..Default::default() };
        let area = BBox::from_degrees(19.44, -99.17, 19.46, -99.15);
        let mut ds = DataSet::new();
        let t = ds.make_tags([("addr:city", "Ciudad de México")]);
        ds.load_node(m(1), t, LatLon::from_degrees(19.45, -99.16));
        ds.finish_load();
        assert_eq!(crate::download_name(&ds, &area), "Ciudad de México", "from the addresses");
        let far = ds.make_tags([("place", "suburb"), ("name", "Lejos")]);
        let near = ds.make_tags([("place", "neighbourhood"), ("name", "Santa María la Ribera")]);
        ds.load_node(m(2), far, LatLon::from_degrees(19.441, -99.169));
        ds.load_node(m(3), near, LatLon::from_degrees(19.451, -99.161));
        ds.finish_load();
        assert_eq!(crate::download_name(&ds, &area), "Santa María la Ribera", "the place nearest the middle");
        assert!(crate::download_name(&DataSet::new(), &area).starts_with("Download 19.45"));
    }

    #[test]
    fn issues_can_be_ignored_one_or_by_kind() {
        let mut e = Editor::new();
        e.run_id("file.new", json!({})).unwrap();
        // Two untagged ways: a warning each, of one kind.
        e.run_id("draw.way", json!({"nodes": [[0.0, 0.0], [0.0, 0.001]]})).unwrap();
        e.run_id("draw.way", json!({"nodes": [[0.01, 0.0], [0.01, 0.001]]})).unwrap();
        let found = e.validate(mapache_validator::Scope::Changes).to_vec();
        let i = found.iter().position(|x| x.severity != mapache_validator::Severity::Error).expect("a warning");
        let kind = (found[i].code, found[i].message.clone());
        let like = |e: &Editor| e.issues().iter().filter(|x| (x.code, x.message.clone()) == kind).count();
        let before = like(&e);
        assert!(before >= 2, "{found:?}");
        e.run_id("issue.ignore", json!({"index": i})).unwrap();
        e.validate(mapache_validator::Scope::Changes);
        assert_eq!((like(&e), e.ignored_hidden), (before - 1, 1));
        let j = e.issues().iter().position(|x| (x.code, x.message.clone()) == kind).unwrap();
        e.run_id("issue.ignore", json!({"index": j, "all": true})).unwrap();
        e.validate(mapache_validator::Scope::Changes);
        assert_eq!(like(&e), 0);
        e.run_id("issue.unignore", json!({})).unwrap();
        e.validate(mapache_validator::Scope::Changes);
        assert_eq!(like(&e), before);
    }

    #[test]
    fn a_gps_trace_becomes_ways_and_points() {
        let dir = std::env::temp_dir().join(format!("mapache-gpx-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("walk.gpx");
        // Five points nearly in a line (the middle one 1 m off) and a
        // waypoint with a name.
        std::fs::write(&path, r#"<?xml version="1.0"?><gpx version="1.1" creator="t" xmlns="http://www.topografix.com/GPX/1/1">
<wpt lat="0.0005" lon="0.0005"><name>Fuente</name></wpt>
<trk><trkseg><trkpt lat="0" lon="0"/><trkpt lat="0" lon="0.0005"/><trkpt lat="0.000009" lon="0.001"/><trkpt lat="0" lon="0.0015"/><trkpt lat="0" lon="0.002"/></trkseg></trk></gpx>"#).unwrap();
        let mut e = Editor::new();
        e.run_id("reference.open", json!({"path": path})).unwrap();
        let v = e.run_id("reference.to_data", json!({"index": 0})).unwrap();
        assert_eq!((v["ways"].as_u64(), v["points"].as_u64()), (Some(1), Some(1)), "{v}");
        let l = e.layer().expect("a layer made for it");
        let way = l.selection.iter().find_map(|p| p.way()).unwrap();
        assert_eq!(l.ds.way(way).nodes.len(), 2, "3 m of tolerance straightens the 1 m wobble");
        let point = l.selection.iter().find_map(|p| p.node()).unwrap();
        assert_eq!(l.ds.tag(Prim::Node(point), "name"), Some("Fuente"));
        e.run_id("edit.undo", json!({})).unwrap();
        e.run_id("reference.to_data", json!({"index": 0, "tolerance": 0})).unwrap();
        let l = e.layer().unwrap();
        let way = l.selection.iter().find_map(|p| p.way()).unwrap();
        assert_eq!(l.ds.way(way).nodes.len(), 5, "every point kept");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ids_not_a_list_never_fall_back_to_the_selection() {
        let mut e = Editor::new();
        e.run_id("file.new", json!({})).unwrap();
        e.run_id("draw.node", json!({ "lat": 0.0, "lon": 0.0, "tags": { "amenity": "bench" } })).unwrap();
        // The bench is selected; "ids" is a string, not a list.
        assert!(e.run_id("edit.set_tags", json!({ "ids": "n5", "tags": { "name": "x" } })).is_err());
        assert!(e.run_id("edit.set_tags", json!({ "ids": [], "tags": { "name": "x" } })).is_err());
        let l = e.layer().unwrap();
        assert!(l.selection.iter().all(|&p| l.ds.tag(p, "name").is_none()), "the selection wasn't touched");
    }

    #[test]
    fn geojson_areas_as_presets_read_them() {
        let mut e = Editor::new();
        e.run_id("file.new", json!({})).unwrap();
        let square = |e: &mut Editor, lat: f64, tags: Value| {
            let ring = json!([[lat, 0.0], [lat, 0.001], [lat + 0.001, 0.001], [lat + 0.001, 0.0]]);
            e.run_id("draw.way", json!({ "nodes": ring, "closed": true, "tags": tags })).unwrap();
        };
        square(&mut e, 0.0, json!({ "power": "substation" }));
        square(&mut e, 0.01, json!({ "natural": "cliff" }));
        square(&mut e, 0.02, json!({}));
        let dir = std::env::temp_dir().join(format!("mapache-geojson-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("out.geojson");
        let ids: Vec<String> = { let l = e.layer().unwrap(); l.ds.way_indices().map(|w| l.ds.osm_id(Prim::Way(w)).to_string()).collect() };
        e.run_id("data.export_geojson", json!({ "path": path, "ids": ids })).unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let kinds: Vec<&str> = v["features"].as_array().unwrap().iter().map(|f| f["geometry"]["type"].as_str().unwrap()).collect();
        assert_eq!(kinds, ["Polygon", "LineString", "LineString"], "a substation is an area; a cliff and an untagged ring are lines");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_trace_out_and_back_keeps_its_far_end() {
        let dir = std::env::temp_dir().join(format!("mapache-gpx-back-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("dead_end.gpx");
        // Into a dead end (about 110 m) and back 100 m along it.
        std::fs::write(&path, r#"<?xml version="1.0"?><gpx version="1.1" creator="t" xmlns="http://www.topografix.com/GPX/1/1">
<trk><trkseg><trkpt lat="0" lon="0"/><trkpt lat="0" lon="0.001"/><trkpt lat="0" lon="0.0001"/></trkseg></trk></gpx>"#).unwrap();
        let mut e = Editor::new();
        e.run_id("reference.open", json!({"path": path})).unwrap();
        e.run_id("reference.to_data", json!({"index": 0})).unwrap();
        let l = e.layer().unwrap();
        let way = l.selection.iter().find_map(|p| p.way()).unwrap();
        assert_eq!(l.ds.way(way).nodes.len(), 3, "the dead end's far end stays");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rectangle_and_tag_clipboard() {
        let mut e = ed();
        let r = e.run_id("draw.rectangle", json!({"a": [0.0, 0.0], "b": [0.0, 0.0002], "c": [0.0001, 0.0001]})).unwrap();
        let id = r["id"].as_str().unwrap().to_string();
        let got = e.run_id("data.get", json!({"ids": [id]})).unwrap();
        assert_eq!(got[0]["tags"]["building"], "yes");
        assert_eq!(got[0]["nodes"].as_array().unwrap().len(), 5, "closed rectangle");
        assert!(e.run_id("draw.rectangle", json!({"a": [0.0, 0.0], "b": [0.0, 0.001], "c": [0.0, 0.002]})).is_err());
        e.run_id("edit.paste_tags", json!({"text": "building=house\nbuilding:levels=2\n"})).unwrap();
        let copied = e.run_id("data.copy_tags", Value::Null).unwrap();
        assert_eq!(copied["text"], "building=house\nbuilding:levels=2");
        assert!(e.run_id("edit.paste_tags", json!({"text": "nonsense"})).is_err());
    }

    #[test]
    fn tool_check_explains() {
        let e = ed();
        assert!(e.check("tool.orthogonalize").is_err());
        assert!(e.check("edit.undo").is_err());
        assert!(Editor::new().check("edit.undo").is_err());
        assert!(e.actions().iter().any(|a| a.id == "tool.split_way"));
    }

    #[test]
    fn draw_with_junction_on_existing_way() {
        let mut e = ed();
        let r = e.run_id("draw.way", json!({"nodes": [[0.0, 0.0], [0.0, 0.002]]})).unwrap();
        let w = r["id"].as_str().unwrap().to_string();
        let got = e.run_id("data.get", json!({"ids": [w]})).unwrap();
        let ends: Vec<String> = got[0]["nodes"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
        e.run_id("draw.way", json!({"nodes": [
            {"way": w, "between": [ends[0], ends[1]], "lat": 0.0, "lon": 0.001},
            [0.001, 0.001]
        ]})).unwrap();
        let got = e.run_id("data.get", json!({"ids": [w]})).unwrap();
        assert_eq!(got[0]["nodes"].as_array().unwrap().len(), 3);
        e.run_id("edit.undo", Value::Null).unwrap();
        let got = e.run_id("data.get", json!({"ids": [w]})).unwrap();
        assert_eq!(got[0]["nodes"].as_array().unwrap().len(), 2, "one undo step");
    }

    #[test]
    fn reference_layer_and_merged_downloads() {
        let dir = std::env::temp_dir().join(format!("mapache-ref-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("zona.geojson");
        std::fs::write(&path, r#"{"type":"Feature","properties":{"name":"Centro"},"geometry":{"type":"Polygon","coordinates":[[[-99.14,19.43],[-99.13,19.43],[-99.13,19.44],[-99.14,19.43]]]}}"#).unwrap();
        let mut e = Editor::new();
        assert!(e.check("osm.download_polygon").is_err(), "needs a selected polygon");
        let r = e.run_id("reference.open", json!({ "path": path })).unwrap();
        assert_eq!(r["features"], 1);
        e.run_id("reference.select", json!({ "layer": 0, "feature": 0 })).unwrap();
        assert!(e.check("osm.download_polygon").is_ok());
        assert_eq!(e.selected_feature().unwrap().label(), "Centro");

        // Two downloads (built offline) land in the same layer.
        let mk = |ids: &[i64]| {
            let mut ds = DataSet::new();
            for &id in ids {
                ds.load_node(mapache_core::Meta { id, version: 1, ..Default::default() }, Default::default(), LatLon::from_degrees(19.435, -99.135));
            }
            ds.finish_load();
            ds
        };
        e.add_downloaded(mk(&[1, 2]), "A", false, &mapache_io::osm_auth::Server::dev());
        let r = e.add_downloaded(mk(&[2, 3]), "B", false, &mapache_io::osm_auth::Server::dev());
        assert_eq!(r["merged"], true);
        assert_eq!(r["added"], 1);
        assert_eq!(e.layers().len(), 1);
        assert_eq!(e.layer().unwrap().ds.live_counts().0, 3);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn rename_hide_and_delete_layers() {
        let mut e = ed();
        e.run_id("file.new", json!({ "name": "B" })).unwrap();
        e.run_id("layer.rename", json!({ "index": 0, "name": "Roads" })).unwrap();
        assert_eq!(e.layers()[0].name, "Roads");
        assert!(e.run_id("layer.rename", json!({ "index": 0, "name": "  " })).is_err());
        e.run_id("layer.set_visible", json!({ "index": 0 })).unwrap();
        assert!(!e.layers()[0].visible);
        e.run_id("layer.close", json!({ "index": 0 })).unwrap();
        assert_eq!(e.layers().len(), 1);
        assert_eq!(e.layers()[0].name, "B");
    }

    #[test]
    fn closing_another_layer_keeps_the_active_one() {
        let mut e = ed();
        e.run_id("file.new", json!({ "name": "B" })).unwrap();
        e.run_id("file.new", json!({ "name": "C" })).unwrap();
        e.run_id("file.new", json!({ "name": "D" })).unwrap();
        e.run_id("layer.activate", json!({ "index": 2 })).unwrap();
        // One before it: the active layer moves up a place, still active.
        e.run_id("layer.close", json!({ "index": 0 })).unwrap();
        assert_eq!(e.layer().unwrap().name, "C");
        // One after it.
        e.run_id("layer.activate", json!({ "index": 0 })).unwrap();
        e.run_id("layer.close", json!({ "index": 2 })).unwrap();
        assert_eq!(e.layer().unwrap().name, "B");
        // The active one itself: its neighbour.
        e.run_id("layer.close", Value::Null).unwrap();
        assert_eq!(e.layer().unwrap().name, "C");
    }

    #[test]
    fn insert_and_extend() {
        let mut e = ed();
        let r = e.run_id("draw.way", json!({"nodes": [[0.0, 0.0], [0.0, 0.002]]})).unwrap();
        let w = r["id"].as_str().unwrap().to_string();
        e.run_id("edit.insert_node", json!({"way": w, "index": 1, "lat": 0.0, "lon": 0.001})).unwrap();
        e.run_id("edit.extend_way", json!({"way": w, "nodes": [[0.0, 0.003]]})).unwrap();
        let got = e.run_id("data.get", json!({"ids": [w]})).unwrap();
        assert_eq!(got[0]["nodes"].as_array().unwrap().len(), 4);
    }

    #[test]
    fn a_node_twice_in_a_row_is_dropped() {
        let mut e = ed();
        let a = e.run_id("draw.node", json!({"lat": 0.0, "lon": 0.0})).unwrap()["id"].as_str().unwrap().to_string();
        let b = e.run_id("draw.node", json!({"lat": 0.0, "lon": 0.001})).unwrap()["id"].as_str().unwrap().to_string();
        let c = e.run_id("draw.node", json!({"lat": 0.0, "lon": 0.002})).unwrap()["id"].as_str().unwrap().to_string();
        let nodes_of = |e: &mut Editor, w: &str| e.run_id("data.get", json!({"ids": [w]})).unwrap()[0]["nodes"].clone();
        let w = e.run_id("draw.way", json!({"nodes": [a, a, b]})).unwrap()["id"].as_str().unwrap().to_string();
        assert_eq!(nodes_of(&mut e, &w), json!([a, b]));
        assert!(e.run_id("draw.way", json!({"nodes": [a, a]})).is_err(), "one node isn't a way");
        e.run_id("edit.extend_way", json!({"way": w, "nodes": [b, c, c]})).unwrap();
        assert_eq!(nodes_of(&mut e, &w), json!([a, b, c]));
        e.run_id("edit.extend_way", json!({"way": w, "nodes": [a], "at_start": true})).unwrap();
        assert_eq!(nodes_of(&mut e, &w), json!([a, b, c]));
    }
}

impl Editor {
    /// The "server" param of a download: "live", "dev", "ogf", the web address of
    /// the account's server (one of the user's own), or the configured
    /// one. Other addresses are refused: an action reaches only the
    /// servers the user set up.
    pub(crate) fn server_param(&self, p: &Value) -> Result<mapache_io::osm_auth::Server, String> {
        use mapache_io::osm_auth::Server;
        let Some(k) = p.get("server").and_then(Value::as_str) else { return Ok(self.download_server.clone()) };
        match Server::from_key(k) {
            Some(s) if matches!(k, "live" | "dev" | "ogf") || self.accounts.iter().any(|a| a.server == s.web) || self.download_server.web == s.web => Ok(s),
            _ => Err(format!("unknown server {k:?}: use \"live\", \"dev\", \"ogf\" or your account's server")),
        }
    }

    /// Where queries go (Overpass): the server downloads come from when it
    /// has one (openstreetmap.org, OpenGeofiction), else openstreetmap.org.
    pub fn query_server(&self) -> mapache_io::osm_auth::Server {
        Some(self.download_server.clone()).filter(|s| s.overpass().is_some()).unwrap_or_else(mapache_io::osm_auth::Server::live)
    }

    /// Where the active layer's objects come from, else where downloads do.
    pub fn data_server(&self) -> mapache_io::osm_auth::Server {
        self.layer().and_then(|l| l.server()).map(crate::server_by_web).unwrap_or_else(|| self.download_server.clone())
    }
}

/// Douglas–Peucker on lat/lon points (`io::cover::simplify`).
use mapache_io::cover::simplify as simplify_line;

/// A new way through new nodes at `pts` (closed: back to the first).
fn new_way(ds: &mut DataSet, cmd: &mut Command, pts: &[LatLon], closed: bool) -> Option<mapache_core::WayIdx> {
    let mut pts = pts.to_vec();
    if closed && pts.len() > 1 && pts.first() == pts.last() {
        pts.pop();
    }
    if pts.len() < 2 || (closed && pts.len() < 3) {
        return None;
    }
    let mut nodes: Vec<mapache_core::NodeIdx> = pts
        .iter()
        .map(|&at| {
            let n = cmd.add_node(ds, at);
            n
        })
        .collect();
    if closed {
        nodes.push(nodes[0]);
    }
    let w = cmd.add_way(ds, nodes);
    Some(w)
}

/// A changeset for scripts.

/// `ids` as OSM ids of objects on a server (`"w123"`; new objects have
/// none there).
pub(crate) fn object_ids(p: &Value) -> Result<Vec<OsmId>, String> {
    let ids: Vec<OsmId> = p
        .get("ids")
        .and_then(Value::as_array)
        .ok_or("missing \"ids\"")?
        .iter()
        .map(|v| v.as_str().and_then(|s| s.parse::<OsmId>().ok()).ok_or_else(|| format!("not an id: {v}")))
        .collect::<Result<_, _>>()?;
    if ids.is_empty() || ids.iter().any(|i| i.id <= 0) {
        return Err("give ids of objects on the server, like \"w123\"".into());
    }
    Ok(ids)
}

#[cfg(test)]
mod session_tests {
    use super::*;

    #[test]
    fn reset_starts_from_nothing() {
        let mut e = Editor::new();
        e.run_id("file.new", json!({})).unwrap();
        e.run_id("draw.node", json!({ "lat": 1.0, "lon": 2.0 })).unwrap();
        assert!(e.run_id("session.reset", json!({})).unwrap_err().contains("unsaved"));
        assert_eq!(e.layers().len(), 1);
        e.run_id("session.reset", json!({ "force": true })).unwrap();
        assert!(e.layers().is_empty() && e.layer().is_none());
        assert_eq!(e.journal().len(), 1, "the reset itself");
        // Nothing to lose: no question asked.
        e.run_id("file.new", json!({})).unwrap();
        e.run_id("session.reset", json!({})).unwrap();
        assert!(e.layers().is_empty());
    }
}

#[cfg(test)]
mod transfer_tests {
    use super::*;
    use mapache_io::vector::{Feature, Geometry, VectorLayer};

    #[test]
    fn copies_the_most_common_nearby_value() {
        let mut e = Editor::new();
        e.run_id("file.new", json!({})).unwrap();
        // A sidewalk along the equator, and a footway far away.
        for (lat, lon) in [(0.0, 0.0), (0.0, 0.001), (0.01, 0.0), (0.01, 0.001)] {
            e.run_id("draw.node", json!({ "lat": lat, "lon": lon })).unwrap();
        }
        let ids: Vec<String> = { let l = e.layer().unwrap(); (0..4).map(|i| l.ds.osm_id(Prim::Node(NodeIdx(i))).to_string()).collect() };
        e.run_id("draw.way", json!({ "nodes": [ids[0], ids[1]], "tags": { "highway": "footway", "footway": "sidewalk" } })).unwrap();
        e.run_id("draw.way", json!({ "nodes": [ids[2], ids[3]], "tags": { "highway": "footway", "footway": "sidewalk" } })).unwrap();
        // Classified points: two say paving_stones and one asphalt near the
        // first; nothing near the second.
        let pt = |lat: f64, lon: f64, s: &str| Feature { parts: vec![Geometry::Point(LatLon::from_degrees(lat, lon))], properties: vec![("surface".into(), s.into())] };
        let layer = VectorLayer { features: vec![pt(0.00002, 0.0002, "paving_stones"), pt(-0.00002, 0.0006, "paving_stones"), pt(0.00001, 0.0009, "asphalt"), pt(0.005, 0.0, "grass")], warnings: vec![] };
        e.add_reference(PathBuf::from("ai.geojson"), layer);
        let r = e.run_id("reference.transfer_tag", json!({ "property": "surface" })).unwrap();
        assert_eq!(r["changed"], 1);
        let l = e.layer().unwrap();
        let ways: Vec<Prim> = l.ds.way_indices().map(Prim::Way).filter(|&p| l.ds.is_live(p)).collect();
        let surfaces: Vec<Option<&str>> = ways.iter().map(|&p| l.ds.tag(p, "surface")).collect();
        assert!(surfaces.contains(&Some("paving_stones")) && surfaces.contains(&None), "{surfaces:?}");
    }

    #[test]
    fn far_north_a_point_beside_the_way_counts() {
        // A sidewalk running north at 65°N and a point 4 m east of it: in
        // reach of 5 m, though more degrees of longitude away than of
        // latitude.
        let mut e = Editor::new();
        e.run_id("file.new", json!({})).unwrap();
        for (lat, lon) in [(65.0, 10.0), (65.0005, 10.0)] {
            e.run_id("draw.node", json!({ "lat": lat, "lon": lon })).unwrap();
        }
        let ids: Vec<String> = { let l = e.layer().unwrap(); (0..2).map(|i| l.ds.osm_id(Prim::Node(NodeIdx(i))).to_string()).collect() };
        e.run_id("draw.way", json!({ "nodes": [ids[0], ids[1]], "tags": { "highway": "footway", "footway": "sidewalk" } })).unwrap();
        let east = 4.0 / mapache_core::geodesy::degree_lengths(65.0).1;
        let layer = VectorLayer { features: vec![Feature { parts: vec![Geometry::Point(LatLon::from_degrees(65.00025, 10.0 + east))], properties: vec![("surface".into(), "asphalt".into())] }], warnings: vec![] };
        e.add_reference(PathBuf::from("ai.geojson"), layer);
        let r = e.run_id("reference.transfer_tag", json!({ "property": "surface" })).unwrap();
        assert_eq!(r["changed"], 1);
    }
}
