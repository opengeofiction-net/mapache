//! JOSM-compatible remote control: the "Edit in JOSM" links of
//! openstreetmap.org, Osmose, MapRoulette and other tools send HTTP requests
//! to 127.0.0.1:8111. Mapache answers the same commands, so those links
//! open in it (when JOSM isn't holding the port).
//!
//! The server only reads requests and answers right away; each command
//! goes to the app, which carries it out on its next frame.
//! https://josm.openstreetmap.de/wiki/Help/RemoteControlCommands

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::Duration;

use eframe::egui;
use mapache_core::{BBox, LatLon, OsmId};
use mapache_io::url::decode_form;

pub const PORT: u16 = 8111;
/// The protocol version JOSM reports; tools check it.
const PROTOCOL: (u32, u32) = (1, 13);
/// A client that sends nothing (or too slowly) is let go after this.
const TIMEOUT: Duration = Duration::from_secs(5);
/// The longest request line read (a long `select=` list fits).
const MAX_LINE: usize = 64 * 1024;
/// The most header bytes read (browsers send a few kilobytes).
const MAX_HEADERS: usize = 32 * 1024;
/// Connections served at once; more are closed right away.
const MAX_CONNECTIONS: usize = 8;

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// Download the area (unless `zoom_only`), frame it, select objects.
    /// `server`: the key of the server the data comes from ([`server_for`]).
    LoadAndZoom { bbox: BBox, select: Vec<OsmId>, zoom_only: bool, new_layer: bool, add_tags: Vec<(String, String)>, changeset: ChangesetHints, server: String },
    /// Download these objects and select them (from `server`, as above).
    LoadObject { ids: Vec<OsmId>, new_layer: bool, add_tags: Vec<(String, String)>, changeset: ChangesetHints, server: String },
    /// Open OSM data from a URL. `read_only` (`upload_policy=never` or
    /// `layer_locked`, as the Tasking Manager sends a task's boundary):
    /// a reference layer, named `name`. `origin`: the site that asked.
    Import { url: String, new_layer: bool, name: Option<String>, read_only: bool, origin: Option<String> },
    AddNode { at: LatLon, tags: Vec<(String, String)> },
    AddWay { points: Vec<LatLon>, tags: Vec<(String, String)> },
    Imagery { title: String, url: String, kind: String },
    /// Imagery by its editor-layer-index id (`EsriWorldImagery`), as the
    /// Tasking Manager names a project's imagery.
    ImageryId { id: String },
    OpenFile { path: String },
}

impl Command {
    /// What the request would change or open, said for the user to allow
    /// it first; None for what only shows and downloads (as JOSM, which
    /// confirms adding tags and keeps the rest of these off by default).
    /// Any web page can send these: without asking, a page could edit
    /// the data being worked on, which the next upload would carry.
    pub fn needs_consent(&self) -> Option<String> {
        use crate::i18n::{tr, trf};
        let tag_list = |tags: &[(String, String)]| tags.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(", ");
        Some(match self {
            Command::LoadAndZoom { add_tags, select, .. } | Command::LoadObject { add_tags, ids: select, .. } if !add_tags.is_empty() => {
                let objects = select.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(", ");
                trf("Add the tags {tags} to {objects}", &[("tags", &tag_list(add_tags)), ("objects", &objects)])
            }
            // A source from the vetted catalog, as the user could pick it.
            Command::LoadAndZoom { .. } | Command::LoadObject { .. } | Command::ImageryId { .. } => return None,
            Command::Import { url, read_only: true, name, .. } => trf("Show {name} from {url}, read only", &[("name", &name.as_deref().unwrap_or("")), ("url", url)]),
            Command::Import { url, .. } => trf("Open data from {url}", &[("url", url)]),
            Command::AddNode { tags, .. } if tags.is_empty() => tr("Add a node").to_string(),
            Command::AddNode { tags, .. } => trf("Add a node with {tags}", &[("tags", &tag_list(tags))]),
            Command::AddWay { points, tags } => {
                let n = points.len();
                let way = i18n_points(n);
                if tags.is_empty() { way } else { trf("{way} with {tags}", &[("way", &way), ("tags", &tag_list(tags))]) }
            }
            Command::Imagery { title, url, .. } => trf("Add the imagery {name} from {url}", &[("name", title), ("url", url)]),
            Command::OpenFile { path } => trf("Open the file {path}", &[("path", path)]),
        })
    }
}

fn i18n_points(n: usize) -> String {
    crate::i18n::trn("Add a way of {n} point", "Add a way of {n} points", n)
}

/// The changeset comment a tool suggests for the upload (its suggested
/// source is left out: the user writes the source).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ChangesetHints {
    pub comment: Option<String>,
}

pub struct Remote {
    rx: Receiver<Command>,
    /// Off: requests get a refusal (the port stays ours until restart).
    enabled: Arc<AtomicBool>,
}

impl Remote {
    /// Listen on 127.0.0.1:8111; Err when the port is taken (JOSM running).
    pub fn start(ctx: egui::Context) -> Result<Self, String> {
        let listener = TcpListener::bind(("127.0.0.1", PORT)).map_err(|e| format!("port {PORT}: {e}"))?;
        let (tx, rx) = channel();
        let enabled = Arc::new(AtomicBool::new(true));
        let on = enabled.clone();
        let busy = Arc::new(AtomicUsize::new(0));
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                // Too many at once: this one is closed unanswered.
                let Some(slot) = Slot::take(&busy, MAX_CONNECTIONS) else { continue };
                let (tx, ctx, on) = (tx.clone(), ctx.clone(), on.load(Ordering::Relaxed));
                std::thread::spawn(move || {
                    let _slot = slot;
                    let _ = serve(stream, &tx, &ctx, on, TIMEOUT);
                });
            }
        });
        Ok(Remote { rx, enabled })
    }

    pub fn set_enabled(&self, on: bool) {
        self.enabled.store(on, Ordering::Relaxed);
    }

    /// Commands received since the last call.
    pub fn take(&self) -> Vec<Command> {
        self.rx.try_iter().collect()
    }
}

/// One of the connections served at once; given back when dropped.
struct Slot(Arc<AtomicUsize>);

impl Slot {
    fn take(busy: &Arc<AtomicUsize>, max: usize) -> Option<Slot> {
        let slot = Slot(busy.clone());
        // Over the limit: dropping it gives the place back.
        (busy.fetch_add(1, Ordering::AcqRel) < max).then_some(slot)
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// A line of at most `max` bytes (its end included); longer is an error.
fn read_line_capped(r: &mut impl BufRead, max: usize) -> std::io::Result<String> {
    let mut buf = Vec::new();
    r.take(max as u64 + 1).read_until(b'\n', &mut buf)?;
    if buf.len() > max {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "request too long"));
    }
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

/// The request's target (`/load_and_zoom?…`) and the site that sent it
/// (its `Origin`, else its `Referer`); other headers are read past.
/// A request line or headers too long are refused.
fn read_request(r: &mut impl BufRead) -> std::io::Result<(String, Option<String>)> {
    let line = read_line_capped(r, MAX_LINE)?;
    let mut left = MAX_HEADERS;
    let (mut origin, mut referer) = (None, None);
    loop {
        let h = read_line_capped(r, left)?;
        if h.trim().is_empty() {
            break;
        }
        left -= h.len();
        if let Some((k, v)) = h.split_once(':') {
            let v = v.trim().to_string();
            match k.trim().to_ascii_lowercase().as_str() {
                "origin" if v != "null" => origin = Some(v),
                // Its scheme and host only.
                "referer" => referer = v.splitn(4, '/').take(3).collect::<Vec<_>>().join("/").into(),
                _ => {}
            }
        }
    }
    Ok((line.split_whitespace().nth(1).unwrap_or("/").to_string(), origin.or(referer)))
}

fn serve(mut stream: TcpStream, tx: &Sender<Command>, ctx: &egui::Context, enabled: bool, timeout: Duration) -> std::io::Result<()> {
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let (target, origin) = read_request(&mut reader)?;
    let (status, body) = match handle_from(&target, origin.as_deref()).and_then(|r| if enabled { Ok(r) } else { Err("remote control is turned off in Mapache's settings".into()) }) {
        Ok(Reply::Text(t)) => ("200 OK", t),
        Ok(Reply::Script(t)) => ("200 OK", t),
        Ok(Reply::Command(c)) => {
            let _ = tx.send(c);
            ctx.request_repaint();
            ("200 OK", "OK\r\n".to_string())
        }
        Err(e) => ("400 Bad Request", format!("{e}\r\n")),
    };
    let content_type = if body.starts_with('{') {
        "application/json"
    } else if body.ends_with(')') {
        "application/javascript"
    } else {
        "text/plain; charset=utf-8"
    };
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nAccess-Control-Allow-Origin: *\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

enum Reply {
    Text(String),
    /// A JSONP answer: `callback({...})`.
    Script(String),
    Command(Command),
}

#[cfg(test)]
fn handle(target: &str) -> Result<Reply, String> {
    handle_from(target, None)
}

/// The server a link's ids and area are on, by the site that sent it:
/// "ogf" from OpenGeofiction's sites (the map, its wiki, its overpass
/// turbo), else "live" (openstreetmap.org, Osmose, MapRoulette…).
fn server_for(origin: Option<&str>) -> String {
    origin.and_then(mapache_io::osm_auth::Server::of_site).map_or_else(|| "live".to_string(), |s| s.key())
}

fn handle_from(target: &str, origin: Option<&str>) -> Result<Reply, String> {
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let q: HashMap<String, String> = query
        .split('&')
        .filter(|kv| !kv.is_empty())
        .map(|kv| {
            let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
            (decode_form(k), decode_form(v))
        })
        .collect();
    let get = |k: &str| q.get(k).map(String::as_str).filter(|v| !v.is_empty());
    let num = |k: &str| get(k).and_then(|v| v.parse::<f64>().ok()).ok_or_else(|| format!("missing or bad \"{k}\""));
    let flag = |k: &str| get(k).is_some_and(|v| v == "true");
    let tags = || get("addtags").map(parse_tags).unwrap_or_default();
    let changeset = || ChangesetHints { comment: get("changeset_comment").map(str::to_string) };
    let cmd = match path.trim_end_matches('/') {
        "/version" => {
            let json = format!(
                "{{\"protocolversion\": {{\"major\": {}, \"minor\": {}}}, \"application\": \"Mapache\", \"version\": \"{}\"}}",
                PROTOCOL.0,
                PROTOCOL.1,
                env!("MAPACHE_VERSION")
            );
            // JSONP (the Tasking Manager asks `jsonp=checkJOSM`): only a
            // plain function name is echoed back.
            return Ok(match get("jsonp").filter(|f| f.len() <= 64 && f.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$' || c == '.')) {
                Some(f) => Reply::Script(format!("{f}({json})")),
                None => Reply::Text(json),
            });
        }
        p @ ("/load_and_zoom" | "/zoom") => {
            let (left, right, top, bottom) = (num("left")?, num("right")?, num("top")?, num("bottom")?);
            if LatLon::checked(top, left).zip(LatLon::checked(bottom, right)).is_none() {
                return Err("\"left\", \"right\", \"top\" and \"bottom\" must be degrees within range".into());
            }
            Command::LoadAndZoom {
                bbox: BBox::from_degrees(bottom.min(top), left.min(right), bottom.max(top), left.max(right)),
                select: get("select").map(parse_ids).unwrap_or_default(),
                zoom_only: p == "/zoom",
                new_layer: flag("new_layer"),
                add_tags: tags(),
                changeset: changeset(),
                server: server_for(origin),
            }
        }
        "/load_object" => {
            let ids = get("objects").map(parse_ids).unwrap_or_default();
            if ids.is_empty() {
                return Err("missing \"objects\" (e.g. n123,w45)".into());
            }
            Command::LoadObject { ids, new_layer: flag("new_layer"), add_tags: tags(), changeset: changeset(), server: server_for(origin) }
        }
        "/import" => Command::Import {
            url: get("url").ok_or("missing \"url\"")?.to_string(),
            new_layer: flag("new_layer"),
            name: get("layer_name").map(str::to_string),
            read_only: get("upload_policy") == Some("never") || flag("layer_locked"),
            origin: origin.map(str::to_string),
        },
        "/add_node" => Command::AddNode { at: LatLon::checked(num("lat")?, num("lon")?).ok_or("\"lat\" and \"lon\" must be degrees within range")?, tags: tags() },
        "/add_way" => {
            let points: Vec<LatLon> = get("way")
                .unwrap_or("")
                .split(';')
                .filter_map(|p| {
                    let (a, b) = p.split_once(',')?;
                    LatLon::checked(a.trim().parse().ok()?, b.trim().parse().ok()?)
                })
                .collect();
            if points.len() < 2 {
                return Err("\"way\" needs at least two lat,lon points separated by ;".into());
            }
            Command::AddWay { points, tags: tags() }
        }
        "/imagery" => match (get("url"), get("id")) {
            (None, Some(id)) => Command::ImageryId { id: id.to_string() },
            (url, _) => Command::Imagery {
                title: get("title").unwrap_or("Remote imagery").to_string(),
                url: url.ok_or("missing \"url\" (or \"id\")")?.to_string(),
                kind: get("type").unwrap_or("tms").to_string(),
            },
        },
        "/open_file" => Command::OpenFile { path: get("filename").ok_or("missing \"filename\"")?.to_string() },
        other => return Err(format!("unknown command {other}")),
    };
    Ok(Reply::Command(cmd))
}

/// "n123,w45,r6" (also "node123", "way45").
fn parse_ids(s: &str) -> Vec<OsmId> {
    s.split(',')
        .filter_map(|t| {
            let t = t.trim().to_ascii_lowercase();
            let t = t.replace("node", "n").replace("way", "w").replace("relation", "r");
            t.parse().ok()
        })
        .collect()
}

/// "key=value|key2=value2".
fn parse_tags(s: &str) -> Vec<(String, String)> {
    s.split('|')
        .filter_map(|kv| {
            let (k, v) = kv.split_once('=')?;
            (!k.trim().is_empty()).then(|| (k.trim().to_string(), v.trim().to_string()))
        })
        .collect()
}


#[cfg(test)]
mod tests {
    use super::*;

    /// OpenGeofiction's "Edit" links load from OpenGeofiction; every
    /// other site's from openstreetmap.org.
    #[test]
    fn links_load_from_the_server_of_the_site_that_sent_them() {
        let t = "/load_and_zoom?left=1&right=2&top=2&bottom=1";
        let Ok(Reply::Command(Command::LoadAndZoom { server, .. })) = handle_from(t, Some("https://opengeofiction.net")) else { panic!() };
        assert_eq!(server, "ogf");
        let Ok(Reply::Command(Command::LoadObject { server, .. })) = handle_from("/load_object?objects=n1", Some("https://wiki.opengeofiction.net/index.php/X")) else { panic!() };
        assert_eq!(server, "ogf");
        for origin in [Some("https://www.openstreetmap.org"), Some("https://osmose.openstreetmap.fr"), None] {
            let Ok(Reply::Command(Command::LoadAndZoom { server, .. })) = handle_from(t, origin) else { panic!() };
            assert_eq!(server, "live", "{origin:?}");
        }
    }

    fn cmd(target: &str) -> Command {
        match handle(target) {
            Ok(Reply::Command(c)) => c,
            Ok(Reply::Text(t) | Reply::Script(t)) => panic!("text: {t}"),
            Err(e) => panic!("{e}"),
        }
    }

    #[test]
    fn a_task_boundary_from_the_tasking_manager() {
        // As the Tasking Manager's JOSM button sends it.
        let t = "/import?new_layer=true&layer_name=Boundary+for+task%3A+1+of+TM+Project+%2317232+-+Do+not+edit+or+upload&layer_locked=true&download_policy=never&upload_policy=never&url=https%3A%2F%2Ftasking-manager-production-api.hotosm.org%2Fapi%2Fv2%2Fprojects%2F17232%2Ftasks%2Fqueries%2Fxml%2F%3Ftasks%3D1";
        let Ok(Reply::Command(Command::Import { url, name, read_only, origin, .. })) = handle_from(t, Some("https://tasks.hotosm.org")) else { panic!() };
        assert!(read_only);
        assert_eq!(name.as_deref(), Some("Boundary for task: 1 of TM Project #17232 - Do not edit or upload"));
        assert_eq!(url, "https://tasking-manager-production-api.hotosm.org/api/v2/projects/17232/tasks/queries/xml/?tasks=1");
        assert_eq!(origin.as_deref(), Some("https://tasks.hotosm.org"));
        assert!(!matches!(cmd("/import?url=https%3A%2F%2Fexample.org%2Fa.osm"), Command::Import { read_only: true, .. }));
        // Its check for an editor (JSONP) and the project's imagery by id.
        assert!(matches!(handle("/version?jsonp=checkJOSM"), Ok(Reply::Script(t)) if t.starts_with("checkJOSM({") && t.ends_with("})")));
        assert!(matches!(handle("/version?jsonp=alert(1)"), Ok(Reply::Text(_))));
        let c = cmd("/imagery?id=EsriWorldImagery");
        assert_eq!(c, Command::ImageryId { id: "EsriWorldImagery".into() });
        assert!(c.needs_consent().is_none());
        let req = b"GET /version HTTP/1.1\r\nHost: 127.0.0.1\r\nReferer: https://tasks.hotosm.org/projects/1/map\r\n\r\n";
        assert_eq!(read_request(&mut std::io::Cursor::new(&req[..])).unwrap().1.as_deref(), Some("https://tasks.hotosm.org"));
    }

    #[test]
    fn requests_that_change_data_need_consent() {
        // Showing and downloading: carried out at once.
        assert!(cmd("/load_and_zoom?left=1&right=2&top=2&bottom=1&select=n1").needs_consent().is_none());
        assert!(cmd("/load_object?objects=w12").needs_consent().is_none());
        // Changing data or opening things: asked first.
        for t in [
            "/load_and_zoom?left=1&right=2&top=2&bottom=1&select=n1&addtags=fixme=x",
            "/zoom?left=1&right=2&top=2&bottom=1&select=w5&addtags=name=X",
            "/load_object?objects=w12&addtags=a=b",
            "/import?url=http://192.168.1.1/x.osm",
            "/add_node?lat=1&lon=2",
            "/add_way?way=1,2;1,3",
            "/imagery?url=https://example.com/{z}/{x}/{y}.png",
            "/open_file?filename=/tmp/x.mapache",
        ] {
            assert!(cmd(t).needs_consent().is_some(), "{t}");
        }
    }

    #[test]
    fn load_and_zoom_as_sent_by_openstreetmap_org() {
        let c = cmd("/load_and_zoom?left=-99.135&right=-99.13&top=19.435&bottom=19.43&select=w123,n4&changeset_comment=Fix%20road+names&addtags=highway=residential|name=Calle%20Uno");
        let Command::LoadAndZoom { bbox, select, zoom_only, add_tags, changeset, .. } = c else { panic!() };
        assert!(!zoom_only);
        assert!((bbox.min.lat() - 19.43).abs() < 1e-7 && (bbox.max.lon() + 99.13).abs() < 1e-7);
        assert_eq!(select.iter().map(|i| i.to_string()).collect::<Vec<_>>(), ["w123", "n4"]);
        assert_eq!(changeset.comment.as_deref(), Some("Fix road names"));
        assert_eq!(add_tags[1], ("name".to_string(), "Calle Uno".to_string()));
    }

    #[test]
    fn places_out_of_range_are_refused() {
        for t in ["/add_node?lat=NaN&lon=2", "/add_node?lat=91&lon=2", "/load_and_zoom?left=1&right=200&top=2&bottom=1", "/add_way?way=1,2;inf,3"] {
            assert!(handle(t).is_err(), "{t}");
        }
    }

    #[test]
    fn other_commands_and_errors() {
        assert!(matches!(cmd("/load_object?objects=n1,way2,r3"), Command::LoadObject { ids, .. } if ids.len() == 3));
        assert!(matches!(cmd("/add_way?way=19.4,-99.1;19.41,-99.11&addtags=highway=path"), Command::AddWay { points, .. } if points.len() == 2));
        assert!(matches!(handle("/version"), Ok(Reply::Text(t)) if t.contains("protocolversion")));
        assert!(handle("/load_object").is_err());
        assert!(handle("/frobnicate").is_err());
        assert_eq!(decode_form("a%2Cb+c%"), "a,b c%");
    }

    #[test]
    fn requests_have_bounds() {
        let ok = "GET /version HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n";
        assert_eq!(read_request(&mut std::io::Cursor::new(ok)).unwrap().0, "/version");
        // An endless request line or endless headers are refused, not read on.
        let long = format!("GET /{} HTTP/1.1\r\n\r\n", "a".repeat(MAX_LINE));
        assert!(read_request(&mut std::io::Cursor::new(long)).is_err());
        let many = format!("GET / HTTP/1.1\r\n{}\r\n", "X-A: b\r\n".repeat(MAX_HEADERS / 8 + 1));
        assert!(read_request(&mut std::io::Cursor::new(many)).is_err());
        let one = format!("GET / HTTP/1.1\r\nX: {}\r\n\r\n", "b".repeat(MAX_HEADERS));
        assert!(read_request(&mut std::io::Cursor::new(one)).is_err());
    }

    #[test]
    fn connections_at_once_are_capped() {
        let busy = Arc::new(AtomicUsize::new(0));
        let a = Slot::take(&busy, 2).unwrap();
        let _b = Slot::take(&busy, 2).unwrap();
        assert!(Slot::take(&busy, 2).is_none());
        drop(a);
        assert!(Slot::take(&busy, 2).is_some());
    }

    #[test]
    fn a_silent_client_is_let_go() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let _client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (stream, _) = listener.accept().unwrap();
        let (tx, _rx) = channel();
        let t = std::time::Instant::now();
        // The client never sends a thing: the server gives up on it.
        assert!(serve(stream, &tx, &egui::Context::default(), true, Duration::from_millis(200)).is_err());
        assert!(t.elapsed() < Duration::from_secs(3));
    }
}
