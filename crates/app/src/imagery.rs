//! Background imagery: slippy-map tiles (TMS/XYZ) under the data.
//!
//! Tiles are fetched by a small pool of worker threads, decoded there and
//! uploaded as egui textures. While a tile loads, the closest loaded parent
//! tile is stretched in its place. Memory is bounded by an LRU cap.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};

use eframe::egui::{self, ColorImage, Pos2, Rect, RichText, TextureHandle};
use mapache_core::{BBox, EastNorth, LatLon};
use crate::i18n::{tr, trf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceKind {
    /// Slippy-map tiles: `{zoom}`/`{z}`, `{x}`, `{y}`, `{-y}`, `{switch:a,b}`.
    Tms,
    /// WMS in Web Mercator: `{proj}`, `{bbox}`, `{width}`, `{height}`.
    Wms,
    /// Bing Maps: its tile address comes from its metadata service (with
    /// a key); once asked, a Tms source with `{quadkey}`.
    Bing,
}

/// An imagery source: built in, or from the editor-layer-index catalog
/// (only sources whose terms allow use in OSM editors are listed there).
#[derive(Clone, Debug)]
pub struct Source {
    pub id: String,
    pub name: String,
    pub url: String,
    pub kind: SourceKind,
    pub min_zoom: u8,
    pub max_zoom: u8,
    pub attribution: String,
    /// photo, historicphoto, map, osmbasedmap, elevation, other…
    pub category: String,
    pub best: bool,
    /// Coverage; None = worldwide.
    pub bbox: Option<BBox>,
    rings: Vec<Vec<LatLon>>,
    /// Needs a key from this provider ("bing", "mapbox"…) to be shown:
    /// the address has `{apikey}`, or it's Bing.
    pub needs_key: Option<String>,
    /// HTTP headers sent with each tile request (a `Referer` some servers
    /// want).
    pub headers: Vec<(String, String)>,
    /// A WMS served in another projection than Web Mercator: its code (as
    /// the URL writes it) and the system; tiles come back reprojected.
    pub crs: Option<(String, Arc<mapache_io::proj::Crs>)>,
}

/// Providers whose imagery needs a key of the user's, with where to get
/// one (Settings → Map lists them).
pub const KEY_PROVIDERS: &[(&str, &str, &str)] = &[
    ("mapbox", "Mapbox access token", "https://account.mapbox.com/access-tokens/"),
    ("bing", "Bing Maps key", "https://www.bingmapsportal.com/"),
    ("thunderforest", "Thunderforest API key", "https://manage.thunderforest.com/"),
    // Create an Azure Maps account there; its key is under Authentication.
    ("azure", "Azure Maps key", "https://portal.azure.com/#create/Microsoft.Maps"),
];

/// Imagery with a key of the user's that the editor-layer-index doesn't
/// list: Azure Maps (its aerial photos and road map), added to the catalog.
fn keyed_sources() -> Vec<Source> {
    let azure = |id: &str, name: &str, tileset: &str, max_zoom: u8, category: &str| {
        let url = format!("https://atlas.microsoft.com/map/tile?api-version=2024-04-01&tilesetId={tileset}&zoom={{zoom}}&x={{x}}&y={{y}}&tileSize=256&subscription-key={{apikey}}");
        Source { needs_key: Some("azure".into()), ..Source::simple(id, name, &url, max_zoom, "© Microsoft", category) }
    };
    vec![azure("AzureMapsImagery", "Azure Maps Imagery", "microsoft.imagery", 19, "photo"), azure("AzureMapsRoad", "Azure Maps Road", "microsoft.base.road", 22, "map")]
}

/// The provider whose key an address with `{apikey}` takes: only its own
/// domain or a subdomain of it (`mapbox.com.example.net` gets no key).
fn key_provider(url: &str) -> String {
    let authority = url.split("://").nth(1).unwrap_or(url).split(['/', '?', '#']).next().unwrap_or("");
    // Without user info and port.
    let host = authority.rsplit('@').next().unwrap_or("");
    let host = match host.rsplit_once(':') {
        Some((h, port)) if port.chars().all(|c| c.is_ascii_digit()) => h,
        _ => host,
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    for (id, _, _) in KEY_PROVIDERS {
        let domain = format!("{id}.com");
        if host == domain || host.ends_with(&format!(".{domain}")) {
            return id.to_string();
        }
    }
    host.trim_start_matches(|c| c != '.').trim_start_matches('.').to_string()
}

/// An address as JOSM writes imagery (`tms[22]:https://…`,
/// `wms:https://…`) or plain: the address, whether it's WMS, and the
/// highest zoom when it says.
pub fn parse_address(text: &str) -> (String, bool, Option<u8>) {
    let t = text.trim();
    for (prefix, wms) in [("tms", false), ("wms", true)] {
        if let Some(rest) = t.strip_prefix(prefix) {
            let (zoom, rest) = match rest.strip_prefix('[').and_then(|r| r.split_once("]:")) {
                Some((z, r)) => (z.rsplit(',').next().and_then(|z| z.trim().parse().ok()), r),
                None => match rest.strip_prefix(':') {
                    Some(r) => (None, r),
                    None => continue,
                },
            };
            return (rest.trim().to_string(), wms, zoom);
        }
    }
    let wms = t.contains("{bbox}") || t.to_ascii_lowercase().contains("service=wms");
    (t.to_string(), wms, None)
}

/// Why an address can't be used as imagery, if it can't.
pub fn address_problem(url: &str, wms: bool) -> Option<&'static str> {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Some("The address starts with https://");
    }
    if wms {
        if !url.contains("{bbox}") {
            return Some("A WMS address has {bbox} (and {width}, {height})");
        }
        wms_crs(url, &[]).is_err().then_some("Mapache can't reproject from this WMS's projection (SRS/CRS): try EPSG:3857, EPSG:4326 or a UTM zone")
    } else {
        let xyz = (url.contains("{z}") || url.contains("{zoom}")) && url.contains("{x}") && (url.contains("{y}") || url.contains("{-y}"));
        (!xyz && !url.contains("{quadkey}")).then_some("A tile address has {zoom}, {x} and {y} (or {quadkey})")
    }
}

impl Source {
    /// Imagery the user added by its address.
    pub fn custom(c: &mapache_editor::config::CustomImagery) -> Source {
        let mut s = Source::simple(&format!("custom:{}", c.url), &c.name, &c.url, c.max_zoom.min(24), "", "other");
        if c.wms {
            s.kind = SourceKind::Wms;
            s.crs = wms_crs(&c.url, &[]).unwrap_or(None);
        }
        s.headers = c.headers.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        s
    }

    /// A source another program asked for (remote control's imagery).
    pub fn remote(name: &str, url: &str, wms: bool) -> Source {
        let mut s = Source::simple(&format!("remote:{url}"), name, url, 22, "", "other");
        if wms {
            s.kind = SourceKind::Wms;
            s.crs = wms_crs(url, &[]).unwrap_or(None);
        }
        s
    }

    fn simple(id: &str, name: &str, url: &str, max_zoom: u8, attribution: &str, category: &str) -> Source {
        Source {
            id: id.into(),
            name: name.into(),
            url: url.into(),
            kind: SourceKind::Tms,
            min_zoom: 0,
            max_zoom,
            attribution: attribution.into(),
            category: category.into(),
            best: false,
            bbox: None,
            rings: Vec::new(),
            needs_key: None,
            headers: Vec::new(),
            crs: None,
        }
    }

    /// This source with the user's key in its address.
    fn with_key(&self, key: &str) -> Source {
        Source { url: self.url.replace("{apikey}", key), needs_key: None, ..self.clone() }
    }

    /// Whether the source covers a point (even-odd over all rings).
    pub fn covers(&self, p: LatLon) -> bool {
        let Some(b) = self.bbox else { return true };
        if !b.contains(p) {
            return false;
        }
        let (x, y) = (p.lon(), p.lat());
        let mut inside = false;
        for ring in &self.rings {
            let mut j = ring.len().wrapping_sub(1);
            for i in 0..ring.len() {
                let (xi, yi, xj, yj) = (ring[i].lon(), ring[i].lat(), ring[j].lon(), ring[j].lat());
                if (yi > y) != (yj > y) && x < (xj - xi) * (y - yi) / (yj - yi) + xi {
                    inside = !inside;
                }
                j = i;
            }
        }
        inside
    }

    fn key(&self) -> u64 {
        crate::cache::hash_of(&(&self.id, &self.url))
    }

    pub fn tile_url(&self, z: u8, x: u32, y: u32) -> String {
        let n = 1u32 << z;
        let mut u = self.url.clone();
        // {switch:a,b,c}: spread requests over mirrors.
        if let Some(i) = u.find("{switch:") {
            if let Some(j) = u[i..].find('}') {
                let opts: Vec<&str> = u[i + 8..i + j].split(',').collect();
                let pick = opts[((x + y) as usize) % opts.len().max(1)].to_string();
                u.replace_range(i..i + j + 1, &pick);
            }
        }
        match self.kind {
            SourceKind::Tms | SourceKind::Bing => u
                .replace("{quadkey}", &quadkey(z, x, y))
                .replace("{zoom}", &z.to_string())
                .replace("{z}", &z.to_string())
                .replace("{x}", &x.to_string())
                .replace("{-y}", &(n - 1 - y).to_string())
                .replace("{y}", &y.to_string()),
            SourceKind::Wms => {
                let (nw, se) = (tile_en(x as f64, y as f64, z), tile_en((x + 1) as f64, (y + 1) as f64, z));
                let (minx, maxx, miny, maxy) = (nw.x, se.x, se.y, nw.y);
                match self.warp(z, x, y) {
                    // Another projection: the tile's extent in it, in the
                    // axis order the server reads (WMS 1.3.0 puts latitude
                    // first for geographic systems).
                    Some(w) => {
                        let [a, b, c, d] = w.bbox;
                        let bbox = if self.lat_first() { format!("{b:.9},{a:.9},{d:.9},{c:.9}") } else if matches!(*w.crs, mapache_io::proj::Crs::Geographic) { format!("{a:.9},{b:.9},{c:.9},{d:.9}") } else { format!("{a:.3},{b:.3},{c:.3},{d:.3}") };
                        let code = self.crs.as_ref().map(|c| c.0.clone()).unwrap_or_default();
                        u.replace("{proj}", &code).replace("{width}", "256").replace("{height}", "256").replace("{bbox}", &bbox)
                    }
                    None => u
                        .replace("{proj}", "EPSG:3857")
                        .replace("{width}", "256")
                        .replace("{height}", "256")
                        .replace("{bbox}", &format!("{minx:.3},{miny:.3},{maxx:.3},{maxy:.3}")),
                }
            }
        }
    }
}

impl Source {
    /// WMS 1.3.0 with a geographic EPSG system: the box is lat, lon.
    fn lat_first(&self) -> bool {
        let Some((code, crs)) = &self.crs else { return false };
        matches!(**crs, mapache_io::proj::Crs::Geographic) && code.to_ascii_uppercase().starts_with("EPSG:") && self.url.to_ascii_uppercase().contains("VERSION=1.3")
    }

    /// For a WMS in another projection: tile (z, x, y)'s extent in it
    /// (from points along its edges), to ask for and to reproject from.
    pub fn warp(&self, z: u8, x: u32, y: u32) -> Option<Warp> {
        let (_, crs) = self.crs.as_ref()?;
        let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
        const STEPS: usize = 8;
        for i in 0..=STEPS {
            let t = i as f64 / STEPS as f64;
            for (ex, ey) in [(t, 0.0), (t, 1.0), (0.0, t), (1.0, t)] {
                let (lat, lon) = mapache_core::geo::unproject(tile_en(x as f64 + ex, y as f64 + ey, z));
                let (sx, sy) = crs.from_latlon(lat, lon);
                b = [b[0].min(sx), b[1].min(sy), b[2].max(sx), b[3].max(sy)];
            }
        }
        Some(Warp { crs: crs.clone(), bbox: b, z, x, y })
    }
}

/// How to turn a WMS image in another projection into a Web Mercator
/// tile: the system, the extent asked for (minx, miny, maxx, maxy), and
/// the tile.
#[derive(Clone)]
pub struct Warp {
    crs: Arc<mapache_io::proj::Crs>,
    bbox: [f64; 4],
    z: u8,
    x: u32,
    y: u32,
}

impl Warp {
    /// Each pixel of the 256 × 256 tile from where it falls in `img`
    /// (bilinear); outside it, transparent.
    fn apply(&self, img: &image::RgbaImage) -> ColorImage {
        const SIZE: usize = 256;
        let (w, h) = (img.width() as f64, img.height() as f64);
        let [minx, miny, maxx, maxy] = self.bbox;
        let mut out = vec![0u8; SIZE * SIZE * 4];
        let px = |u: i64, v: i64| -> [f64; 4] {
            let p = img.get_pixel(u.clamp(0, w as i64 - 1) as u32, v.clamp(0, h as i64 - 1) as u32).0;
            [p[0] as f64, p[1] as f64, p[2] as f64, p[3] as f64]
        };
        for j in 0..SIZE {
            for i in 0..SIZE {
                let e = tile_en(self.x as f64 + (i as f64 + 0.5) / SIZE as f64, self.y as f64 + (j as f64 + 0.5) / SIZE as f64, self.z);
                let (lat, lon) = mapache_core::geo::unproject(e);
                let (sx, sy) = self.crs.from_latlon(lat, lon);
                let u = (sx - minx) / (maxx - minx) * w - 0.5;
                let v = (maxy - sy) / (maxy - miny) * h - 0.5;
                if !(-0.5..=w - 0.5).contains(&u) || !(-0.5..=h - 0.5).contains(&v) {
                    continue;
                }
                let (u0, v0) = (u.floor() as i64, v.floor() as i64);
                let (fu, fv) = (u - u0 as f64, v - v0 as f64);
                let (a, b, c, d) = (px(u0, v0), px(u0 + 1, v0), px(u0, v0 + 1), px(u0 + 1, v0 + 1));
                let k = (j * SIZE + i) * 4;
                for ch in 0..4 {
                    let top = a[ch] * (1.0 - fu) + b[ch] * fu;
                    let bottom = c[ch] * (1.0 - fu) + d[ch] * fu;
                    out[k + ch] = (top * (1.0 - fv) + bottom * fv).round() as u8;
                }
            }
        }
        ColorImage::from_rgba_unmultiplied([SIZE, SIZE], &out)
    }
}

/// The projection to ask a WMS for: the one written in its address
/// (SRS=/CRS=), else Web Mercator when offered (None: no reprojection),
/// else the first offered that Mapache reprojects from. Err: none fits.
fn wms_crs(url: &str, offered: &[String]) -> Result<Option<(String, Arc<mapache_io::proj::Crs>)>, ()> {
    let mercator = |c: &str| matches!(mapache_io::proj::from_epsg(c), Some(mapache_io::proj::Crs::WebMercator));
    let upper = url.to_ascii_uppercase();
    let written = ["SRS=", "CRS="].iter().find_map(|k| {
        let i = upper.find(k)?;
        let v: String = url[i + k.len()..].chars().take_while(|c| *c != '&').collect();
        (!v.contains('{')).then_some(v)
    });
    if let Some(code) = written {
        let code = code.replace("%3A", ":").replace("%3a", ":");
        return match mapache_io::proj::from_epsg(&code) {
            _ if mercator(&code) => Ok(None),
            Some(c) => Ok(Some((code, Arc::new(c)))),
            None => Err(()),
        };
    }
    if offered.is_empty() || offered.iter().any(|c| mercator(c)) {
        return Ok(None);
    }
    // Geographic first (no distortion of its own), then the rest.
    let mut sorted: Vec<&String> = offered.iter().collect();
    sorted.sort_by_key(|c| !matches!(mapache_io::proj::from_epsg(c), Some(mapache_io::proj::Crs::Geographic)));
    sorted.into_iter().find_map(|c| mapache_io::proj::from_epsg(c).map(|crs| Some((c.clone(), Arc::new(crs))))).ok_or(())
}

/// An imagery source as a session keeps it (no coverage; the user's keys
/// left out of its address as `{apikey}`).
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct SourceEntry {
    pub id: String,
    pub name: String,
    pub url: String,
    pub kind: String,
    pub min_zoom: u8,
    pub max_zoom: u8,
    #[serde(default)]
    pub attribution: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub headers: Vec<(String, String)>,
    /// The projection asked of a WMS (EPSG code), if not Web Mercator.
    #[serde(default)]
    pub crs: Option<String>,
}

impl Source {
    /// For a session file, with the user's `keys` taken out of the address.
    pub fn entry(&self, keys: &std::collections::BTreeMap<String, String>) -> SourceEntry {
        let mut url = self.url.clone();
        for k in keys.values().filter(|k| k.len() >= 8) {
            url = url.replace(k.as_str(), "{apikey}");
        }
        SourceEntry {
            id: self.id.clone(),
            name: self.name.clone(),
            url,
            kind: match self.kind {
                SourceKind::Tms => "tms",
                SourceKind::Wms => "wms",
                SourceKind::Bing => "bing",
            }
            .into(),
            min_zoom: self.min_zoom,
            max_zoom: self.max_zoom,
            attribution: self.attribution.clone(),
            category: self.category.clone(),
            headers: self.headers.clone(),
            crs: self.crs.as_ref().map(|c| c.0.clone()),
        }
    }

    /// Back from a session file, the user's key put back in its address;
    /// Err when the key is missing or the projection unknown.
    pub fn from_entry(e: &SourceEntry, keys: &std::collections::BTreeMap<String, String>) -> Result<Source, String> {
        let mut s = Source::simple(&e.id, &e.name, &e.url, e.max_zoom, &e.attribution, &e.category);
        s.min_zoom = e.min_zoom;
        s.kind = match e.kind.as_str() {
            "wms" => SourceKind::Wms,
            "bing" => SourceKind::Bing,
            _ => SourceKind::Tms,
        };
        s.headers = e.headers.clone();
        if let Some(code) = &e.crs {
            let crs = mapache_io::proj::from_epsg(code).ok_or_else(|| format!("{}: projection {code} unknown", e.name))?;
            s.crs = Some((code.clone(), Arc::new(crs)));
        }
        if s.url.contains("{apikey}") {
            let provider = key_provider(&s.url);
            match keys.get(&provider).filter(|k| !k.trim().is_empty()) {
                Some(k) => s = s.with_key(k),
                None => return Err(format!("{}: needs your {provider} key (Settings → Map)", e.name)),
            }
        }
        Ok(s)
    }
}

/// Bing's tile name: the tile's path from the top, one digit per zoom.
fn quadkey(z: u8, x: u32, y: u32) -> String {
    (1..=z)
        .rev()
        .map(|i| {
            let m = 1u32 << (i - 1);
            char::from(b'0' + u8::from(x & m != 0) + 2 * u8::from(y & m != 0))
        })
        .collect()
}

const BING_METADATA: &str = "https://dev.virtualearth.net/REST/v1/Imagery/Metadata/Aerial?include=ImageryProviders&uriScheme=https&key=";

/// Bing's metadata answer: its tile address (`{quadkey}`, mirrors as
/// `{switch:…}`) and highest zoom.
pub fn parse_bing_metadata(json: &str) -> Result<(String, u8), String> {
    let v: serde_json::Value = serde_json::from_str(json).map_err(|e| format!("Bing: {e}"))?;
    let r = &v["resourceSets"][0]["resources"][0];
    let url = r["imageUrl"].as_str().ok_or_else(|| {
        let why = v["errorDetails"][0].as_str().or(v["statusDescription"].as_str()).unwrap_or("no tile address");
        format!("Bing: {why}")
    })?;
    let subs: Vec<&str> = r["imageUrlSubdomains"].as_array().into_iter().flatten().filter_map(|s| s.as_str()).collect();
    let url = if subs.is_empty() { url.to_string() } else { url.replace("{subdomain}", &format!("{{switch:{}}}", subs.join(","))) };
    let max = r["zoomMax"].as_u64().unwrap_or(21).min(22) as u8;
    Ok((url.replace("http://", "https://"), max))
}

/// Bing with the user's key: ask its metadata service where its tiles are.
fn bing_source(base: &Source, key: &str) -> Result<Source, String> {
    let mut r = mapache_io::http::agent().get(&format!("{BING_METADATA}{key}"))
        .config()
        .http_status_as_error(false)
        .build()
        .call()
        .map_err(|e| format!("Bing: {e}"))?;
    let body = r.body_mut().read_to_string().map_err(|e| format!("Bing: {e}"))?;
    let (url, max_zoom) = parse_bing_metadata(&body)?;
    Ok(Source { url, kind: SourceKind::Tms, max_zoom, needs_key: None, attribution: "© Microsoft".into(), ..base.clone() })
}

/// Built-in sources (always available, also offline from the catalog).
pub fn builtin() -> Vec<Arc<Source>> {
    vec![
        Arc::new(Source::simple("osm-carto", "OpenStreetMap Carto", "https://tile.openstreetmap.org/{z}/{x}/{y}.png", 19, "© OpenStreetMap contributors", "osmbasedmap")),
        Arc::new(Source::simple(
            "EsriWorldImagery",
            "Esri World Imagery",
            "https://server.arcgisonline.com/ArcGIS/rest/services/World_Imagery/MapServer/tile/{z}/{y}/{x}",
            19,
            "Esri, Maxar, Earthstar Geographics, and the GIS User Community",
            "photo",
        )),
        // OpenGeofiction's own maps of its fictional world (nothing of
        // Earth's there, nor of it on Earth's maps). Its tile servers
        // limit each address to a few thousand tiles in ten minutes:
        // plenty to map with, not to sweep the world.
        Arc::new(Source::simple("ogf-carto", "OpenGeofiction Carto", "https://tile.opengeofiction.net/ogf-carto/{z}/{x}/{y}.png", 19, OGF_ATTRIBUTION, "osmbasedmap")),
        Arc::new(Source::simple("ogf-topo", "OpenGeofiction Topo", "https://tile.opengeofiction.net/ttopo/{z}/{x}/{y}.png", 19, OGF_ATTRIBUTION, "osmbasedmap")),
        Arc::new(Source::simple("ogf-cyclogf", "OpenGeofiction CyclOGF", "https://tiles06.opengeofiction.net/cyclogf/{z}/{x}/{y}.png", 19, OGF_ATTRIBUTION, "osmbasedmap")),
    ]
}

/// What OpenGeofiction's tiles credit.
const OGF_ATTRIBUTION: &str = "© OpenGeofiction contributors";

pub const CATALOG_URL: &str = "https://osmlab.github.io/editor-layer-index/imagery.geojson";

/// Parse editor-layer-index's imagery.geojson.
pub fn parse_catalog(json: &str) -> Result<Vec<Source>, String> {
    let v: serde_json::Value = serde_json::from_str(json).map_err(|e| format!("imagery catalog: {e}"))?;
    let num = |x: &serde_json::Value| x.as_u64().or_else(|| x.as_str().and_then(|s| s.parse().ok()));
    let mut out = Vec::new();
    for f in v["features"].as_array().ok_or("imagery catalog: no features")? {
        let p = &f["properties"];
        let url = p["url"].as_str().unwrap_or("");
        if url.is_empty() {
            continue;
        }
        let mut needs_key = url.contains("{apikey}").then(|| key_provider(url));
        let kind = match p["type"].as_str() {
            Some("tms" | "wmts") => SourceKind::Tms,
            Some("bing") => {
                needs_key = Some("bing".into());
                SourceKind::Bing
            }
            Some("wms") => SourceKind::Wms,
            _ => continue, // wms_endpoint (needs layer picking)
        };
        // A WMS in a projection Mapache can reproject from (Web Mercator
        // when offered), else left out.
        let offered: Vec<String> = p["available_projections"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(str::to_string)).collect();
        let crs = match kind {
            SourceKind::Wms => match wms_crs(url, &offered) {
                Ok(c) => c,
                Err(()) => continue,
            },
            _ => None,
        };
        let mut rings: Vec<Vec<LatLon>> = Vec::new();
        let ring = |r: &serde_json::Value| -> Vec<LatLon> {
            r.as_array().into_iter().flatten().filter_map(|pt| Some(LatLon::from_degrees(pt[1].as_f64()?, pt[0].as_f64()?))).collect()
        };
        match f["geometry"]["type"].as_str() {
            Some("Polygon") => rings.extend(f["geometry"]["coordinates"].as_array().into_iter().flatten().map(ring)),
            Some("MultiPolygon") => {
                for poly in f["geometry"]["coordinates"].as_array().into_iter().flatten() {
                    rings.extend(poly.as_array().into_iter().flatten().map(ring));
                }
            }
            _ => {}
        }
        let bbox = (!rings.is_empty()).then(|| {
            let mut b = BBox::EMPTY;
            rings.iter().flatten().for_each(|&p| b.extend(p));
            b
        });
        out.push(Source {
            id: p["id"].as_str().unwrap_or(url).to_string(),
            name: p["name"].as_str().unwrap_or("Unnamed").to_string(),
            url: url.to_string(),
            kind,
            min_zoom: num(&p["min_zoom"]).unwrap_or(0).min(24) as u8,
            max_zoom: num(&p["max_zoom"]).unwrap_or(20).min(24) as u8,
            attribution: p["attribution"]["text"].as_str().unwrap_or("").to_string(),
            category: p["category"].as_str().unwrap_or("other").to_string(),
            best: p["best"].as_bool().unwrap_or(false) || p["best"].as_str() == Some("True"),
            bbox,
            rings,
            needs_key,
            headers: Vec::new(),
            crs,
        });
    }
    Ok(out)
}

use mapache_editor::config::cache_dir;

/// The catalog (the editor-layer-index's, and the keyed sources it lacks).
fn load_catalog() -> Result<Vec<Source>, String> {
    let mut v = load_index()?;
    v.extend(keyed_sources());
    Ok(v)
}

/// The editor-layer-index, from the disk cache when it's under a week old.
fn load_index() -> Result<Vec<Source>, String> {
    let path = cache_dir().map(|d| d.join("imagery.geojson"));
    let fresh = path.as_deref().and_then(mapache_io::atomic::age).is_some_and(|age| age.as_secs() < 7 * 86400);
    if let (true, Some(p)) = (fresh, &path) {
        if let Ok(s) = std::fs::read_to_string(p) {
            if let Ok(v) = parse_catalog(&s) {
                return Ok(v);
            }
        }
    }
    let downloaded = mapache_io::http::get_text_with(mapache_io::http::agent(), CATALOG_URL, 64 << 20, "imagery catalog");
    match downloaded {
        Ok(s) => {
            let v = parse_catalog(&s)?;
            if let Some(p) = &path {
                mapache_io::atomic::write_cache(p, s.as_bytes());
            }
            Ok(v)
        }
        // Offline: an old cache beats nothing.
        Err(e) => path.and_then(|p| std::fs::read_to_string(p).ok()).map(|s| parse_catalog(&s)).unwrap_or(Err(e)),
    }
}

use mapache_core::geo::{tile_en, tile_xy};
const MAX_TEXTURES: usize = 600;
const MAX_IN_FLIGHT: usize = 12;
const WORKERS: usize = 4;

type Key = (u64, u8, u32, u32);
/// Tiles kept on disk at most (oldest go first).
const DISK_CACHE_BYTES: u64 = 1 << 30;

enum Tile {
    Loading,
    Ready(TextureHandle),
    /// The source has nothing there: stays empty.
    Empty,
    /// The request failed (network, server): asked again once its source's
    /// wait is over.
    Failed,
}

/// Tiles with an answer (picture, empty, failed), least recently seen
/// first: each key once, moved to the back whenever it's drawn.
#[derive(Default)]
struct Lru {
    clock: u64,
    seen: HashMap<Key, u64>,
    order: BTreeMap<u64, Key>,
}

impl Lru {
    fn touch(&mut self, key: Key) {
        self.clock += 1;
        if let Some(old) = self.seen.insert(key, self.clock) {
            self.order.remove(&old);
        }
        self.order.insert(self.clock, key);
    }

    fn remove(&mut self, key: &Key) {
        if let Some(t) = self.seen.remove(key) {
            self.order.remove(&t);
        }
    }

    fn pop_oldest(&mut self) -> Option<Key> {
        let (_, key) = self.order.pop_first()?;
        self.seen.remove(&key);
        Some(key)
    }

    fn len(&self) -> usize {
        self.seen.len()
    }
}

/// How long a source waits after a failure before tiles are asked of it
/// again (doubled with each failure in a row).
const RETRY_AFTER: std::time::Duration = std::time::Duration::from_secs(20);

struct Job {
    key: Key,
    url: String,
    headers: Vec<(String, String)>,
    cache: Option<PathBuf>,
    /// Reproject the image into the tile (a WMS in another projection).
    warp: Option<Warp>,
}

/// A background layer: one imagery source, drawn under the data.
pub struct ImageryLayer {
    pub source: Arc<Source>,
    pub name: String,
    pub visible: bool,
    pub opacity: f32,
    /// Shift in meters (east, north), to line the imagery up with GPS
    /// traces or other sources.
    pub offset: [f64; 2],
}

type CatalogResult = Result<Arc<Vec<Arc<Source>>>, String>;

/// The catalog browser window's state.
#[derive(Default)]
pub struct Browser {
    pub open: bool,
    search: String,
    category: Option<&'static str>,
    /// Why the last source couldn't be added (a key missing).
    note: Option<String>,
}

/// The offsets others measured, for one imagery layer.
struct OffsetsWindow {
    layer: usize,
    /// The imagery as the database names it.
    imagery: String,
    at: LatLon,
    list: Option<Result<Vec<mapache_io::offsets::Offset>, String>>,
    rx: Option<crate::loader::Pending<Result<Vec<mapache_io::offsets::Offset>, String>>>,
}

/// The "imagery from an address" window's state.
pub struct AddressForm {
    pub open: bool,
    name: String,
    url: String,
    wms: bool,
    max_zoom: u8,
    /// HTTP headers, one `key = value` per line.
    headers: String,
    /// Editing the saved source at this position (else adding one).
    editing: Option<usize>,
}

impl Default for AddressForm {
    fn default() -> Self {
        AddressForm { open: false, name: String::new(), url: String::new(), wms: false, max_zoom: 22, headers: String::new(), editing: None }
    }
}

impl AddressForm {
    /// The form filled with a saved source, to change it.
    fn editing(c: &mapache_editor::config::CustomImagery, i: usize) -> Self {
        AddressForm {
            open: true,
            name: c.name.clone(),
            url: c.url.clone(),
            wms: c.wms,
            max_zoom: c.max_zoom,
            headers: c.headers.iter().map(|(k, v)| format!("{k} = {v}")).collect::<Vec<_>>().join("\n"),
            editing: Some(i),
        }
    }
}

/// A tile Bing (or another) says it has no imagery for: not an error.
const NO_TILE: &str = "no-tile";
/// A tile left out of view before its turn came: not asked for.
const SKIPPED: &str = "skipped";
const CONNECT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
/// The most a tile takes, answer and all.
const TILE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// A worker's job: the tile, unless it went out of view meanwhile. Never
/// panics (a bad picture is an error like any other).
fn run_job(agent: &ureq::Agent, job: &Job, unwanted: &Mutex<HashSet<Key>>) -> Result<ColorImage, String> {
    if unwanted.lock().unwrap_or_else(|e| e.into_inner()).remove(&job.key) {
        return Err(SKIPPED.into());
    }
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| fetch(agent, &job.url, &job.headers, job.cache.as_deref(), job.warp.as_ref())))
        .unwrap_or_else(|_| Err("imagery: the tile could not be read".into()))
}

pub struct Imagery {
    /// Bottom to top.
    pub layers: Vec<ImageryLayer>,
    tiles: HashMap<Key, Tile>,
    lru: Lru,
    in_flight: usize,
    /// Sources (by key) that failed lately: failures in a row, and until
    /// when nothing more is asked of them. A server that refuses (or
    /// limits how much one asks) isn't pressed further.
    backoff: HashMap<u64, (u32, std::time::Instant)>,
    jobs: Sender<Job>,
    done: Receiver<(Key, Result<ColorImage, String>)>,
    /// Tiles asked for that are out of view now: the workers skip them.
    unwanted: Arc<Mutex<HashSet<Key>>>,
    /// Tiles in view this frame.
    seen: HashSet<Key>,
    /// Tiles the 3D view's ground used since the map last drew: wanted too.
    seen_3d: HashSet<Key>,
    pub last_error: Option<String>,
    catalog: Option<CatalogResult>,
    catalog_rx: Option<crate::loader::Pending<CatalogResult>>,
    pub browser: Browser,
    pub address: AddressForm,
    /// The map's middle, for "offsets others measured" around it.
    pub view_center: LatLon,
    /// The offsets window: for which layer, and what came back.
    offsets: Option<OffsetsWindow>,
    /// The user's keys by provider (from the settings).
    pub keys: std::collections::BTreeMap<String, String>,
    /// Imagery the user added by its address (kept in the settings).
    pub custom: Vec<mapache_editor::config::CustomImagery>,
    /// `custom` changed: to save.
    pub custom_changed: bool,
    /// Sources being looked up (Bing's metadata).
    pending: Vec<crate::loader::Pending<Result<Source, String>>>,
}

impl Imagery {
    pub fn new(ctx: egui::Context) -> Self {
        let unwanted: Arc<Mutex<HashSet<Key>>> = Default::default();
        // A server that hangs gives up its worker after a while, instead
        // of holding it (and the tiles waiting behind it) for good.
        let agent = mapache_io::http::timed(CONNECT_TIMEOUT, TILE_TIMEOUT);
        let un = unwanted.clone();
        // Always an answer, so the request is counted done.
        let (jobs, done) = crate::loader::workers(&ctx, WORKERS, move |job: Job| {
            let result = run_job(&agent, &job, &un);
            (job.key, result)
        });
        Imagery {
            layers: Vec::new(),
            tiles: HashMap::new(),
            lru: Lru::default(),
            in_flight: 0,
            backoff: HashMap::new(),
            jobs,
            done,
            unwanted,
            seen: HashSet::new(),
            seen_3d: HashSet::new(),
            last_error: None,
            catalog: None,
            catalog_rx: None,
            browser: Browser::default(),
            address: AddressForm::default(),
            view_center: LatLon::default(),
            offsets: None,
            keys: Default::default(),
            custom: Vec::new(),
            custom_changed: false,
            pending: Vec::new(),
        }
    }

    /// The catalog, loading it in the background on first use.
    pub fn catalog(&mut self, ctx: &egui::Context) -> Option<&CatalogResult> {
        if let Some(rx) = &self.catalog_rx {
            if let Some(r) = rx.take() {
                self.catalog = Some(r);
                self.catalog_rx = None;
            }
        }
        if self.catalog.is_none() && self.catalog_rx.is_none() {
            self.catalog_rx = Some(crate::loader::Pending::spawn(ctx, || load_catalog().map(|v| Arc::new(v.into_iter().map(Arc::new).collect::<Vec<_>>()))));
            // Keep the disk cache bounded while we're at it.
            std::thread::spawn(prune_disk_cache);
        }
        self.catalog.as_ref()
    }

    fn receive(&mut self, ctx: &egui::Context) {
        while let Ok((key, result)) = self.done.try_recv() {
            self.in_flight = self.in_flight.saturating_sub(1);
            if result.as_ref().is_err_and(|e| e == SKIPPED) {
                // Asked for again when back in view.
                self.tiles.remove(&key);
                continue;
            }
            let tile = match result {
                Ok(img) => {
                    let name = format!("tile-{:x}-{}-{}-{}", key.0, key.1, key.2, key.3);
                    Tile::Ready(ctx.load_texture(name, img, egui::TextureOptions::LINEAR))
                }
                Err(e) if e == NO_TILE => Tile::Empty,
                Err(e) => {
                    self.last_error = Some(e);
                    // Wait longer each time it fails again (20 s, 40 s… up
                    // to 10 min); failures of requests already on their way
                    // count once.
                    let now = std::time::Instant::now();
                    let b = self.backoff.entry(key.0).or_insert((0, now));
                    if now >= b.1 {
                        b.0 += 1;
                        b.1 = now + (RETRY_AFTER * 2u32.pow(b.0.min(6) - 1)).min(std::time::Duration::from_secs(600));
                    }
                    // Draw again then, so it is asked for even if nothing moves.
                    ctx.request_repaint_after(b.1 - now);
                    Tile::Failed
                }
            };
            // Something came through: an earlier failure is past.
            if matches!(tile, Tile::Ready(_)) {
                self.last_error = None;
                self.backoff.remove(&key.0);
            }
            self.tiles.insert(key, tile);
            self.lru.touch(key);
        }
        // Sources looked up meanwhile.
        let mut found = Vec::new();
        self.pending.retain(|p| match p.take() {
            Some(r) => {
                found.push(r);
                false
            }
            None => true,
        });
        for r in found {
            match r {
                Ok(src) => self.add(Arc::new(src)),
                Err(e) => self.last_error = Some(e),
            }
        }
        while self.lru.len() > MAX_TEXTURES {
            let Some(k) = self.lru.pop_oldest() else { break };
            self.tiles.remove(&k);
        }
    }

    fn request(&mut self, src: &Source, key: Key) {
        // A source that failed lately waits its turn.
        if self.backoff.get(&key.0).is_some_and(|b| std::time::Instant::now() < b.1) {
            return;
        }
        let again = matches!(self.tiles.get(&key), Some(Tile::Failed));
        if (self.tiles.contains_key(&key) && !again) || self.in_flight >= MAX_IN_FLIGHT {
            return;
        }
        let url = src.tile_url(key.1, key.2, key.3);
        let cache = cache_dir().map(|d| d.join("tiles").join(format!("{:x}", key.0)).join(key.1.to_string()).join(key.2.to_string()).join(key.3.to_string()));
        let warp = src.warp(key.1, key.2, key.3);
        if self.jobs.send(Job { key, url, headers: src.headers.clone(), cache, warp }).is_ok() {
            // Counted again when its answer comes.
            self.tiles.insert(key, Tile::Loading);
            self.lru.remove(&key);
            self.in_flight += 1;
        }
    }

    /// The nearest loaded tile above `key` (up to 4 levels), to stretch
    /// over it while it loads: its texture and the part of it that is
    /// `key`'s (uv corners).
    fn ancestor(&mut self, key: Key) -> Option<(egui::TextureId, [[f32; 2]; 2])> {
        let (si, z, x, y) = key;
        for up in 1..=4u8.min(z) {
            let up_key = (si, z - up, x >> up, y >> up);
            if let Some(t) = self.texture(up_key) {
                self.lru.touch(up_key);
                let k = (1u32 << up) as f32;
                let (ox, oy) = ((x - (up_key.2 << up)) as f32 / k, (y - (up_key.3 << up)) as f32 / k);
                return Some((t, [[ox, oy], [ox + 1.0 / k, oy + 1.0 / k]]));
            }
        }
        None
    }

    fn texture(&self, key: Key) -> Option<egui::TextureId> {
        match self.tiles.get(&key) {
            Some(Tile::Ready(t)) => Some(t.id()),
            _ => None,
        }
    }

    pub fn add(&mut self, source: Arc<Source>) {
        self.layers.push(ImageryLayer { name: source.name.clone(), source, visible: true, opacity: 1.0, offset: [0.0, 0.0] });
    }

    /// Add a catalog source: with the user's key when it needs one (Bing
    /// asks its service first, in the background), else why not.
    pub fn add_catalog(&mut self, s: &Arc<Source>, ctx: &egui::Context) -> Result<(), String> {
        let Some(provider) = &s.needs_key else {
            self.add(s.clone());
            return Ok(());
        };
        let Some(key) = self.keys.get(provider).map(|k| k.trim().to_string()).filter(|k| !k.is_empty()) else {
            let name = KEY_PROVIDERS.iter().find(|p| p.0 == provider).map_or(provider.as_str(), |p| p.1);
            return Err(trf("{source} needs a key: {key} in Settings → Map", &[("source", &s.name), ("key", &tr(name))]));
        };
        if s.kind == SourceKind::Bing {
            let base = (**s).clone();
            self.pending.push(crate::loader::Pending::spawn(ctx, move || bing_source(&base, &key)));
        } else {
            self.add(Arc::new(s.with_key(&key)));
        }
        Ok(())
    }

    /// Keep a source added by its address, and show it.
    pub fn add_custom(&mut self, c: mapache_editor::config::CustomImagery) {
        self.custom.retain(|o| o.url != c.url);
        self.add(Arc::new(Source::custom(&c)));
        self.custom.push(c);
        self.custom_changed = true;
    }

    /// Open the address window on saved source `i`, to change it.
    pub fn edit_custom(&mut self, i: usize) {
        if let Some(c) = self.custom.get(i) {
            self.address = AddressForm::editing(c, i);
        }
    }

    /// Put `c` in the place of saved source `i`, and in the layers showing
    /// it (their opacity, offset and visibility stay). Its failures are
    /// forgotten, so a fixed address or header is tried at once.
    pub fn replace_custom(&mut self, i: usize, c: mapache_editor::config::CustomImagery) {
        let Some(old) = self.custom.get(i).cloned() else { return };
        let old_id = Source::custom(&old).id;
        let new = Arc::new(Source::custom(&c));
        let key = new.key();
        for l in self.layers.iter_mut().filter(|l| l.source.id == old_id) {
            if l.name == old.name {
                l.name = c.name.clone();
            }
            l.source = new.clone();
        }
        self.backoff.remove(&key);
        let lru = &mut self.lru;
        self.tiles.retain(|k, t| {
            let keep = !(k.0 == key && matches!(t, Tile::Failed));
            if !keep {
                lru.remove(k);
            }
            keep
        });
        self.last_error = None;
        self.custom[i] = c;
        self.custom_changed = true;
    }

    pub fn forget_custom(&mut self, i: usize) {
        if i < self.custom.len() {
            self.custom.remove(i);
            self.custom_changed = true;
        }
    }

    /// Paint every visible imagery layer, bottom to top.
    pub fn paint_all(
        &mut self,
        painter: &egui::Painter,
        rect: Rect,
        scale: f64,
        ppp: f32,
        to_world: impl Fn(Pos2) -> EastNorth,
        to_screen: impl Fn(EastNorth) -> Pos2,
        // Drawn over each layer, before the next one (the map veils maps
        // made from OSM where its own data is).
        after: impl Fn(&egui::Painter, &Source),
    ) {
        self.receive(painter.ctx());
        self.seen.clear();
        let visible: Vec<(Arc<Source>, f32, [f64; 2])> = self.layers.iter().filter(|l| l.visible).map(|l| (l.source.clone(), l.opacity, l.offset)).collect();
        // Offsets are ground metres: in the map's projection, as many
        // world metres as they span at the view's latitude (more toward
        // the poles, and not the same east and north).
        let (east, north) = mapache_core::geodesy::mercator_scales(mapache_core::geo::unproject(to_world(rect.center())).0);
        for (source, opacity, off) in &visible {
            let off = [off[0] / east.max(1e-6), off[1] / north.max(1e-6)];
            let tw = |p: Pos2| {
                let e = to_world(p);
                EastNorth::new(e.x - off[0], e.y - off[1])
            };
            let ts = |e: EastNorth| to_screen(EastNorth::new(e.x + off[0], e.y + off[1]));
            self.paint(painter, rect, scale, ppp, source, *opacity, &tw, &ts);
            after(painter, source);
        }
        // Requests still waiting for tiles panned or zoomed away: dropped
        // by the workers, so the ones in view come sooner.
        let unwanted: HashSet<Key> = self.tiles.iter().filter(|(k, t)| matches!(t, Tile::Loading) && !self.seen.contains(k) && !self.seen_3d.contains(k)).map(|(k, _)| *k).collect();
        *self.unwanted.lock().unwrap_or_else(|e| e.into_inner()) = unwanted;
        // The 3D view says again in this frame what it uses.
        self.seen_3d.clear();
    }

    /// The topmost visible imagery over a box of world (Web Mercator)
    /// metres, at about `mpp` world metres a pixel, for the 3D view's
    /// ground: the tiles there that are loaded (a loaded ancestor's part
    /// while one loads), the others asked for; and the layer's offset
    /// (metres east and north). None without visible imagery.
    pub fn ground(&mut self, tl: EastNorth, br: EastNorth, mpp: f64) -> Option<(Vec<GroundTile>, [f64; 2])> {
        let layer = self.layers.iter().rev().find(|l| l.visible)?;
        let (src, offset) = (layer.source.clone(), layer.offset);
        let si = src.key();
        let z_ideal = mapache_core::geo::zoom_at(mpp).round();
        let (z, x0, x1, y0, y1) = tile_range(src.min_zoom, src.max_zoom, z_ideal, tl, br)?;
        let mut out = Vec::new();
        for y in y0..=y1 {
            for x in x0..=x1 {
                let key = (si, z, x, y);
                let world = [tile_en(x as f64, (y + 1) as f64, z), tile_en((x + 1) as f64, y as f64, z)];
                self.seen_3d.insert(key);
                if let Some(t) = self.texture(key) {
                    self.lru.touch(key);
                    out.push(GroundTile { world, texture: t, uv: [[0.0, 0.0], [1.0, 1.0]] });
                    continue;
                }
                self.request(&src, key);
                if let Some((texture, uv)) = self.ancestor(key) {
                    out.push(GroundTile { world, texture, uv });
                }
            }
        }
        Some((out, offset))
    }

    /// Is there imagery to lay on the 3D view's ground?
    pub fn has_visible(&self) -> bool {
        self.layers.iter().any(|l| l.visible)
    }

    /// The visible layers' attributions (their terms require them), for
    /// the map's corner.
    pub fn credits(&self) -> String {
        let mut names: Vec<&str> = self.layers.iter().filter(|l| l.visible).map(|l| l.source.attribution.as_str()).filter(|a| !a.is_empty()).collect();
        names.dedup();
        names.join(" · ")
    }

    /// Paint one source's visible tiles.
    #[allow(clippy::too_many_arguments)]
    fn paint(
        &mut self,
        painter: &egui::Painter,
        rect: Rect,
        scale: f64,
        ppp: f32,
        src: &Source,
        opacity: f32,
        to_world: &impl Fn(Pos2) -> EastNorth,
        to_screen: &impl Fn(EastNorth) -> Pos2,
    ) {
        let si = src.key();
        // Zoom whose tile pixels best match physical pixels.
        let mpp = scale / ppp as f64;
        let z_ideal = mapache_core::geo::zoom_at(mpp).round();
        let Some((z, x0, x1, y0, y1)) = tile_range(src.min_zoom, src.max_zoom, z_ideal, to_world(rect.left_top()), to_world(rect.right_bottom())) else {
            return; // absurd zoom-out; nothing useful to fetch
        };
        let tint = crate::theme::tint(opacity);
        for y in y0..=y1 {
            for x in x0..=x1 {
                let key = (si, z, x, y);
                let tile_rect = |zz: u8, xx: u32, yy: u32| {
                    Rect::from_two_pos(to_screen(tile_en(xx as f64, yy as f64, zz)), to_screen(tile_en((xx + 1) as f64, (yy + 1) as f64, zz)))
                };
                let target = tile_rect(z, x, y);
                self.seen.insert(key);
                // In view: the last to be let go.
                if self.tiles.get(&key).is_some_and(|t| !matches!(t, Tile::Loading)) {
                    self.lru.touch(key);
                }
                if let Some(t) = self.texture(key) {
                    painter.image(t, target, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), tint);
                    continue;
                }
                self.request(src, key);
                // Stretch the nearest loaded ancestor meanwhile.
                if let Some((t, [a, b])) = self.ancestor(key) {
                    painter.image(t, target, Rect::from_min_max(Pos2::new(a[0], a[1]), Pos2::new(b[0], b[1])), tint);
                }
            }
        }
    }
}

/// A tile of imagery for the 3D view's ground: its corners in world
/// metres (south-west, north-east), its texture and the part of it to use
/// (top-left and bottom-right, 0–1).
pub struct GroundTile {
    pub world: [EastNorth; 2],
    pub texture: egui::TextureId,
    pub uv: [[f32; 2]; 2],
}

/// Zooms past this aren't asked for (tile numbers stay in `u32`).
const MAX_ZOOM: u8 = 30;
/// The most tiles one source draws at once.
const MAX_TILES: u64 = 400;

/// The tiles covering the view from `tl` to `br` (world meters) at the
/// zoom nearest `z_ideal` the source has: zoom, x range, y range. None
/// when that is too many tiles (the source's least zoom, far out).
fn tile_range(min_zoom: u8, max_zoom: u8, z_ideal: f64, tl: EastNorth, br: EastNorth) -> Option<(u8, u32, u32, u32, u32)> {
    // A catalog entry may give them the wrong way round.
    let hi = max_zoom.min(MAX_ZOOM);
    let lo = min_zoom.min(hi);
    let z = if z_ideal.is_nan() { lo } else { z_ideal.clamp(lo as f64, hi as f64) as u8 };
    let n = 1u32 << z;
    let t = |v: f64| v.floor().clamp(0.0, (n - 1) as f64) as u32;
    let (a, b) = (tile_xy(tl, z), tile_xy(br, z));
    let (x0, x1, y0, y1) = (t(a[0].min(b[0])), t(a[0].max(b[0])), t(a[1].min(b[1])), t(a[1].max(b[1])));
    let count = (x1 - x0 + 1) as u64 * (y1 - y0 + 1) as u64;
    (count <= MAX_TILES).then_some((z, x0, x1, y0, y1))
}

/// What a failed tile request means for the user.
fn explain_fetch(e: ureq::Error) -> String {
    let text = e.to_string();
    if text.contains("lookup address") || text.contains("nodename nor servname") || text.contains("Name or service not known") || text.contains("No such host") {
        "imagery: the server's name can't be found: no internet connection, or a wrong address (tiles are asked for again shortly)".into()
    } else if text.contains("close_notify") || text.contains("peer closed") || text.contains("connection reset") {
        "imagery: the server closed the connection: it may want an HTTP header such as Referer (set in the imagery's address window), or be limiting how much it's asked (asked again later, waiting longer each time)".into()
    } else if matches!(e, ureq::Error::Timeout(_)) {
        "imagery: the server took too long to answer (asked again later, waiting longer each time)".into()
    } else if matches!(e, ureq::Error::StatusCode(401 | 403)) {
        format!("imagery: the server refused the request ({text}); it may need a key or an HTTP header such as Referer")
    } else {
        format!("imagery: {text}")
    }
}

/// `key = value` or `Key: value` lines, as typed for a source's HTTP
/// headers (JOSM's custom-http-header); blank and malformed lines are
/// left out.
pub fn parse_headers(text: &str) -> std::collections::BTreeMap<String, String> {
    text.lines()
        .filter_map(|l| {
            let (k, v) = l.split_once('=').or_else(|| l.split_once(':')).filter(|(k, _)| !k.trim().contains(' '))?;
            let (k, v) = (k.trim(), v.trim());
            (!k.is_empty() && !v.is_empty()).then(|| (k.to_string(), v.to_string()))
        })
        .collect()
}

fn fetch(agent: &ureq::Agent, url: &str, headers: &[(String, String)], cache: Option<&std::path::Path>, warp: Option<&Warp>) -> Result<ColorImage, String> {
    fetch_with(cache, warp, || {
        let mut req = agent.get(url);
        for (k, v) in headers {
            req = req.header(k.as_str(), v.as_str());
        }
        let mut resp = match req.call() {
            Ok(r) => r,
            // Nothing at this tile (sources with gaps answer 404).
            Err(ureq::Error::StatusCode(404)) => return Err(NO_TILE.into()),
            Err(e) => return Err(explain_fetch(e)),
        };
        if resp.status().as_u16() == 204 {
            return Err(NO_TILE.into());
        }
        // Bing answers "no imagery here" with a placeholder picture.
        if resp.headers().get("X-VE-Tile-Info").is_some_and(|v| v == "no-tile") {
            return Err(NO_TILE.into());
        }
        resp.body_mut().read_to_vec().map_err(|e| format!("imagery: {e}"))
    })
}

/// A tile from the disk cache (under 30 days old), else from `download`
/// ([`mapache_io::atomic::cached`]: only pictures are kept).
fn fetch_with(cache: Option<&std::path::Path>, warp: Option<&Warp>, download: impl FnOnce() -> Result<Vec<u8>, String>) -> Result<ColorImage, String> {
    mapache_io::atomic::cached(cache, Some(std::time::Duration::from_secs(30 * 86400)), |b| decode(b, warp), download)
}

/// A tile's bytes as a picture (reprojected when `warp` says).
fn decode(bytes: &[u8], warp: Option<&Warp>) -> Result<ColorImage, String> {
    let img = crate::pictures::decode(bytes).map_err(|e| format!("imagery: {e}"))?.to_rgba8();
    Ok(match warp {
        Some(w) => w.apply(&img),
        None => crate::pictures::color_image(&img),
    })
}

/// Delete the oldest cached tiles beyond the size limit.
fn prune_disk_cache() {
    if let Some(root) = cache_dir().map(|d| d.join("tiles")) {
        mapache_io::atomic::prune(&root, DISK_CACHE_BYTES);
    }
}

const CATEGORIES: &[(&str, &str, &[&str])] = &[
    ("Photos", "image", &["photo"]),
    ("Maps", "map", &["map", "osmbasedmap"]),
    ("Historic", "history", &["historicphoto", "historicmap"]),
    ("Other", "layers", &["elevation", "other", "qa"]),
];

impl Imagery {
    /// "Imagery for this area": catalog sources covering `center`.
    pub fn browser_ui(&mut self, ctx: &egui::Context, center: Option<LatLon>) {
        if !self.browser.open {
            return;
        }
        let catalog = self.catalog(ctx).cloned();
        let mut open = true;
        let mut add = None;
        egui::Window::new(tr("Imagery for this area")).id(egui::Id::unique("imagery_browser_window")).open(&mut open).default_size([480.0, 520.0]).collapsible(false).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.browser.search).hint_text(crate::icons::with("search", tr("Search"))).desired_width(180.0));
                for (label, icon, _) in CATEGORIES {
                    let on = self.browser.category == Some(*label);
                    if ui.add(egui::Button::new(crate::icons::with(icon, label)).selected(on)).clicked() {
                        self.browser.category = if on { None } else { Some(label) };
                    }
                }
            });
            ui.add_space(crate::theme::space::S);
            let list = match &catalog {
                None => {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new());
                        ui.label(tr("Loading the imagery index…"));
                    });
                    return;
                }
                Some(Err(e)) => {
                    crate::theme::problem(ui, e);
                    return;
                }
                Some(Ok(l)) => l.clone(),
            };
            let q = crate::i18n::Search::new(&self.browser.search);
            let cats: Option<&[&str]> = self.browser.category.and_then(|c| CATEGORIES.iter().find(|x| x.0 == c)).map(|x| x.2);
            let mut here: Vec<&Arc<Source>> = list
                .iter()
                .filter(|s| center.is_none_or(|c| s.covers(c)))
                .filter(|s| q.finds(&s.name))
                .filter(|s| cats.is_none_or(|c| c.contains(&s.category.as_str())))
                .collect();
            // Best first, local before worldwide, photos before the rest.
            here.sort_by_key(|s| (!s.best, s.bbox.is_none(), s.category != "photo", s.name.to_lowercase()));
            ui.label(crate::theme::hint(crate::i18n::trn("{n} source covers this place · from the editor-layer-index", "{n} sources cover this place · from the editor-layer-index", here.len())));
            if let Some(n) = &self.browser.note {
                ui.label(RichText::new(n).color(crate::theme::warning(ui)).size(crate::theme::size::SMALL));
            }
            egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, 30.0, here.len(), |ui, range| {
                for s in &here[range] {
                    ui.horizontal(|ui| {
                        ui.set_min_height(26.0);
                        let keyed = s.needs_key.as_ref().is_none_or(|p| self.keys.get(p).is_some_and(|k| !k.trim().is_empty()));
                        let tip = if keyed { tr("Add as a background layer") } else { tr("Needs a key of yours: Settings → Map") };
                        if ui.button(crate::icons::icon(if keyed { "plus" } else { "key-round" })).on_hover_text(tip).clicked() {
                            add = Some((*s).clone());
                        }
                        if s.best {
                            ui.label(RichText::new(crate::icons::icon("star")).color(crate::theme::warning(ui))).on_hover_text(tr("Best imagery for this area"));
                        }
                        ui.label(&s.name);
                        ui.label(crate::theme::hint(format!("{} · z{}–{}", s.category, s.min_zoom, s.max_zoom)));
                    });
                }
            });
        });
        if let Some(s) = add {
            self.browser.note = self.add_catalog(&s, ctx).err();
        }
        self.browser.open = open;
    }

    /// "Imagery from an address": a tile or WMS address of the user's,
    /// kept for next time.
    /// Ask the Imagery Offset Database for offsets measured around the
    /// map's middle, for imagery layer `i` (opens their window).
    pub fn ask_offsets(&mut self, i: usize, ctx: &egui::Context) {
        let Some(l) = self.layers.get(i) else { return };
        let at = self.view_center;
        let rx = crate::loader::Pending::spawn(ctx, move || mapache_io::offsets::near(at.lat(), at.lon(), 10));
        let id = mapache_io::offsets::imagery_id(&l.source.url, l.source.kind == SourceKind::Bing);
        self.offsets = Some(OffsetsWindow { layer: i, imagery: id, at, list: None, rx: Some(rx) });
    }

    /// The offsets window: those for this imagery, nearest first, each to
    /// use; others' only counted.
    pub fn offsets_ui(&mut self, ctx: &egui::Context) {
        let Some(w) = &mut self.offsets else { return };
        if let Some(r) = w.rx.as_ref().and_then(|rx| rx.take()) {
            w.list = Some(r);
            w.rx = None;
        }
        let mut open = true;
        let mut apply = None;
        let name = self.layers.get(w.layer).map(|l| l.name.clone()).unwrap_or_default();
        egui::Window::new(tr("Offsets others measured")).id(egui::Id::unique("imagery_offsets")).open(&mut open).default_width(420.0).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(crate::theme::strong(&name, crate::theme::size::SECTION));
                crate::theme::info(ui, trf("For {name}, within 10 km of the map's middle, from the Imagery Offset Database (offsets.textual.ru, as JOSM's plugin)", &[("name", &name)]));
            });
            ui.add_space(crate::theme::space::S);
            match &w.list {
                None => {
                    ui.spinner();
                }
                Some(Err(e)) => {
                    crate::theme::problem(ui, e);
                }
                Some(Ok(all)) => {
                    let dist = |o: &mapache_io::offsets::Offset| mapache_core::measure::distance(w.at, LatLon::from_degrees(o.lat, o.lon));
                    let mut mine: Vec<&mapache_io::offsets::Offset> = all.iter().filter(|o| mapache_io::offsets::same_imagery(o, &w.imagery)).collect();
                    mine.sort_by(|a, b| a.deprecated.is_some().cmp(&b.deprecated.is_some()).then(dist(a).total_cmp(&dist(b))));
                    if mine.is_empty() {
                        ui.label(RichText::new(tr("No offsets for this imagery here.")).weak());
                    }
                    egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                        for o in mine {
                            let (e, n) = o.meters();
                            ui.horizontal(|ui| {
                                if ui.button(tr("Use")).on_hover_text(trf("Shift this imagery {e} m east, {n} m north", &[("e", &format!("{e:.1}")), ("n", &format!("{n:.1}"))])).clicked() {
                                    apply = Some([e, n]);
                                }
                                ui.vertical(|ui| {
                                    let title = if o.description.is_empty() { tr("(no description)").to_string() } else { o.description.clone() };
                                    ui.label(title);
                                    let km = dist(o) / 1000.0;
                                    ui.label(crate::theme::hint(trf("{e} m E, {n} m N · {km} km away · {author}, {date}", &[("e", &format!("{e:.1}")), ("n", &format!("{n:.1}")), ("km", &format!("{km:.1}")), ("author", &o.author), ("date", &o.date)])));
                                    if let Some(why) = &o.deprecated {
                                        ui.label(RichText::new(trf("Withdrawn: {why}", &[("why", why)])).color(crate::theme::warning(ui)).size(crate::theme::size::SMALL));
                                    }
                                });
                            });
                            ui.add_space(crate::theme::space::XS);
                        }
                    });
                    let others = all.len() - all.iter().filter(|o| mapache_io::offsets::same_imagery(o, &w.imagery)).count();
                    if others > 0 {
                        ui.label(crate::theme::hint(trf("{n} more for other imagery", &[("n", &others)])));
                    }
                }
            }
        });
        if let (Some(off), Some(l)) = (apply, self.layers.get_mut(w.layer)) {
            l.offset = off;
        }
        if !open || apply.is_some() {
            self.offsets = None;
        }
    }

    pub fn address_ui(&mut self, ctx: &egui::Context) {
        if !self.address.open {
            return;
        }
        let mut open = true;
        let mut add = None;
        let title = if self.address.editing.is_some() { tr("Edit imagery") } else { tr("Imagery from an address") };
        egui::Window::new(title).id(egui::Id::unique("imagery_address_window")).open(&mut open).default_width(460.0).collapsible(false).show(ctx, |ui| {
            let f = &mut self.address;

            egui::Grid::new("imagery_address").num_columns(2).spacing([crate::theme::space::M, crate::theme::space::S]).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(tr("Address"));
                    crate::theme::info(ui, tr("A tile address with {zoom}, {x} and {y} (or {quadkey}), or a WMS one with {bbox}. JOSM's form (tms[22]:https://…) works too. Use only imagery whose terms allow mapping for OSM."));
                });
                if ui.add(egui::TextEdit::singleline(&mut f.url).hint_text("https://…/{zoom}/{x}/{y}.png").desired_width(340.0).font(egui::TextStyle::Monospace)).changed() {
                    // Pasted in JOSM's form, or plainly a WMS: say so.
                    let (url, wms, zoom) = parse_address(&f.url);
                    if url != f.url.trim() || wms {
                        f.wms = wms;
                    }
                    if let Some(z) = zoom {
                        f.max_zoom = z.min(24);
                    }
                    f.url = url;
                }
                ui.end_row();
                ui.label(tr("Name"));
                let host = f.url.split("://").nth(1).and_then(|r| r.split('/').next()).unwrap_or("").to_string();
                ui.add(egui::TextEdit::singleline(&mut f.name).hint_text(host).desired_width(340.0));
                ui.end_row();
                ui.label(tr("Kind"));
                crate::theme::switch(ui, &mut f.wms, tr("Tiles"), tr("WMS"));
                ui.end_row();
                ui.label(tr("Up to zoom"));
                ui.add(egui::DragValue::new(&mut f.max_zoom).range(1..=24));
                ui.end_row();
                ui.label(tr("HTTP headers"));
                ui.add(egui::TextEdit::multiline(&mut f.headers).hint_text("referer = https://…").desired_rows(2).desired_width(340.0).font(egui::TextStyle::Monospace))
                    .on_hover_text(tr("Some servers only answer with these (one key = value per line), as JOSM's custom HTTP headers"));
                ui.end_row();
            });
            ui.add_space(crate::theme::space::S);
            let problem = (!f.url.trim().is_empty()).then(|| address_problem(f.url.trim(), f.wms)).flatten();
            if let Some(p) = problem {
                ui.label(RichText::new(tr(p)).color(crate::theme::warning(ui)).size(crate::theme::size::SMALL));
            }
            let button = if f.editing.is_some() { crate::icons::with("check", tr("Save")) } else { crate::icons::with("plus", tr("Add")) };
            if ui.add_enabled(!f.url.trim().is_empty() && problem.is_none(), egui::Button::new(button)).clicked() {
                let url = f.url.trim().to_string();
                let name = Some(f.name.trim()).filter(|n| !n.is_empty()).map(str::to_string).unwrap_or_else(|| url.split("://").nth(1).and_then(|r| r.split('/').next()).unwrap_or(&url).to_string());
                add = Some(mapache_editor::config::CustomImagery { name, url, wms: f.wms, max_zoom: f.max_zoom, headers: parse_headers(&f.headers) });
            }
        });
        if let Some(c) = add {
            match self.address.editing {
                Some(i) => self.replace_custom(i, c),
                None => self.add_custom(c),
            }
            self.address = AddressForm::default();
            open = false;
        }
        self.address.open = open;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sources_with_http_headers() {
        let h = parse_headers("referer = https://nakarte.me/\nUser-Agent: X/1\n\nnot a header\nbad key = 1");
        assert_eq!(h.get("referer").map(String::as_str), Some("https://nakarte.me/"));
        assert_eq!(h.get("User-Agent").map(String::as_str), Some("X/1"));
        assert_eq!(h.len(), 2, "{h:?}");
        let c = mapache_editor::config::CustomImagery { name: "Heat".into(), url: "https://proxy.example/{z}/{x}/{y}.png".into(), wms: false, max_zoom: 16, headers: h };
        let s = Source::custom(&c);
        assert!(s.headers.contains(&("referer".to_string(), "https://nakarte.me/".to_string())));
        // Kept in the settings and read back.
        let back: mapache_editor::config::CustomImagery = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        assert_eq!(back.headers, c.headers);
    }

    /// A server that only answers with a Referer (the Strava heatmap through
    /// nakarte's proxy, as JOSM users set it up).
    #[test]
    #[ignore]
    fn live_imagery_headers() {
        let url = "https://proxy.nakarte.me/https/content-a.strava.com/identified/globalheat/all/hot/12/919/1822.png?px=256";
        let e = fetch(&mapache_io::http::timed(CONNECT_TIMEOUT, TILE_TIMEOUT), url, &[], None, None).err().expect("refused without the header");
        assert!(e.contains("Referer"), "{e}");
        let img = fetch(&mapache_io::http::timed(CONNECT_TIMEOUT, TILE_TIMEOUT), url, &[("referer".into(), "https://nakarte.me/".into())], None, None).unwrap();
        assert_eq!(img.size, [256, 256]);
    }

    #[test]
    fn saved_sources_can_be_edited() {
        let mut im = Imagery::new(egui::Context::default());
        let c = mapache_editor::config::CustomImagery { name: "Heat".into(), url: "https://h/{z}/{x}/{y}.png".into(), wms: false, max_zoom: 16, headers: Default::default() };
        im.add_custom(c.clone());
        im.layers[0].opacity = 0.5;
        let form = AddressForm::editing(&im.custom[0], 0);
        assert_eq!((form.url.as_str(), form.editing), ("https://h/{z}/{x}/{y}.png", Some(0)));
        let fixed = mapache_editor::config::CustomImagery { name: "Heatmap".into(), headers: parse_headers("referer = https://r/"), ..c };
        im.replace_custom(0, fixed);
        assert_eq!(im.custom.len(), 1);
        assert_eq!(im.custom[0].name, "Heatmap");
        let l = &im.layers[0];
        assert_eq!((l.name.as_str(), l.opacity), ("Heatmap", 0.5), "the layer follows, keeping its opacity");
        assert_eq!(l.source.headers, [("referer".to_string(), "https://r/".to_string())]);
        assert!(im.custom_changed, "saved");
        assert!(AddressForm::editing(&im.custom[0], 0).headers.contains("referer = https://r/"));
    }

    #[test]
    fn catalog_urls_and_coverage() {
        let json = r#"{"type":"FeatureCollection","features":[
          {"type":"Feature","properties":{"id":"t","name":"T","type":"tms","url":"https://{switch:a,b}.x/{zoom}/{x}/{-y}.png","max_zoom":"19","best":true,"category":"photo"},
           "geometry":{"type":"Polygon","coordinates":[[[0,0],[10,0],[10,10],[0,10],[0,0]]]}},
          {"type":"Feature","properties":{"id":"w","name":"W","type":"wms","url":"https://w/?CRS={proj}&BBOX={bbox}&WIDTH={width}","available_projections":["EPSG:3857"]},"geometry":null},
          {"type":"Feature","properties":{"id":"n","name":"N","type":"wms","url":"https://n/?SERVICE=WMS&VERSION=1.3.0&CRS={proj}&BBOX={bbox}","available_projections":["EPSG:27700","EPSG:4326"]},"geometry":null},
          {"type":"Feature","properties":{"id":"o","name":"O","type":"wms","url":"https://o/?{bbox}","available_projections":["EPSG:27700"]},"geometry":null},
          {"type":"Feature","properties":{"id":"b","name":"B","type":"bing","url":"x"},"geometry":null}]}"#;
        let v = parse_catalog(json).unwrap();
        assert_eq!(v.len(), 4, "only a WMS in no projection Mapache reprojects from is left out");
        assert_eq!((v[3].kind, v[3].needs_key.as_deref()), (SourceKind::Bing, Some("bing")));
        // In EPSG:4326 with WMS 1.3.0: the box is lat, lon, and the tile
        // comes back reprojected.
        let n = &v[2];
        assert_eq!(n.crs.as_ref().map(|c| c.0.as_str()), Some("EPSG:4326"));
        let u = n.tile_url(1, 0, 0);
        assert!(u.contains("CRS=EPSG:4326&BBOX=0.000000000,-180.000000000,85.0511"), "{u}");
        assert!(n.warp(1, 0, 0).is_some() && v[1].warp(0, 0, 0).is_none());
        let t = &v[0];
        assert!(t.best && t.max_zoom == 19);
        assert!(t.covers(LatLon::from_degrees(5.0, 5.0)) && !t.covers(LatLon::from_degrees(20.0, 5.0)));
        assert_eq!(t.tile_url(2, 1, 0), "https://b.x/2/1/3.png");
        let w = &v[1];
        assert!(w.covers(LatLon::from_degrees(-40.0, 100.0)));
        let u = w.tile_url(0, 0, 0);
        assert!(u.starts_with("https://w/?CRS=EPSG:3857&BBOX=-20037508.343,-20037508.343,20037508.343,20037508.343&WIDTH=256"), "{u}");
    }

    /// A WMS image in another projection becomes the right part of the
    /// tile: a geographic one, half white (north) and half black, lands
    /// as the same halves of a tile around the equator.
    #[test]
    fn wms_images_are_reprojected_into_tiles() {
        let s = Source { crs: wms_crs("https://x/?SRS=EPSG:4326&BBOX={bbox}", &[]).unwrap(), ..Source::simple("x", "X", "https://x/?SRS=EPSG:4326&BBOX={bbox}", 20, "", "other") };
        assert_eq!(s.crs.as_ref().unwrap().0, "EPSG:4326");
        let w = s.warp(2, 1, 1).unwrap();
        // Tile (2, 1, 1): 90° W to 0°, 0° to about 66.5° N.
        assert!((w.bbox[0] + 90.0).abs() < 1e-6 && w.bbox[1].abs() < 1e-6 && w.bbox[2].abs() < 1e-6 && (w.bbox[3] - 66.513).abs() < 0.01, "{:?}", w.bbox);
        let mut img = image::RgbaImage::new(64, 64);
        for (_, y, p) in img.enumerate_pixels_mut() {
            *p = if y < 32 { image::Rgba([255, 255, 255, 255]) } else { image::Rgba([0, 0, 0, 255]) };
        }
        let tile = w.apply(&img);
        let at = |x: usize, y: usize| tile.pixels[y * 256 + x].r();
        assert_eq!((at(128, 5), at(128, 250)), (255, 0));
        // Latitude 33.26° (the image's middle) sits lower in Mercator than
        // the tile's middle row.
        let edge = (0..256).find(|&y| at(128, y) < 128).unwrap();
        assert!(edge > 128 + 20, "{edge}");
        assert!(wms_crs("https://x/?SRS=EPSG:27700&BBOX={bbox}", &[]).is_err());
        assert_eq!(wms_crs("https://x/?SRS=EPSG:3857&BBOX={bbox}", &[]), Ok(None));
    }

    /// Spain's PNOA orthophoto (IGN) in UTM 30N reprojected matches the
    /// same tile asked in Web Mercator.
    #[test]
    #[ignore]
    fn live_wms_reprojection_matches_mercator() {
        let base = "https://www.ign.es/wms-inspire/pnoa-ma?SERVICE=WMS&VERSION=1.3.0&REQUEST=GetMap&LAYERS=OI.OrthoimageCoverage&STYLES=&FORMAT=image/jpeg&WIDTH={width}&HEIGHT={height}&BBOX={bbox}&CRS=";
        let utm = Source { crs: wms_crs(&format!("{base}EPSG:25830"), &[]).unwrap(), kind: SourceKind::Wms, ..Source::simple("u", "U", &format!("{base}EPSG:25830"), 20, "", "photo") };
        let merc = Source { kind: SourceKind::Wms, ..Source::simple("m", "M", &format!("{base}EPSG:3857"), 20, "", "photo") };
        // Madrid, zoom 17: x = 64844, y = 50149 (Puerta del Sol).
        let (z, x, y) = (17, 64844, 50149);
        let a = fetch(&mapache_io::http::timed(CONNECT_TIMEOUT, TILE_TIMEOUT), &utm.tile_url(z, x, y), &[], None, utm.warp(z, x, y).as_ref()).unwrap();
        let b = fetch(&mapache_io::http::timed(CONNECT_TIMEOUT, TILE_TIMEOUT), &merc.tile_url(z, x, y), &[], None, None).unwrap();
        let diff = |a: &ColorImage, b: &ColorImage| a.pixels.iter().zip(&b.pixels).map(|(p, q)| (p.r() as f64 - q.r() as f64).abs() + (p.g() as f64 - q.g() as f64).abs()).sum::<f64>() / (2.0 * a.pixels.len() as f64);
        // The neighbor tile, for scale: different imagery differs by tens.
        let next = fetch(&mapache_io::http::timed(CONNECT_TIMEOUT, TILE_TIMEOUT), &merc.tile_url(z, x + 1, y), &[], None, None).unwrap();
        let (same, other) = (diff(&a, &b), diff(&next, &b));
        eprintln!("reprojected vs Mercator: {same:.1}; neighbor vs Mercator: {other:.1}");
        assert!(same < 12.0 && other > 2.0 * same, "{same} {other}");
    }

    /// Sessions keep sources without the user's keys, and put them back.
    #[test]
    fn session_entries_leave_keys_out() {
        let keys: std::collections::BTreeMap<String, String> = [("mapbox".to_string(), "pk.secret123".to_string())].into();
        let base = Source::simple("Mapbox", "Mapbox Satellite", "https://a.tiles.mapbox.com/v4/mapbox.satellite/{zoom}/{x}/{y}.jpg?access_token={apikey}", 19, "", "photo");
        let keyed = base.with_key("pk.secret123");
        let e = keyed.entry(&keys);
        assert!(!e.url.contains("secret") && e.url.contains("{apikey}"), "{}", e.url);
        let back = Source::from_entry(&e, &keys).unwrap();
        assert!(back.url.contains("pk.secret123"));
        assert!(Source::from_entry(&e, &Default::default()).unwrap_err().contains("mapbox"));
        // A WMS in another projection keeps it.
        let w = Source { kind: SourceKind::Wms, crs: wms_crs("https://x/?SRS=EPSG:25830&BBOX={bbox}", &[]).unwrap(), ..Source::simple("w", "W", "https://x/?SRS=EPSG:25830&BBOX={bbox}", 20, "", "photo") };
        let back = Source::from_entry(&w.entry(&keys), &keys).unwrap();
        assert_eq!((back.kind, back.crs.map(|c| c.0)), (SourceKind::Wms, Some("EPSG:25830".to_string())));
    }

    #[test]
    fn keys_go_in_the_address() {
        let json = r#"{"type":"FeatureCollection","features":[
          {"type":"Feature","properties":{"id":"Mapbox","name":"Mapbox Satellite","type":"tms","url":"https://{switch:a,b}.tiles.mapbox.com/v4/mapbox.satellite/{zoom}/{x}/{y}.jpg?access_token={apikey}"},"geometry":null},
          {"type":"Feature","properties":{"id":"tf","name":"TF","type":"tms","url":"https://{switch:a,b,c}.tile.thunderforest.com/cycle/{zoom}/{x}/{y}.png?apikey={apikey}"},"geometry":null}]}"#;
        let v = parse_catalog(json).unwrap();
        assert_eq!(v[0].needs_key.as_deref(), Some("mapbox"));
        assert_eq!(v[1].needs_key.as_deref(), Some("thunderforest"));
        let m = v[0].with_key("pk.abc");
        assert!(m.needs_key.is_none());
        assert_eq!(m.tile_url(1, 0, 1), "https://b.tiles.mapbox.com/v4/mapbox.satellite/1/0/1.jpg?access_token=pk.abc");
    }

    #[test]
    fn a_hanging_server_lets_the_worker_go() {
        // Takes the connection, never answers.
        let server = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let addr = server.local_addr().unwrap();
        std::thread::spawn(move || {
            let held: Vec<_> = server.incoming().take(2).collect();
            std::thread::sleep(std::time::Duration::from_secs(10));
            drop(held);
        });
        let job = |x| Job { key: (1, 1, x, 0), url: format!("http://{addr}/1/{x}/0.png"), headers: Vec::new(), cache: None, warp: None };
        let agent = mapache_io::http::timed(std::time::Duration::from_millis(300), std::time::Duration::from_millis(300));
        let unwanted = Mutex::new(HashSet::new());
        let t = std::time::Instant::now();
        let e = run_job(&agent, &job(0), &unwanted).unwrap_err();
        assert!(t.elapsed() < std::time::Duration::from_secs(5), "{e}");
        assert!(e.contains("too long"), "{e}");
        // A tile out of view by its turn isn't asked for (and is answered).
        unwanted.lock().unwrap().insert((1, 1, 1, 0));
        assert_eq!(run_job(&agent, &job(1), &unwanted).unwrap_err(), SKIPPED);
        assert!(unwanted.lock().unwrap().is_empty());
    }

    #[test]
    fn only_pictures_are_cached() {
        let dir = std::env::temp_dir().join(format!("mapache-tiles-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("1/2/3");
        let mut png = Vec::new();
        image::DynamicImage::ImageRgba8(image::RgbaImage::new(2, 2)).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        // An error page answered with 200: an error, and not kept.
        let page = || Ok(b"<html>Rate limit exceeded</html>".to_vec());
        assert!(fetch_with(Some(&path), None, page).is_err());
        assert!(!path.exists());
        // A picture is kept, and next time comes from the disk.
        assert_eq!(fetch_with(Some(&path), None, || Ok(png.clone())).unwrap().size, [2, 2]);
        assert_eq!(std::fs::read(&path).unwrap(), png);
        assert!(fetch_with(Some(&path), None, || panic!("asked the server again")).is_ok());
        // A cached file that is no picture (cut short, an old error page)
        // goes, and the tile is asked for again.
        std::fs::write(&path, &png[..png.len() / 2]).unwrap();
        assert!(fetch_with(Some(&path), None, page).is_err());
        assert!(!path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tiles_in_view_are_the_last_let_go() {
        let k = |x: u32| (1u64, 3u8, x, 0u32);
        let mut lru = Lru::default();
        for x in 0..4 {
            lru.touch(k(x));
        }
        // Tile 0 is drawn again; asked again after failing, tile 1 is
        // out while loading and back when it comes: once, not twice.
        lru.touch(k(0));
        lru.remove(&k(1));
        lru.touch(k(1));
        lru.touch(k(1));
        assert_eq!(lru.len(), 4);
        let order: Vec<_> = std::iter::from_fn(|| lru.pop_oldest()).collect();
        assert_eq!(order, [k(2), k(3), k(0), k(1)]);
        assert_eq!(lru.len(), 0);
    }

    #[test]
    fn odd_zoom_ranges_neither_panic_nor_ask_for_the_world() {
        let world = (tile_en(0.0, 0.0, 0), tile_en(1.0, 1.0, 0));
        // The whole world at zoom 2 is 16 tiles.
        assert_eq!(tile_range(0, 19, 2.0, world.0, world.1), Some((2, 0, 3, 0, 3)));
        // A source starting at zoom 16 (or 20) seen from far out: too many
        // tiles (65536² overflows u32), so none.
        assert_eq!(tile_range(16, 19, 2.0, world.0, world.1), None);
        assert_eq!(tile_range(20, 22, 2.0, world.0, world.1), None);
        // min_zoom over max_zoom, absurd zooms, no zoom at all.
        assert_eq!(tile_range(18, 3, 2.0, world.0, world.1).map(|r| r.0), Some(3));
        assert_eq!(tile_range(18, 3, 12.0, world.0, world.1).map(|r| r.0), Some(3));
        let small = (EastNorth::new(0.0, 0.05), EastNorth::new(0.05, 0.0));
        assert_eq!(tile_range(0, 255, 40.0, small.0, small.1).map(|r| r.0), Some(MAX_ZOOM));
        assert!(tile_range(0, 19, f64::NAN, world.0, world.1).is_some());
    }

    #[test]
    fn keys_only_go_to_their_providers_domain() {
        assert_eq!(key_provider("https://{switch:a,b}.tiles.mapbox.com/v4/x/{zoom}/{x}/{y}.jpg?access_token={apikey}"), "mapbox");
        assert_eq!(key_provider("https://api.mapbox.com:443/styles/{z}?t={apikey}"), "mapbox");
        assert_eq!(key_provider("https://mapbox.com/{z}/{x}/{y}?k={apikey}"), "mapbox");
        // Look-alike hosts get no key of the user's.
        for url in ["https://mapbox.com.evil.net/{z}/{x}/{y}?k={apikey}", "https://notmapbox.com/{z}?k={apikey}", "https://evil.net/mapbox.com/{z}?k={apikey}", "https://mapbox.com@evil.net/{z}?k={apikey}"] {
            assert!(KEY_PROVIDERS.iter().all(|p| key_provider(url) != p.0), "{url}: {}", key_provider(url));
        }
    }

    #[test]
    fn bing_tiles_by_quadkey() {
        // Bing's own example: tile 3,5 at zoom 3 is "213".
        assert_eq!(quadkey(3, 3, 5), "213");
        assert_eq!(quadkey(0, 0, 0), "");
        let meta = r#"{"resourceSets":[{"resources":[{"imageUrl":"http://ecn.{subdomain}.tiles.virtualearth.net/tiles/a{quadkey}.jpeg?g=1","imageUrlSubdomains":["t0","t1"],"zoomMax":21}]}],"statusCode":200}"#;
        let (url, max) = parse_bing_metadata(meta).unwrap();
        assert_eq!((url.as_str(), max), ("https://ecn.{switch:t0,t1}.tiles.virtualearth.net/tiles/a{quadkey}.jpeg?g=1", 21));
        let s = Source { url, ..Source::simple("b", "B", "", 21, "", "photo") };
        assert_eq!(s.tile_url(3, 3, 5), "https://ecn.t0.tiles.virtualearth.net/tiles/a213.jpeg?g=1");
        let refused = r#"{"errorDetails":["Access was denied. You may have entered your credentials incorrectly."],"resourceSets":[],"statusCode":401}"#;
        assert!(parse_bing_metadata(refused).unwrap_err().contains("Access was denied"));
    }

    #[test]
    fn addresses_as_pasted() {
        assert_eq!(parse_address(" tms[22]:https://t/{zoom}/{x}/{y}.png "), ("https://t/{zoom}/{x}/{y}.png".to_string(), false, Some(22)));
        assert_eq!(parse_address("tms[1,19]:https://t/{z}/{x}/{y}"), ("https://t/{z}/{x}/{y}".to_string(), false, Some(19)));
        assert_eq!(parse_address("wms:https://w/?SERVICE=WMS&BBOX={bbox}"), ("https://w/?SERVICE=WMS&BBOX={bbox}".to_string(), true, None));
        assert!(parse_address("https://w/?bbox={bbox}").1, "a {{bbox}} means WMS");
        assert_eq!(address_problem("https://t/{zoom}/{x}/{y}.png", false), None);
        assert_eq!(address_problem("https://t/{quadkey}.jpg", false), None);
        assert!(address_problem("https://t/tiles.png", false).is_some());
        assert!(address_problem("t/{z}/{x}/{y}", false).is_some());
        assert!(address_problem("https://w/?x", true).is_some());
    }

    #[test]
    fn azure_maps_takes_the_users_key() {
        let s = keyed_sources().into_iter().find(|s| s.id == "AzureMapsImagery").unwrap();
        assert_eq!(s.needs_key.as_deref(), Some("azure"));
        assert!(KEY_PROVIDERS.iter().any(|p| p.0 == "azure"));
        let k = s.with_key("abc");
        assert!(k.needs_key.is_none());
        assert_eq!(k.tile_url(3, 4, 5), "https://atlas.microsoft.com/map/tile?api-version=2024-04-01&tilesetId=microsoft.imagery&zoom=3&x=4&y=5&tileSize=256&subscription-key=abc");
    }
}
