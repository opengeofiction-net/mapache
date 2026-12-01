//! Lucide icons (ISC license) rendered from the Lucide icon font.
//! Any tool or action can name any Lucide icon; unknown names show nothing.

use std::collections::HashMap;
use std::sync::OnceLock;

const TABLE: &str = include_str!("../assets/fonts/lucide-codepoints.txt");

fn table() -> &'static HashMap<&'static str, char> {
    static T: OnceLock<HashMap<&'static str, char>> = OnceLock::new();
    T.get_or_init(|| {
        TABLE
            .lines()
            .filter(|l| !l.starts_with('#'))
            .filter_map(|l| {
                let (name, hex) = l.split_once(' ')?;
                Some((name, char::from_u32(u32::from_str_radix(hex.trim(), 16).ok()?)?))
            })
            .collect()
    })
}

/// The glyph for a Lucide icon name, as a string usable in any label.
pub fn icon(name: &str) -> String {
    table().get(name).map(|c| c.to_string()).unwrap_or_default()
}

/// "icon  label"
pub fn with(name: &str, label: &str) -> String {
    let i = icon(name);
    if i.is_empty() {
        label.to_string()
    } else {
        format!("{i}  {label}")
    }
}

/// Shortcut as users expect to read it: "⇧⌘Z", "⇧Y", "⌫" on macOS,
/// "Ctrl+Shift+Z" elsewhere.
pub fn shortcut(s: &str) -> String {
    if cfg!(target_os = "macos") {
        mac_shortcut(s)
    } else {
        s.split('+').map(|p| if p == "Cmd" { "Ctrl" } else { key_symbol(p) }).collect::<Vec<_>>().join("+")
    }
}

/// A shortcut as macOS writes it: modifier symbols in Apple's order
/// (⌥ ⇧ ⌘, as the menu bar shows them, whatever order `s` gives),
/// then the key: "Cmd+Shift+U" → "⇧⌘U".
fn mac_shortcut(s: &str) -> String {
    let rank = |p: &str| match p {
        "Alt" => Some(0),
        "Shift" => Some(1),
        "Cmd" | "Ctrl" => Some(2),
        _ => None,
    };
    let mut mods: Vec<&str> = s.split('+').filter(|p| rank(p).is_some()).collect();
    mods.sort_by_key(|p| rank(p));
    mods.dedup_by_key(|p| rank(p));
    let keys = s.split('+').filter(|p| rank(p).is_none()).map(|p| match p {
        "Delete" | "Backspace" => "⌫",
        "Escape" => "Esc",
        "Home" => "↖",
        other => key_symbol(other),
    });
    mods.iter()
        .map(|p| match *p {
            "Alt" => "⌥",
            "Shift" => "⇧",
            _ => "⌘",
        })
        .chain(keys)
        .collect()
}

/// "Comma" → ",", "Backslash" → "\\"…
fn key_symbol(name: &str) -> &str {
    eframe::egui::Key::from_name(name).map(|k| k.symbol_or_name()).unwrap_or(name)
}

/// The app icon at 512 px: the raccoon art cut to the macOS rounded square
/// (corner radius 22.4% of the side, close to what macOS does with
/// Mapache.icon), edge antialiased.
pub fn app_icon() -> (Vec<u8>, u32, u32) {
    let img = image::load_from_memory(include_bytes!("../assets/icon/Mapache.icon/Assets/mapache.png")).expect("bundled icon").to_rgba8();
    let img = image::imageops::resize(&img, 512, 512, image::imageops::FilterType::Lanczos3);
    let (w, h) = img.dimensions();
    let mut px = img.into_raw();
    let half = w as f32 / 2.0;
    let radius = w as f32 * 0.224;
    for y in 0..h {
        for x in 0..w {
            // Signed distance to the rounded square (negative inside).
            let qx = (x as f32 + 0.5 - half).abs() - (half - radius);
            let qy = (y as f32 + 0.5 - half).abs() - (half - radius);
            let d = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - radius;
            let a = (0.5 - d).clamp(0.0, 1.0);
            let i = ((y * w + x) * 4 + 3) as usize;
            px[i] = (px[i] as f32 * a) as u8;
        }
    }
    (px, w, h)
}

/// The icon eframe gives the window. On macOS that is also the Dock icon,
/// so the icon gets the margins of the macOS icon grid (824 of 1024 px)
/// to sit at the size of other apps. Inside Mapache.app it is empty (eframe
/// then leaves the Dock alone) and the bundle's compiled icon
/// (scripts/make-icon.sh) shows instead.
pub fn window_icon() -> eframe::egui::IconData {
    use eframe::egui::IconData;
    let (rgba, width, height) = app_icon();
    if !cfg!(target_os = "macos") {
        return IconData { rgba, width, height };
    }
    let in_bundle = std::env::current_exe().is_ok_and(|p| p.to_string_lossy().contains(".app/Contents/MacOS/"));
    if in_bundle {
        return IconData::default();
    }
    let badge = image::RgbaImage::from_raw(width, height, rgba).expect("icon size");
    let side = width * 824 / 1024;
    let badge = image::imageops::resize(&badge, side, side, image::imageops::FilterType::Lanczos3);
    let mut canvas = image::RgbaImage::new(width, height);
    let offset = ((width - side) / 2) as i64;
    image::imageops::overlay(&mut canvas, &badge, offset, offset);
    IconData { rgba: canvas.into_raw(), width, height }
}

/// A relation's icon (Lucide): routes by what travels
/// them, areas by what they are, boundaries by kind, then the other
/// relation types.
/// An object's icon by kind: a point, a line, a relation by its type (a
/// relation not downloaded: the generic one).
pub fn prim(ds: &mapache_core::DataSet, p: mapache_core::Prim) -> &'static str {
    match p {
        mapache_core::Prim::Node(_) => "map-pin",
        mapache_core::Prim::Way(_) => "spline",
        mapache_core::Prim::Relation(_) if !ds.meta(p).is_incomplete() => relation(ds, p),
        mapache_core::Prim::Relation(_) => "network",
    }
}

pub fn relation(ds: &mapache_core::DataSet, p: mapache_core::Prim) -> &'static str {
    let t = |k| ds.tag(p, k);
    let route = |m: Option<&str>| match m {
        Some("bus" | "minibus" | "trolleybus" | "coach" | "share_taxi") => Some("bus"),
        Some("tram") => Some("tram-front"),
        Some("train" | "light_rail" | "subway" | "monorail" | "funicular") => Some("train-front"),
        Some("ferry") => Some("ship"),
        Some("aerialway") => Some("cable-car"),
        Some("bicycle" | "mtb") => Some("bike"),
        Some("hiking" | "foot" | "walking" | "running" | "fitness_trail") => Some("footprints"),
        Some("road") => Some("road"),
        Some("railway" | "tracks") => Some("train-track"),
        Some("power") => Some("zap"),
        Some("pipeline") => Some("droplet"),
        Some("canoe" | "boat") => Some("sailboat"),
        Some("piste" | "ski") => Some("mountain-snow"),
        Some("detour") => Some("split"),
        _ => None,
    };
    let boundary = || match t("boundary") {
        Some("political") => "flag",
        Some("postal_code") => "mail",
        Some("protected_area" | "national_park") => "shield-check",
        Some("maritime") => "anchor",
        Some("administrative") => "landmark",
        _ => "map",
    };
    // A multipolygon by its main tag.
    let area = || {
        if t("building").is_some() {
            "building-2"
        } else if matches!(t("natural"), Some("water" | "bay" | "wetland")) || t("water").is_some() || matches!(t("landuse"), Some("reservoir" | "basin")) || t("waterway").is_some() {
            "waves"
        } else if matches!(t("natural"), Some("wood")) || matches!(t("landuse"), Some("forest")) {
            "trees"
        } else if matches!(t("leisure"), Some("park" | "garden" | "nature_reserve")) {
            "tree-deciduous"
        } else if t("boundary").is_some() {
            boundary()
        } else if t("landuse").is_some() {
            "land-plot"
        } else if t("natural").is_some() {
            "mountain"
        } else if t("place").is_some() {
            "map-pinned"
        } else {
            "shapes"
        }
    };
    if matches!(t("public_transport"), Some("stop_area" | "stop_area_group")) {
        return "signpost";
    }
    match t("type") {
        Some("route") => route(t("route")).unwrap_or("route"),
        Some("route_master") => route(t("route_master")).unwrap_or("folder-tree"),
        Some("multipolygon") => area(),
        Some("boundary") => boundary(),
        Some(r) if r == "restriction" || r.starts_with("restriction:") => "ban",
        Some("site") => "map-pinned",
        Some("associatedStreet" | "street") => "milestone",
        Some("waterway") => "waves",
        Some("enforcement") => "camera",
        Some("building") => "building-2",
        Some("destination_sign") => "signpost-big",
        Some("connectivity") => "merge",
        Some("network") => "share-2",
        Some("collection") => "layers",
        _ => "network",
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn mac_shortcuts_in_apples_order() {
        use super::mac_shortcut;
        assert_eq!(mac_shortcut("Cmd+Shift+U"), "⇧⌘U");
        assert_eq!(mac_shortcut("Cmd+Alt+V"), "⌥⌘V");
        assert_eq!(mac_shortcut("Cmd+Shift+Alt+B"), "⌥⇧⌘B");
        assert_eq!(mac_shortcut("Shift+Y"), "⇧Y");
        assert_eq!(mac_shortcut("Cmd+K"), "⌘K");
        assert_eq!(mac_shortcut("Backspace"), "⌫");
        assert_eq!(mac_shortcut("Ctrl+Z"), "⌘Z");
    }

    #[test]
    fn app_icon_is_masked() {
        let (px, w, h) = super::app_icon();
        assert_eq!((w, h), (512, 512));
        assert_eq!(px[((8 * w + 8) * 4 + 3) as usize], 0, "rounded corner is transparent");
        assert_eq!(px[3], 0, "corner is transparent");
        let mid = ((256 * w + 256) * 4 + 3) as usize;
        assert_eq!(px[mid], 255, "center is opaque");
        if let Ok(path) = std::env::var("MAPACHE_ICON_OUT") {
            crate::pictures::write_png(std::path::Path::new(&path), w, h, &px).unwrap();
        }
    }
}

#[cfg(test)]
mod relation_tests {
    use mapache_core::{DataSet, Meta, Prim};

    #[test]
    fn relation_icons_by_kind() {
        let mut ds = DataSet::new();
        let mut rel = |tags: &[(&str, &str)]| {
            let t = ds.make_tags(tags.iter().copied());
            let id = ds.relation_indices().count() as i64 + 1;
            Prim::Relation(ds.load_relation(Meta { id, ..Default::default() }, t, Vec::new()))
        };
        let cases = [
            (rel(&[("type", "route"), ("route", "trolleybus")]), "bus"),
            (rel(&[("type", "route_master"), ("route_master", "subway")]), "train-front"),
            (rel(&[("type", "route"), ("route", "hiking")]), "footprints"),
            (rel(&[("type", "route"), ("route", "bicycle")]), "bike"),
            (rel(&[("type", "route"), ("route", "road")]), "road"),
            (rel(&[("type", "multipolygon"), ("building", "yes")]), "building-2"),
            (rel(&[("type", "multipolygon"), ("natural", "water")]), "waves"),
            (rel(&[("type", "multipolygon"), ("landuse", "forest")]), "trees"),
            (rel(&[("type", "multipolygon"), ("landuse", "residential")]), "land-plot"),
            (rel(&[("type", "boundary"), ("boundary", "administrative")]), "landmark"),
            (rel(&[("type", "boundary"), ("boundary", "postal_code")]), "mail"),
            (rel(&[("type", "restriction"), ("restriction", "no_left_turn")]), "ban"),
            (rel(&[("type", "public_transport"), ("public_transport", "stop_area")]), "signpost"),
            (rel(&[("type", "associatedStreet")]), "milestone"),
            (rel(&[("type", "something")]), "network"),
        ];
        for (p, icon) in cases {
            assert_eq!(super::relation(&ds, p), icon, "{:?}", ds.tag(p, "type"));
            assert!(!super::icon(icon).is_empty(), "{icon} is in the icon font");
        }
    }
}

/// A server's icon: a globe for openstreetmap.org, a map for
/// OpenGeofiction, a flask for the development server (and others).
pub fn server_icon(s: &mapache_io::osm_auth::Server) -> &'static str {
    if s.is_live() {
        "globe"
    } else if s.is_ogf() {
        "map"
    } else {
        "flask-conical"
    }
}
