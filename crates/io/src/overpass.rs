//! Downloading editable OSM data from Overpass (`out meta` keeps versions,
//! so the data can be edited and uploaded like an API download). Used for
//! areas too big for the main API, polygons and corridors (as boxes,
//! `crate::cover`), whole relations, and queries.

use std::io::BufReader;
use std::sync::Arc;

use mapache_core::{BBox, DataSet};

use crate::osm_xml::{self, ReadStats};
use crate::progress::{CountingReader, Progress};

/// The public instances with all of OpenStreetMap, up to date and with
/// versions (`out meta`), free and without a key: (name, endpoint), the
/// first the default, the others asked in this order when it is busy.
/// Those the OSM wiki lists (Overpass API → Public Overpass API
/// instances), and OSM France's, which isn't listed there but answers for
/// the whole planet. They are run by volunteers and often busy: the user
/// picks one in Settings ([`set_endpoint`]), or another address (one's
/// own, a service with a key).
pub const PUBLIC: &[(&str, &str)] = &[
    ("overpass-api.de", "https://overpass-api.de/api/interpreter"),
    ("overpass.openstreetmap.fr", "https://overpass.openstreetmap.fr/api/interpreter"),
    ("overpass.private.coffee", "https://overpass.private.coffee/api/interpreter"),
    ("maps.mail.ru (VK)", "https://maps.mail.ru/osm/tools/overpass/api/interpreter"),
];

/// OpenGeofiction's Overpass (its data, not OpenStreetMap's), the only
/// one with it: never followed by [`PUBLIC`], nor they by it.
pub const OGF: &str = "https://overpass.opengeofiction.net/api/interpreter";

/// The instances to ask after `endpoint` when it is busy: the public ones
/// with the same data. None after OpenGeofiction's: the others have
/// OpenStreetMap's, and its objects (other ids, other places) must never
/// end up in an OpenGeofiction layer, nor be uploaded there.
fn fallbacks(endpoint: &str) -> Vec<String> {
    if endpoint == OGF {
        return Vec::new();
    }
    PUBLIC.iter().map(|(_, e)| e.to_string()).filter(|e| e != endpoint).collect()
}

/// How long an instance that answered 429 (too many requests) is left
/// alone, as overpass-api.de's usage policy asks.
const PAUSE_AFTER_429: std::time::Duration = std::time::Duration::from_secs(30);

/// When each instance last answered 429.
static TOLD_TO_WAIT: std::sync::Mutex<Vec<(String, std::time::Instant)>> = std::sync::Mutex::new(Vec::new());

/// How long `endpoint` still asks to be left alone (zero: not at all).
fn wait_left(endpoint: &str) -> std::time::Duration {
    let told = TOLD_TO_WAIT.lock().unwrap_or_else(|e| e.into_inner());
    told.iter().find(|(e, _)| e == endpoint).map_or(std::time::Duration::ZERO, |(_, t)| PAUSE_AFTER_429.saturating_sub(t.elapsed()))
}

fn told_to_wait(endpoint: &str) {
    let mut told = TOLD_TO_WAIT.lock().unwrap_or_else(|e| e.into_inner());
    told.retain(|(e, _)| e != endpoint);
    told.push((endpoint.to_string(), std::time::Instant::now()));
}

static CHOSEN: std::sync::RwLock<String> = std::sync::RwLock::new(String::new());
static NO_FALLBACK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether a busy or unreachable instance is followed by the other public
/// ones by themselves (the setting `overpass_no_fallback`, inverted). Off,
/// queries go to the chosen instance only, unless the user asks for
/// another ([`Progress::skip`]).
pub fn set_fallback(on: bool) {
    NO_FALLBACK.store(!on, std::sync::atomic::Ordering::Relaxed);
}

/// The instance to ask first for openstreetmap.org (the setting
/// `overpass`); empty, anything not http(s) or OpenGeofiction's: the
/// default.
pub fn set_endpoint(url: &str) {
    let url = url.trim();
    // OpenGeofiction's has other data: it's never openstreetmap.org's.
    let url = if (url.starts_with("https://") || url.starts_with("http://")) && url.trim_end_matches('/') != OGF { url } else { "" };
    *CHOSEN.write().unwrap_or_else(|e| e.into_inner()) = url.to_string();
}

/// The instance asked first: the chosen one, else the default.
pub fn endpoint() -> String {
    let chosen = CHOSEN.read().unwrap_or_else(|e| e.into_inner());
    if chosen.is_empty() { PUBLIC[0].1.to_string() } else { chosen.clone() }
}

type Answer = ureq::http::Response<ureq::Body>;

/// Send `query` to `endpoint`; when it is busy or down (an answer saying
/// so, or no connection: unless [`set_fallback`] is off), or the user asks
/// for another ([`Progress::skip`]), to the public instances in turn. One that
/// connects and then says nothing ends it: it may be working on the
/// query, and the next would make the user wait as long again. The
/// instance asked is named in `progress` ([`Progress::source`]). One that
/// answered 429 isn't asked again for [`PAUSE_AFTER_429`]. Returns its
/// answer (200) and its host.
fn post(endpoint: &str, query: &str, progress: &Arc<Progress>) -> Result<(Answer, String), String> {
    let mut endpoints = vec![endpoint.to_string()];
    endpoints.extend(fallbacks(endpoint));
    let mut last = String::new();
    let alone = NO_FALLBACK.load(std::sync::atomic::Ordering::Relaxed);
    for ep in endpoints {
        progress.check()?;
        let name = host(&ep).to_string();
        let wait = wait_left(&ep);
        if !wait.is_zero() {
            last = format!("{name} asked to wait; try again in {} s", wait.as_secs() + 1);
            if alone {
                return Err(last);
            }
            continue;
        }
        progress.set_source(&name);
        // The request waits on a thread of its own, so that cancelling or
        // leaving for another instance needn't wait for the server; a
        // request left behind ends on its own and its answer is dropped.
        let (tx, rx) = std::sync::mpsc::channel();
        let (to, q) = (ep.clone(), query.to_string());
        std::thread::spawn(move || {
            let _ = tx.send(crate::http::slow_status_agent().post(&to).send_form([("data", q.as_str())]));
        });
        let answer = loop {
            match rx.recv_timeout(std::time::Duration::from_millis(100)) {
                Ok(a) => break Some(a),
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break None,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    progress.check()?;
                    if progress.take_skip() {
                        last = format!("{name} was left for another instance");
                        break None;
                    }
                }
            }
        };
        let mut resp = match answer {
            // Left by the user, or not answering.
            None if alone && !last.ends_with("was left for another instance") => return Err(last),
            None => continue,
            Some(Ok(r)) => r,
            // Connected and then silent (not just unreachable).
            Some(Err(ureq::Error::Timeout(t))) if !matches!(t, ureq::Timeout::Resolve | ureq::Timeout::Connect) => return Err(format!("{name} didn't answer in time; try another Overpass instance (Settings → Account)")),
            Some(Err(e)) if alone => return Err(format!("Overpass request failed: {e}")),
            Some(Err(e)) => {
                last = format!("Overpass request failed: {e}");
                continue;
            }
        };
        let body = |resp: &mut Answer| resp.body_mut().with_config().limit(1 << 20).read_to_string().unwrap_or_default();
        // Overloaded, down or failing: the next instance.
        last = match resp.status().as_u16() {
            200 => return Ok((resp, name)),
            // The query itself is wrong: every instance would say so.
            400 => return Err(rejected(&body(&mut resp))),
            429 => {
                told_to_wait(&ep);
                "Overpass is busy (too many requests); try again in a minute".into()
            }
            504 => "Overpass timed out; try a smaller area".into(),
            code @ (502 | 503) => format!("Overpass is unavailable right now (HTTP {code}); try again later"),
            code => crate::http::refused("Overpass", code, &body(&mut resp), &[]),
        };
        if alone {
            return Err(last);
        }
    }
    Err(last)
}

/// [`post`], its answer read as OSM data.
fn run(endpoint: &str, query: &str, progress: &Arc<Progress>) -> Result<(DataSet, ReadStats), String> {
    let (resp, _) = post(endpoint, query, progress)?;
    let counted = CountingReader::new(resp.into_body().into_reader(), progress.clone());
    osm_xml::read_with(BufReader::with_capacity(1 << 16, counted), Some(progress)).and_then(failed_partway)
}

/// How many objects a query would bring, by kind.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Count {
    pub nodes: u64,
    pub ways: u64,
    pub relations: u64,
}

impl Count {
    pub fn total(&self) -> u64 {
        self.nodes + self.ways + self.relations
    }
}

/// How many objects `ql` (as [`ql_for`] gives it) would bring, without
/// bringing them: its `out` statements turned into `out count`.
pub fn count(endpoint: &str, ql: &str, progress: &Arc<Progress>) -> Result<Count, String> {
    let ql = resolve_places(ql)?;
    let counting: Vec<String> = ql
        .split(';')
        .map(|s| {
            let words: Vec<&str> = s.split_whitespace().collect();
            match words.iter().position(|w| !w.starts_with('.')) {
                Some(i) if words[i] == "out" => format!("{} out count", words[..i].join(" ")),
                _ => s.to_string(),
            }
        })
        .collect();
    let (mut resp, _) = post(endpoint, &counting.join(";"), progress)?;
    let body = resp.body_mut().with_config().limit(1 << 20).read_to_string().map_err(|e| format!("Overpass request failed: {e}"))?;
    if let Some(r) = body.split("runtime error:").nth(1) {
        return Err(format!("Overpass stopped partway: {}; try a smaller area", r.split('<').next().unwrap_or("").trim()));
    }
    // <count id="0"><tag k="nodes" v="12"/>…</count>, one an out statement.
    let mut c = Count::default();
    for (k, v) in body.split("<tag ").skip(1).filter_map(|t| Some((attr(t, "k")?, attr(t, "v")?.parse::<u64>().ok()?))) {
        match k.as_str() {
            "nodes" => c.nodes += v,
            "ways" => c.ways += v,
            "relations" => c.relations += v,
            _ => {}
        }
    }
    Ok(c)
}

/// `name="value"` in an element's text.
fn attr(element: &str, name: &str) -> Option<String> {
    let start = element.find(&format!("{name}=\""))? + name.len() + 2;
    let len = element[start..].find('"')?;
    Some(osm_xml::unescape(&element[start..start + len]))
}

/// How an instance is doing: how long it took to answer a query that
/// finds nothing, and when its data is from (seconds since 1970); or why
/// it didn't.
pub type Probe = Result<(std::time::Duration, Option<i64>), String>;

/// Try an instance ([`Probe`]); within 20 s.
pub fn probe(endpoint: &str) -> Probe {
    let agent: ureq::Agent = crate::http::config(std::time::Duration::from_secs(20)).timeout_global(Some(std::time::Duration::from_secs(20))).build().into();
    let started = std::time::Instant::now();
    let r = agent.post(endpoint).send_form([("data", "[out:xml][timeout:15];node(0,0,0.00001,0.00001);out meta;")]);
    let body = match r {
        Ok(mut r) => r.body_mut().with_config().limit(1 << 16).read_to_string().map_err(|e| e.to_string())?,
        Err(ureq::Error::Timeout(_)) => return Err("no answer in 20 s".into()),
        Err(ureq::Error::StatusCode(429 | 502 | 503 | 504)) => return Err("busy".into()),
        Err(e) => return Err(e.to_string()),
    };
    let took = started.elapsed();
    let base = body.split("<meta ").nth(1).and_then(|m| attr(m, "osm_base")).and_then(|t| mapache_core::timestamp::parse(&t));
    if !body.contains("<osm") {
        return Err("not an Overpass answer".into());
    }
    Ok((took, base))
}

/// An endpoint's host, to name it.
fn host(endpoint: &str) -> &str {
    endpoint.split("://").nth(1).unwrap_or(endpoint).split('/').next().unwrap_or(endpoint)
}

/// Why Overpass refused a query, from its answer (a page with a line
/// per problem: `<strong …>Error</strong>: line 1: parse error: …`).
fn rejected(page: &str) -> String {
    let reasons: Vec<String> = page
        .split("Error</strong>:")
        .skip(1)
        .map(|part| {
            let line = part.split("</p>").next().unwrap_or(part);
            // Without tags, as text.
            let mut text = String::new();
            let mut in_tag = false;
            for c in line.chars() {
                match c {
                    '<' => in_tag = true,
                    '>' => in_tag = false,
                    _ if !in_tag => text.push(c),
                    _ => {}
                }
            }
            osm_xml::unescape(text.split_whitespace().collect::<Vec<_>>().join(" ").as_str())
        })
        .filter(|r| !r.is_empty())
        .take(3)
        .collect();
    if reasons.is_empty() { "Overpass rejected the query (HTTP 400)".into() } else { format!("Overpass rejected the query: {}", reasons.join("; ")) }
}

/// Overpass reports errors met after it started answering (a timeout,
/// running out of memory) as `200 OK` with a `<remark> runtime error: …`
/// and whatever data it had: incomplete, so an error, and nothing of it
/// is kept (nor the area recorded as downloaded).
fn failed_partway((ds, stats): (DataSet, ReadStats)) -> Result<(DataSet, ReadStats), String> {
    match &stats.remark {
        Some(r) if r.contains("runtime error") => {
            let why = r.split_once("runtime error:").map_or(r.as_str(), |(_, w)| w).trim();
            Err(format!("Overpass stopped partway: {why}; try a smaller area"))
        }
        _ => Ok((ds, stats)),
    }
}

/// The same selection the OSM API's `/map` makes, for boxes: all nodes in
/// them, the ways using those nodes (complete, so they can be edited), and
/// the relations that contain any of them — as references only, without
/// pulling in their whole geometry (a city boundary or a bus route would
/// otherwise drag in hundreds of thousands of nodes).
fn map_like_query(boxes: &[BBox]) -> String {
    let nodes: String = boxes.iter().map(|b| format!("node({});", b.overpass())).collect();
    format!("[out:xml][timeout:300];({nodes})->.n;way(bn.n)->.w;(.w;>;)->.wn;(rel(bn.n);rel(bw.w);)->.r;(.n;.w;.wn;.r;);out meta;")
}

/// Everything in boxes, as the API's `/map` would give it box by box,
/// in one query; the boxes are recorded as the downloaded areas.
pub fn download_boxes(endpoint: &str, boxes: &[BBox], progress: &Arc<Progress>) -> Result<(DataSet, ReadStats), String> {
    if boxes.is_empty() {
        return Err("nothing to download".into());
    }
    let (mut ds, stats) = run(endpoint, &map_like_query(boxes), progress)?;
    ds.bounds = boxes.to_vec();
    Ok((ds, stats))
}

/// The result of an Overpass QL query (written by [`ql_for`] or checked
/// by it: `out meta`, XML). No download area is recorded: a query brings
/// matching objects, not everything there.
pub fn download_ql(endpoint: &str, ql: &str, progress: &Arc<Progress>) -> Result<(DataSet, ReadStats), String> {
    let (mut ds, stats) = run(endpoint, &resolve_places(ql)?, progress)?;
    ds.bounds.clear();
    Ok((ds, stats))
}

/// A query as Overpass QL to read or edit: search syntax turned into QL
/// with overpass-turbo's `{{bbox}}` for the area, or the text itself if
/// it already is QL.
pub fn ql_text(query: &str) -> Result<String, String> {
    let q = query.trim();
    if looks_ql(q) {
        return Ok(q.to_string());
    }
    let parsed = mapache_core::query::Query::parse(q)?;
    if parsed.asks_local() {
        return Err("modified and new are about edits in Mapache, not on the server; leave them out".into());
    }
    Ok(parsed.to_overpass("{{bbox}}"))
}

/// The Overpass QL to send for a query ([`ql_text`], `{{bbox}}` filled
/// in), refused when its answer couldn't be edited: an output other than
/// XML, or no `out meta` (objects without versions can't be uploaded).
pub fn ql_for(query: &str, bbox: &BBox) -> Result<String, String> {
    let q = ql_text(query)?;
    let c = bbox.center();
    let ql = q.replace("{{bbox}}", &bbox.overpass()).replace("{{center}}", &format!("{:.7},{:.7}", c.lat(), c.lon()));
    if let Some(shortcut) = shortcuts(&ql).find(|s| place_shortcut(s).is_none()) {
        let shortcut = ["{{", shortcut, "}}"].concat();
        return Err(format!("Mapache doesn't fill in {}; it fills in {}", shortcut, "{{bbox}}, {{center}}, {{geocodeArea:…}}, {{geocodeId:…}}, {{geocodeBbox:…}}, {{geocodeCoords:…}}"));
    }
    let compact: String = ql.chars().filter(|c| !c.is_whitespace()).collect();
    if compact.contains("[out:") && !compact.contains("[out:xml]") {
        return Err("Mapache reads Overpass's XML: write [out:xml] or leave the output format out".into());
    }
    let outs: Vec<Vec<&str>> = out_statements(&ql).collect();
    if outs.is_empty() {
        return Err("the query prints nothing: end it with out meta;".into());
    }
    if !outs.iter().all(|o| o.contains(&"meta")) {
        return Err("write out meta (not just out): without versions, objects can't be edited and uploaded".into());
    }
    Ok(ql)
}

/// The `{{…}}` shortcuts in a text, without their braces.
fn shortcuts(ql: &str) -> impl Iterator<Item = &str> {
    ql.split("{{").skip(1).map(|s| s.split("}}").next().unwrap_or(s))
}

/// overpass-turbo's shortcuts for a place by name, filled in from
/// Nominatim when sent: (kind, name), the kind being `geocodeArea`,
/// `geocodeId`, `geocodeBbox` or `geocodeCoords`.
fn place_shortcut(s: &str) -> Option<(&str, &str)> {
    let (kind, name) = s.split_once(':')?;
    ["geocodeArea", "geocodeId", "geocodeBbox", "geocodeCoords"].contains(&kind).then_some((kind, name.trim()))
}

/// `ql` with its place shortcuts filled in, as overpass-turbo does: the
/// place Nominatim finds first by that name (for an area, the first that
/// is one): `area(id:3600000000 + relation)` for `geocodeArea`,
/// `relation(id:…)` for `geocodeId`, `s,w,n,e` for `geocodeBbox`,
/// `lat,lon` for `geocodeCoords`. Asks Nominatim (blocks).
pub fn resolve_places(ql: &str) -> Result<String, String> {
    let mut out = ql.to_string();
    let wanted: Vec<String> = shortcuts(ql).filter(|s| place_shortcut(s).is_some()).map(str::to_string).collect();
    for shortcut in wanted {
        let (kind, name) = place_shortcut(&shortcut).unwrap();
        let places = crate::geocode::search(name)?;
        let id = |p: &crate::geocode::Place| p.osm.as_deref().and_then(|o| Some((o.chars().next()?, o[1..].parse::<u64>().ok()?)));
        let filled = match kind {
            "geocodeArea" => {
                // Overpass's areas: a relation's id + 3600000000, a way's + 2400000000.
                let area = places.iter().filter_map(id).find_map(|(t, n)| match t {
                    'r' => Some(3_600_000_000 + n),
                    'w' => Some(2_400_000_000 + n),
                    _ => None,
                });
                format!("area(id:{})", area.ok_or_else(|| format!("no area called {name} (Nominatim)"))?)
            }
            "geocodeId" => {
                let (t, n) = places.first().and_then(id).ok_or_else(|| format!("no place called {name} (Nominatim)"))?;
                format!("{}(id:{n})", match t {
                    'n' => "node",
                    'w' => "way",
                    _ => "relation",
                })
            }
            "geocodeBbox" => places.iter().find_map(|p| p.bbox).ok_or_else(|| format!("no place called {name} (Nominatim)"))?.overpass(),
            _ => {
                let at = places.first().ok_or_else(|| format!("no place called {name} (Nominatim)"))?.at;
                format!("{:.7},{:.7}", at.lat(), at.lon())
            }
        };
        out = out.replace(&format!("{{{{{shortcut}}}}}"), &filled);
    }
    Ok(out)
}

/// Whether the text is Overpass QL rather than search syntax: settings
/// first (`[out:xml]`), a `{{…}}` shortcut, an `out` statement, or a
/// statement starting with a type (`node[…]`, `way(…)`). A `;` alone
/// isn't enough: values have them (`cuisine=pizza;burger`).
pub fn looks_ql(q: &str) -> bool {
    const TYPES: &[&str] = &["node", "way", "rel", "relation", "nwr", "nw", "nr", "wr", "area"];
    let starts_statement = TYPES.iter().any(|t| q.strip_prefix(t).is_some_and(|rest| rest.starts_with(['[', '(', '.'])));
    q.starts_with('[') || q.starts_with('(') || q.contains("{{") || starts_statement || out_statements(q).next().is_some()
}

/// The words of each `out` statement (`out meta;`, `.r out meta qt;`),
/// set names left out.
fn out_statements(ql: &str) -> impl Iterator<Item = Vec<&str>> {
    ql.split(';').map(|s| s.split_whitespace().filter(|w| !w.starts_with('.')).collect::<Vec<_>>()).filter(|w| w.first() == Some(&"out"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A busy OpenGeofiction Overpass mustn't be followed by
    /// OpenStreetMap's instances (their data in an OpenGeofiction layer),
    /// nor theirs by it.
    #[test]
    fn opengeofiction_never_falls_back_to_openstreetmap() {
        assert!(fallbacks(OGF).is_empty());
        for (_, e) in PUBLIC {
            assert!(!fallbacks(e).iter().any(|f| f == OGF));
            assert!(!fallbacks(e).iter().any(|f| f == e));
        }
        assert_eq!(fallbacks("https://example.org/api/interpreter").len(), PUBLIC.len());
    }

    /// Overpass's answer when a query runs out of time: 200 OK, a
    /// remark, and the data it had.
    #[test]
    fn a_runtime_error_is_an_error() {
        let partial = r#"<?xml version="1.0" encoding="UTF-8"?>
<osm version="0.6" generator="Overpass API">
<note>The data included in this document is from www.openstreetmap.org.</note>
<meta osm_base="2026-11-23T10:00:00Z"/>
  <node id="1" lat="1" lon="2" version="1"/>
<remark> runtime error: Query timed out in &quot;query&quot; at line 1 after 301 seconds. </remark>
</osm>"#;
        let fine = r#"<osm version="0.6"><node id="1" lat="1" lon="2" version="1"/><remark> runtime remark: Timeout is 300 and maxsize is 536870912. </remark></osm>"#;
        let (server, h) = crate::upload::tests::fake_api(vec![(200, partial.into()), (200, fine.into())]);
        let endpoint = format!("{}/api/interpreter", server.web);
        let b = BBox::from_degrees(0.0, 1.0, 2.0, 3.0);
        let Err(e) = download_boxes(&endpoint, &[b], &Progress::new(0)) else { panic!("a timed-out answer was taken") };
        assert_eq!(e, r#"Overpass stopped partway: Query timed out in "query" at line 1 after 301 seconds.; try a smaller area"#);
        let (ds, stats) = download_boxes(&endpoint, &[b], &Progress::new(0)).unwrap();
        assert_eq!((stats.nodes, ds.bounds.len()), (1, 1), "a remark that isn't an error changes nothing");
        assert!(h.join().unwrap()[0].starts_with("POST /api/interpreter"));
    }

    /// A query Overpass can't parse: its reasons, and no other instance
    /// tried (each would refuse it the same).
    #[test]
    fn a_refused_query_says_why() {
        let page = r#"<!DOCTYPE html><html><body>
<p>The data included in this document is from www.openstreetmap.org.</p>
<p><strong style="color:#FF0000">Error</strong>: line 1: parse error: Unknown type &quot;nod&quot; </p>
<p><strong style="color:#FF0000">Error</strong>: line 1: parse error: An empty query is not allowed </p>
</body></html>"#;
        let (server, h) = crate::upload::tests::fake_api(vec![(400, page.into())]);
        let endpoint = format!("{}/api/interpreter", server.web);
        let Err(e) = download_ql(&endpoint, "nod(1);out meta;", &Progress::new(0)) else { panic!("a refused query was taken") };
        assert_eq!(e, r#"Overpass rejected the query: line 1: parse error: Unknown type "nod"; line 1: parse error: An empty query is not allowed"#);
        assert_eq!(h.join().unwrap().len(), 1);
        assert_eq!(rejected("<html>busy</html>"), "Overpass rejected the query (HTTP 400)");
    }

    #[test]
    fn search_syntax_or_overpass_ql() {
        let b = BBox::from_degrees(19.0, -99.0, 19.5, -98.5);
        // Search syntax, also with a ; in a value.
        let ql = ql_for("cuisine=pizza;burger", &b).unwrap();
        assert!(ql.contains(r#"  nwr["cuisine"="pizza;burger"](19.0000000,-99.0000000,19.5000000,-98.5000000);"#), "{ql}");
        assert!(ql_text("cuisine=pizza;burger").unwrap().contains(r#"nwr["cuisine"="pizza;burger"]({{bbox}});"#));
        // Generated QL, edited, is still good QL.
        let edited = ql_text("amenity=cafe").unwrap().replace("out meta;", "out meta qt;");
        assert_eq!(ql_for(&edited, &b).map(|_| ()), Ok(()));
        assert!(ql_for("amenity=cafe new", &b).unwrap_err().contains("modified and new"));
        // Overpass QL: {{bbox}} filled in, checked for an editable answer.
        assert_eq!(ql_for("node[amenity=cafe]({{bbox}});\nout meta;", &b).unwrap(), "node[amenity=cafe](19.0000000,-99.0000000,19.5000000,-98.5000000);\nout meta;");
        assert_eq!(ql_for("[timeout:60];way(123);(._;>;);.x out meta qt;", &b).map(|_| ()), Ok(()));
        for (bad, says) in [
            ("node[amenity=cafe]({{bbox}});out;", "out meta"),
            ("node[amenity=cafe]({{bbox}});out geom;", "out meta"),
            ("[out:json];node(1);out meta;", "[out:xml]"),
            ("node[amenity=cafe]({{bbox}});", "prints nothing"),
            ("node({{bbox}})[amenity];out meta;{{date}}", "doesn't fill in {{date}}"),
        ] {
            let e = ql_for(bad, &b).unwrap_err();
            assert!(e.contains(says), "{bad}: {e}");
        }
        assert_eq!(ql_for("[out:xml];node(1);out meta;", &b).map(|_| ()), Ok(()));
        // overpass-turbo's shortcuts: the centre now, places when sent.
        assert_eq!(ql_for("node(around:100,{{center}});out meta;", &b).unwrap(), "node(around:100,19.2500000,-98.7500000);out meta;");
        let q = ql_for("{{geocodeArea:Ciudad de México}}->.a;node(area.a)[shop];out meta;", &b).unwrap();
        assert!(q.contains("{{geocodeArea:Ciudad de México}}"), "{q}");
        assert_eq!(resolve_places("node(1);out meta;").unwrap(), "node(1);out meta;", "nothing to look up: no request");
    }

    #[test]
    fn the_chosen_instance_is_asked_first() {
        set_endpoint("ftp://example.org/api/interpreter");
        assert_eq!(endpoint(), PUBLIC[0].1, "not an address: the default");
        set_endpoint(" https://overpass.example.org/api/interpreter ");
        assert_eq!(endpoint(), "https://overpass.example.org/api/interpreter");
        assert_eq!(host(&endpoint()), "overpass.example.org");
        set_endpoint("");
        assert_eq!(endpoint(), PUBLIC[0].1);
    }

    /// Against real services: an instance's state, a count, and a place
    /// by name (Nominatim).
    #[test]
    #[ignore]
    fn live_overpass_count_probe_and_places() {
        // The first public instance that answers.
        let (ep, took, base) = PUBLIC.iter().find_map(|(_, e)| probe(e).ok().map(|(t, b)| (*e, t, b))).expect("no public instance answers");
        assert!(base.is_some(), "its data's date");
        eprintln!("{ep}: {took:?}, data from {:?}", base.map(mapache_core::timestamp::format));
        let b = BBox::from_degrees(19.43, -99.14, 19.44, -99.13);
        let c = count(ep, &ql_for("amenity=cafe", &b).unwrap(), &Progress::new(0)).unwrap();
        assert!(c.nodes > 0, "{c:?}");
        let q = resolve_places("{{geocodeArea:Zócalo, Ciudad de México}}->.a;{{geocodeArea:Ciudad de México}}->.b;").unwrap();
        assert!(q.contains("area(id:36"), "{q}");
    }

    /// Tests that turn the fallback off, one at a time (they mustn't reach
    /// the real public instances).
    static ALONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// Told not to, a busy instance isn't followed by the public ones.
    #[test]
    fn without_fallback_only_the_chosen_instance_is_asked() {
        let _one = ALONE.lock().unwrap_or_else(|e| e.into_inner());
        let (server, h) = crate::upload::tests::fake_api(vec![(503, String::new())]);
        let endpoint = format!("{}/api/interpreter", server.web);
        set_fallback(false);
        let r = download_ql(&endpoint, "node(1);out meta;", &Progress::new(0));
        set_fallback(true);
        assert_eq!(r.map(|_| ()), Err("Overpass is unavailable right now (HTTP 503); try again later".to_string()));
        assert_eq!(h.join().unwrap().len(), 1);
    }

    /// After a 429 the instance is left alone for a while.
    #[test]
    fn an_instance_that_says_wait_is_left_alone() {
        let _one = ALONE.lock().unwrap_or_else(|e| e.into_inner());
        let (server, h) = crate::upload::tests::fake_api(vec![(429, String::new())]);
        let endpoint = format!("{}/api/interpreter", server.web);
        set_fallback(false);
        let first = download_ql(&endpoint, "node(1);out meta;", &Progress::new(0)).map(|_| ());
        let again = download_ql(&endpoint, "node(1);out meta;", &Progress::new(0)).map(|_| ());
        set_fallback(true);
        assert!(first.unwrap_err().contains("too many requests"));
        let e = again.unwrap_err();
        assert!(e.contains("asked to wait") && e.contains("try again in"), "{e}");
        assert_eq!(h.join().unwrap().len(), 1, "not asked the second time");
    }
}
