//! Place search with Nominatim (OpenStreetMap's geocoder, or
//! OpenGeofiction's own when that is the server in use: [`set_endpoint`]).
//!
//! Its usage policy: an identifying User-Agent, at most one request per
//! second, and no search-as-you-type. Callers search on explicit request
//! only; `search` enforces the rate itself.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use mapache_core::{BBox, LatLon};
use serde_json::Value;


pub const NOMINATIM: &str = "https://nominatim.openstreetmap.org/search";
/// OpenGeofiction's places (its data is refreshed weekly).
pub const OGF_NOMINATIM: &str = "https://nominatim-api.opengeofiction.net/search";

static ENDPOINT: std::sync::RwLock<&'static str> = std::sync::RwLock::new(NOMINATIM);

/// Where place searches go: the Nominatim with the data of the server in
/// use (`osm_auth::Server::nominatim`). Places from another map would be
/// of no use: OpenGeofiction's are nowhere on Earth.
pub fn set_endpoint(url: &'static str) {
    *ENDPOINT.write().unwrap_or_else(|e| e.into_inner()) = url;
}

/// The Nominatim searched ([`set_endpoint`]).
pub fn endpoint() -> &'static str {
    *ENDPOINT.read().unwrap_or_else(|e| e.into_inner())
}

#[derive(Clone, Debug)]
pub struct Place {
    pub name: String,
    /// "city", "park", "road"…
    pub kind: String,
    pub at: LatLon,
    pub bbox: Option<BBox>,
    /// The OSM object it is, as n123, w45 or r6, when Nominatim says.
    pub osm: Option<String>,
    /// Its outline's outer rings, when asked for and it has one (a
    /// boundary, an area), simplified.
    pub area: Vec<Vec<LatLon>>,
}

impl Place {
    /// As actions answer: name, kind, lat, lon, bbox, id.
    pub fn to_json(&self) -> Value {
        serde_json::json!({
            "name": self.name, "kind": self.kind,
            "lat": self.at.lat(), "lon": self.at.lon(),
            "bbox": self.bbox.map(|b| b.swne()),
            "id": self.osm,
            "area": (!self.area.is_empty()).then(|| self.area.iter().map(|r| r.iter().map(|p| [p.lat(), p.lon()]).collect::<Vec<_>>()).collect::<Vec<_>>()),
        })
    }
}


/// Search places by name. Blocks (call it off the UI thread).
pub fn search(query: &str) -> Result<Vec<Place>, String> {
    search_with(query, false)
}

/// `search`, with each place's outline when `outline` (simplified to
/// about 5 m).
pub fn search_with(query: &str, outline: bool) -> Result<Vec<Place>, String> {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    {
        let mut last = LAST.lock().unwrap();
        if let Some(t) = *last {
            let wait = Duration::from_secs(1).saturating_sub(t.elapsed());
            std::thread::sleep(wait);
        }
        *last = Some(Instant::now());
    }
    let extra = if outline { "&polygon_geojson=1&polygon_threshold=0.00005" } else { "" };
    let url = format!("{}?q={}&format=jsonv2&limit=8{extra}", endpoint(), crate::url::encode_form(query.trim()));
    let body = crate::http::get_text(&url, "place search failed")?;
    parse(&body)
}

pub fn parse(body: &str) -> Result<Vec<Place>, String> {
    let v: Value = serde_json::from_str(body).map_err(|e| format!("place search: {e}"))?;
    let num = |x: &Value| x.as_str().and_then(|s| s.parse::<f64>().ok()).or_else(|| x.as_f64());
    Ok(v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| {
            let at = LatLon::from_degrees(num(&p["lat"])?, num(&p["lon"])?);
            // boundingbox: [south, north, west, east] as strings.
            let bbox = p["boundingbox"].as_array().and_then(|b| {
                let v: Vec<f64> = b.iter().filter_map(num).collect();
                (v.len() == 4).then(|| BBox::from_degrees(v[0], v[2], v[1], v[3]))
            });
            Some(Place {
                name: p["display_name"].as_str().unwrap_or("").to_string(),
                kind: p["type"].as_str().or(p["addresstype"].as_str()).unwrap_or("").replace('_', " "),
                at,
                bbox,
                area: outer_rings(&p["geojson"]),
                osm: match (p["osm_type"].as_str(), p["osm_id"].as_u64()) {
                    (Some("node"), Some(id)) => Some(format!("n{id}")),
                    (Some("way"), Some(id)) => Some(format!("w{id}")),
                    (Some("relation"), Some(id)) => Some(format!("r{id}")),
                    _ => None,
                },
            })
        })
        .collect())
}

/// A GeoJSON Polygon's or MultiPolygon's outer rings (empty for others).
fn outer_rings(g: &Value) -> Vec<Vec<LatLon>> {
    let ring = |r: &Value| -> Vec<LatLon> { r.as_array().into_iter().flatten().filter_map(|p| Some(LatLon::from_degrees(p.get(1)?.as_f64()?, p.get(0)?.as_f64()?))).collect() };
    let polys: Vec<&Value> = match g["type"].as_str() {
        Some("Polygon") => vec![&g["coordinates"]],
        Some("MultiPolygon") => g["coordinates"].as_array().map(|a| a.iter().collect()).unwrap_or_default(),
        _ => Vec::new(),
    };
    polys.iter().filter_map(|p| p.get(0)).map(ring).filter(|r| r.len() >= 3).collect()
}

/// "19.43, -99.13" or "19.43 -99.13" → a coordinate, if the text is one.
pub fn parse_coordinates(s: &str) -> Option<LatLon> {
    let parts: Vec<f64> = s
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|p| !p.is_empty())
        .map(|p| p.parse().ok())
        .collect::<Option<_>>()?;
    match parts.as_slice() {
        [lat, lon] if lat.abs() <= 90.0 && lon.abs() <= 180.0 => Some(LatLon::from_degrees(*lat, *lon)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nominatim_results() {
        let body = r#"[{"lat":"19.4326296","lon":"-99.1331785","type":"square","display_name":"Zócalo, Centro, Ciudad de México",
                        "boundingbox":["19.4317","19.4335","-99.1342","-99.1321"]}]"#;
        let r = parse(body).unwrap();
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].kind, "square");
        let b = r[0].bbox.unwrap();
        assert!((b.min.lat() - 19.4317).abs() < 1e-9 && (b.max.lon() + 99.1321).abs() < 1e-9);
        assert!(r[0].area.is_empty() && r[0].osm.is_none());
    }

    #[test]
    fn an_outline_and_the_object() {
        let body = r#"[{"lat":"0.5","lon":"0.5","type":"administrative","display_name":"A","osm_type":"relation","osm_id":6,
                        "geojson":{"type":"MultiPolygon","coordinates":[[[[0,0],[1,0],[1,1],[0,0]]],[[[2,2],[3,2],[3,3],[2,2]]]]}}]"#;
        let r = parse(body).unwrap();
        assert_eq!(r[0].osm.as_deref(), Some("r6"));
        assert_eq!(r[0].area.len(), 2, "two outer rings");
        assert_eq!(r[0].area[0][1], LatLon::from_degrees(0.0, 1.0), "GeoJSON is lon, lat");
    }

    #[test]
    fn coordinates_and_encoding() {
        assert!(parse_coordinates("19.4326, -99.1332").is_some());
        assert!(parse_coordinates("19.4326 -99.1332").is_some());
        assert!(parse_coordinates("Zócalo").is_none());
        assert!(parse_coordinates("200, 5").is_none());
        assert_eq!(crate::url::encode_form("Zócalo CDMX"), "Z%C3%B3calo+CDMX");
    }
}
