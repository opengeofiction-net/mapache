//! Signing in to an OSM server with OAuth 2 (authorization code + PKCE).
//!
//! Mapache is a public client: it has a client id but no secret. The flow:
//! open the server's authorize page in the browser, receive the code on a
//! loopback address (`http://127.0.0.1:8765/callback`), exchange it for a
//! token. Nothing but the token is ever stored, and no password passes
//! through the app.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::time::{Duration, Instant};

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::url::{decode_form, encode};

/// An OSM server: the website (for OAuth) and its API.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Server {
    pub name: String,
    pub web: String,
}

/// The OAuth client id to sign in to `server` with: the registration built
/// in from `MAPACHE_OSM_CLIENT_ID_LIVE`/`_DEV`/`_OGF` (`build.rs`). None
/// for other servers, or a build made without one: it can't sign in there.
pub fn client_id(server: &Server) -> Option<&'static str> {
    let id = if server.is_live() {
        env!("MAPACHE_BUILT_CLIENT_ID_LIVE")
    } else if server.web == Server::dev().web {
        env!("MAPACHE_BUILT_CLIENT_ID_DEV")
    } else if server.is_ogf() {
        env!("MAPACHE_BUILT_CLIENT_ID_OGF")
    } else {
        ""
    };
    (!id.is_empty()).then_some(id)
}

impl Server {
    /// The development server: a sandbox where test edits do no harm.
    pub fn dev() -> Self {
        Server { name: "OSM development server".into(), web: "https://master.apis.dev.openstreetmap.org".into() }
    }
    pub fn live() -> Self {
        Server { name: "OpenStreetMap".into(), web: "https://www.openstreetmap.org".into() }
    }
    /// OpenGeofiction: a world of fictional countries mapped with the OSM
    /// software. Its data is its own (never OpenStreetMap's: copying
    /// between the two is against both sites' rules), with an Overpass
    /// and a Nominatim of its own.
    pub fn ogf() -> Self {
        Server { name: "OpenGeofiction".into(), web: OGF_WEB.into() }
    }
    /// The servers Mapache knows, in the order Settings shows them: the
    /// development server, openstreetmap.org, OpenGeofiction.
    pub fn known() -> [Server; 3] {
        [Server::dev(), Server::live(), Server::ogf()]
    }
    pub fn api(&self) -> String {
        if self.web == "https://www.openstreetmap.org" {
            crate::api::DEFAULT_API.to_string()
        } else {
            format!("{}/api/0.6", self.web)
        }
    }
    pub fn is_live(&self) -> bool {
        self.web == Server::live().web
    }
    pub fn is_ogf(&self) -> bool {
        self.web == OGF_WEB
    }
    /// A map people use (openstreetmap.org, OpenGeofiction), where uploads
    /// are for real: asked before switching to, and shown so.
    pub fn is_real(&self) -> bool {
        self.is_live() || self.is_ogf()
    }
    /// By its web address: openstreetmap.org, the development server,
    /// OpenGeofiction, or another one named by its address.
    pub fn by_web(web: &str) -> Server {
        let web = web.trim_end_matches('/');
        // OpenGeofiction answers on www. too.
        let web = if web == "https://www.opengeofiction.net" { OGF_WEB } else { web };
        Server::known().into_iter().find(|s| s.web == web).unwrap_or_else(|| Server { name: web.to_string(), web: web.to_string() })
    }
    /// How actions, journals and settings name it: "live", "dev", "ogf",
    /// or its web address for any other (never taken for one of those).
    pub fn key(&self) -> String {
        match self.web.as_str() {
            w if w == Server::live().web => "live".into(),
            w if w == Server::dev().web => "dev".into(),
            OGF_WEB => "ogf".into(),
            w => w.to_string(),
        }
    }
    /// The server a key names ([`key`](Self::key)): "live", "dev", "ogf"
    /// or a web address (http or https).
    pub fn from_key(k: &str) -> Option<Server> {
        match k {
            "live" => Some(Server::live()),
            "dev" => Some(Server::dev()),
            "ogf" => Some(Server::ogf()),
            w if w.starts_with("https://") || w.starts_with("http://") => Some(Server::by_web(w)),
            _ => None,
        }
    }
    /// The server a site belongs to, from a remote control request's
    /// origin or referer (`https://opengeofiction.net/…`): OpenGeofiction
    /// for its own sites (the map, its wiki, its overpass turbo), else
    /// None.
    pub fn of_site(origin: &str) -> Option<Server> {
        let rest = origin.strip_prefix("https://").or_else(|| origin.strip_prefix("http://"))?;
        let host = rest.split(['/', ':', '?', '#']).next().unwrap_or("").to_ascii_lowercase();
        (host == "opengeofiction.net" || host.ends_with(".opengeofiction.net")).then(Server::ogf)
    }
    /// The Overpass endpoint with this server's data, if there is one:
    /// on openstreetmap.org the instance chosen in Settings
    /// ([`crate::overpass::endpoint`]), on OpenGeofiction its own
    /// ([`crate::overpass::OGF`]). The development server has none.
    pub fn overpass(&self) -> Option<String> {
        if self.is_ogf() {
            Some(crate::overpass::OGF.to_string())
        } else {
            self.is_live().then(crate::overpass::endpoint)
        }
    }
    /// The Nominatim search endpoint for this server's places: its own on
    /// OpenGeofiction, else openstreetmap.org's.
    pub fn nominatim(&self) -> &'static str {
        if self.is_ogf() { crate::geocode::OGF_NOMINATIM } else { crate::geocode::NOMINATIM }
    }
}

/// OpenGeofiction's website (and OAuth), its API under `/api/0.6`.
pub const OGF_WEB: &str = "https://opengeofiction.net";

/// Not 8111/8112: JOSM's remote control listens there, and people often
/// run both editors.
pub const REDIRECT_PORT: u16 = 8765;
pub const REDIRECT_URI: &str = "http://127.0.0.1:8765/callback";
/// Asked at sign-in: user details and editing the map. The app
/// registration on the server must allow both, or the server refuses the
/// whole sign-in (with its own error page: "The requested scope is
/// invalid").
pub const SCOPES: &str = "read_prefs write_api";
/// Asked by "Sign in to write notes…": also writing notes, which the
/// registration must allow too ("Modify notes").
pub const SCOPES_WITH_NOTES: &str = "read_prefs write_api write_notes";
/// Asked by "Sign in to comment…": also commenting on changesets, which
/// the registration must allow ("Comment on changesets").
pub const SCOPES_WITH_COMMENTS: &str = "read_prefs write_api write_changeset_comments";
/// Notes and changeset comments both.
pub const SCOPES_ALL: &str = "read_prefs write_api write_notes write_changeset_comments";
/// Reading the mapper's GPS traces (theirs, private ones too), which the
/// registration must allow ("Read your GPS traces").
pub const READ_GPX: &str = "read_gpx";

/// The scopes to ask for to add `scope` to an account's `permissions`
/// (as the server lists them: `allow_write_notes`…), so signing in again
/// for one doesn't lose the others.
pub fn scopes_adding(permissions: &[String], scope: &str) -> String {
    let mut out: Vec<&str> = SCOPES.split(' ').collect();
    for p in permissions.iter().filter_map(|p| p.strip_prefix("allow_")).chain([scope]) {
        if !out.contains(&p) {
            out.push(p);
        }
    }
    out.join(" ")
}

fn b64url(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        let chars = c.len() + 1;
        for i in 0..chars {
            out.push(A[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    out
}

fn random_token() -> Result<String, String> {
    let mut b = [0u8; 32];
    getrandom::fill(&mut b).map_err(|e| format!("no random source: {e}"))?;
    Ok(b64url(&b))
}


/// One sign-in attempt: the URL to open and what is needed to finish it.
pub struct Pending {
    pub server: Server,
    pub client_id: String,
    pub url: String,
    state: String,
    verifier: String,
}

pub fn start(server: &Server, client_id: &str) -> Result<Pending, String> {
    start_with(server, client_id, SCOPES)
}

pub fn start_with(server: &Server, client_id: &str, scopes: &str) -> Result<Pending, String> {
    let verifier = random_token()?;
    let state = random_token()?;
    let challenge = b64url(&Sha256::digest(verifier.as_bytes()));
    let url = format!(
        "{}/oauth2/authorize?response_type=code&client_id={}&redirect_uri={}&scope={}&state={}&code_challenge={}&code_challenge_method=S256",
        server.web,
        encode(client_id),
        encode(REDIRECT_URI),
        encode(scopes),
        state,
        challenge
    );
    Ok(Pending { server: server.clone(), client_id: client_id.into(), url, state, verifier })
}

/// Parse `GET /callback?code=…&state=… HTTP/1.1` into (code, state), or
/// the server's error.
pub fn parse_callback(request_line: &str) -> Result<(String, String), String> {
    let target = request_line.split_whitespace().nth(1).ok_or("malformed request")?;
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    if path != "/callback" {
        return Err(format!("unexpected path {path}"));
    }
    let mut code = None;
    let mut state = None;
    let mut error = None;
    for pair in query.split('&') {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        match k {
            "code" => code = Some(decode_form(v)),
            "state" => state = Some(decode_form(v)),
            "error" | "error_description" => error = Some(decode_form(v)),
            _ => {}
        }
    }
    if let Some(e) = error {
        if e.contains("invalid_scope") || e.contains("scope") {
            return Err("sign-in refused: the app registration this build uses doesn't allow every permission Mapache asks for (its owner can allow them in OAuth 2 applications on the server)".into());
        }
        return Err(format!("sign-in refused: {e}"));
    }
    Ok((code.ok_or("no code in the callback")?, state.ok_or("no state in the callback")?))
}

const PAGE: &str = "<!doctype html><meta charset=utf-8><title>Signed in</title>\
<body style='font:16px system-ui;background:#2b2b2b;color:#ddd;display:grid;place-items:center;height:90vh'>\
<div><h2>MSG</h2><p>You can close this tab and return to the editor.</p></div>";

/// Wait for the browser to come back with the code (blocking; call it off
/// the UI thread). Gives up after `timeout` or when `cancel` is set.
pub fn wait_for_code(p: &Pending, timeout: Duration, cancelled: impl Fn() -> bool) -> Result<String, String> {
    let listener = TcpListener::bind(("127.0.0.1", REDIRECT_PORT)).map_err(|e| format!("cannot listen on port {REDIRECT_PORT}: {e}"))?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let t0 = Instant::now();
    loop {
        if cancelled() {
            return Err("cancelled".into());
        }
        if t0.elapsed() > timeout {
            return Err("sign-in timed out".into());
        }
        let (mut stream, _) = match listener.accept() {
            Ok(s) => s,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
            Err(e) => return Err(e.to_string()),
        };
        stream.set_nonblocking(false).ok();
        stream.set_read_timeout(Some(Duration::from_secs(5))).ok();
        let mut line = String::new();
        BufReader::new(&stream).read_line(&mut line).ok();
        // Browsers also ask for /favicon.ico; ignore anything but the callback.
        if !line.contains("/callback") {
            let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            continue;
        }
        let result = callback_result(&p.state, &line);
        let msg = match &result {
            Some(Ok(_)) => "Signed in".to_string(),
            Some(Err(e)) => format!("Sign-in failed: {e}"),
            None => "This is not the answer to the sign-in in progress".to_string(),
        };
        let body = PAGE.replace("MSG", &crate::osm_xml::esc(&msg));
        let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        if let Some(result) = result {
            return result;
        }
    }
}

/// What a request to the callback means for the sign-in waiting with
/// `state`: the code, the server's refusal, or None when it isn't the
/// answer to this sign-in (another state: an old tab, another sign-in; or
/// a code without state, which could be forged), which mustn't end it.
///
/// A refusal with no state at all ends it: some servers leave the state
/// out of their error answers, and waiting for the timeout instead tells
/// the user nothing. The price: a page poking at the port can end a
/// sign-in in progress (never complete one), and the user signs in again.
fn callback_result(state: &str, request_line: &str) -> Option<Result<String, String>> {
    let target = request_line.split_whitespace().nth(1)?;
    let query = target.split_once('?').map_or("", |(_, q)| q);
    let theirs = query.split('&').find_map(|kv| kv.strip_prefix("state=")).map(decode_form);
    let refusal = query.split('&').any(|kv| kv.starts_with("error="));
    match theirs.as_deref() {
        Some(s) if s == state => Some(parse_callback(request_line).map(|(code, _)| code)),
        None if refusal => Some(Err(parse_callback(request_line).err().unwrap_or_else(|| "refused".into()))),
        _ => None,
    }
}

/// Status codes are answers here (the server's reason is in the body).
use crate::http::status_agent as agent;

/// Exchange the code for an access token.
pub fn finish(p: &Pending, code: &str) -> Result<String, String> {
    let r = agent()
        .post(&format!("{}/oauth2/token", p.server.web))
        .send_form([
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", REDIRECT_URI),
            ("client_id", p.client_id.as_str()),
            ("code_verifier", p.verifier.as_str()),
        ])
        ;
    let body = crate::http::ok_body(r, 1 << 20, "token request", &[])?;
    let v: Value = serde_json::from_str(&body).map_err(|e| format!("token answer: {e}"))?;
    v["access_token"].as_str().map(str::to_string).ok_or_else(|| "no access token in the answer".into())
}

/// Who the token is: the user's id (the same for good) and display name
/// (which they may change). Also checks the token works.
pub fn user_details(server: &Server, token: &str) -> Result<(u64, String), String> {
    let r = agent()
        .get(&format!("{}/user/details.json", server.api()))
        .header("Authorization", &format!("Bearer {token}"))
        .call();
    let (status, body) = crate::http::status_body(r, 1 << 20, "user details")?;
    if status != 200 {
        return Err(format!("the server refused the token ({status})"));
    }
    let v: Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
    match (v["user"]["id"].as_u64(), v["user"]["display_name"].as_str()) {
        (Some(id), Some(name)) => Ok((id, name.to_string())),
        _ => Err("no user in the answer".into()),
    }
}

/// The whole sign-in: `open` shows the URL to the user (a browser), then
/// waits up to `timeout` for the callback. Returns the token (who it is:
/// [`user_details`]).
pub fn sign_in(server: &Server, client_id: &str, scopes: &str, open: impl FnOnce(&str), timeout: Duration, cancelled: impl Fn() -> bool) -> Result<String, String> {
    let pending = start_with(server, client_id, scopes)?;
    open(&pending.url);
    let code = wait_for_code(&pending, timeout, cancelled)?;
    finish(&pending, &code)
}

/// What the token may do: allow_read_prefs, allow_write_api,
/// allow_write_notes…
pub fn permissions(server: &Server, token: &str) -> Result<Vec<String>, String> {
    let r = agent()
        .get(&format!("{}/permissions.json", server.api()))
        .header("Authorization", &format!("Bearer {token}"))
        .call();
    let (status, body) = crate::http::status_body(r, 1 << 20, "permissions")?;
    // A refused token has no permissions: say so, don't keep "none".
    if status != 200 {
        return Err(format!("the server refused the token ({status})"));
    }
    let v: Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
    Ok(v["permissions"].as_array().into_iter().flatten().filter_map(|p| p.as_str().map(str::to_string)).collect())
}

/// For uploads: the server may think for minutes over a big part before
/// it answers ([`crate::http::SLOW_READ`]); a total limit would cut an
/// upload that is going well and leave it unsure.
pub(crate) fn authed_agent() -> ureq::Agent {
    crate::http::config(crate::http::SLOW_READ).http_status_as_error(false).build().into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opengeofiction_is_a_server_of_its_own() {
        let ogf = Server::ogf();
        assert_eq!(ogf.key(), "ogf");
        assert_eq!(Server::from_key("ogf"), Some(ogf.clone()));
        assert_eq!(Server::from_key("https://opengeofiction.net/"), Some(ogf.clone()));
        assert_eq!(Server::by_web("https://www.opengeofiction.net"), ogf);
        assert!(ogf.is_real() && !ogf.is_live() && Server::live().is_real() && !Server::dev().is_real());
        assert_eq!(ogf.overpass().as_deref(), Some(crate::overpass::OGF));
        assert_eq!(ogf.nominatim(), crate::geocode::OGF_NOMINATIM);
        assert_eq!(Server::live().nominatim(), crate::geocode::NOMINATIM);
        // Its sites send "Edit" links; openstreetmap.org's and look-alikes don't count.
        for site in ["https://opengeofiction.net", "https://opengeofiction.net/edit?node=1", "https://wiki.opengeofiction.net/index.php", "https://overpass.opengeofiction.net/"] {
            assert_eq!(Server::of_site(site), Some(Server::ogf()), "{site}");
        }
        for site in ["https://www.openstreetmap.org", "https://notopengeofiction.net", "https://opengeofiction.net.example.com/", "opengeofiction.net"] {
            assert_eq!(Server::of_site(site), None, "{site}");
        }
    }

    #[test]
    fn scopes_added_keep_the_others() {
        let had = vec!["allow_read_prefs".to_string(), "allow_write_api".into(), "allow_write_notes".into()];
        assert_eq!(scopes_adding(&had, READ_GPX), "read_prefs write_api write_notes read_gpx");
        assert_eq!(scopes_adding(&[], READ_GPX), "read_prefs write_api read_gpx");
    }

    #[test]
    fn a_client_id_for_the_two_servers_only() {
        assert!(client_id(&Server::by_web("https://osm.example.org")).is_none());
        assert_eq!(client_id(&Server::live()).is_some(), !env!("MAPACHE_BUILT_CLIENT_ID_LIVE").is_empty());
    }

    #[test]
    fn servers_by_key() {
        for s in [Server::live(), Server::dev(), Server::by_web("https://osm.example.org")] {
            assert_eq!(Server::from_key(&s.key()).map(|x| x.web), Some(s.web.clone()), "{}", s.key());
        }
        assert_eq!(Server::by_web("https://osm.example.org").key(), "https://osm.example.org", "not \"dev\"");
        assert_eq!(Server::from_key("https://osm.example.org/").unwrap().web, "https://osm.example.org");
        assert!(Server::from_key("staging").is_none());
    }

    #[test]
    fn pkce_and_urls() {
        // RFC 7636 appendix B.
        let challenge = b64url(&Sha256::digest(b"dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"));
        assert_eq!(challenge, "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        assert_eq!(b64url(b"f"), "Zg");
        assert_eq!(b64url(b"fo"), "Zm8");
        assert_eq!(b64url(b"foo"), "Zm9v");
        let p = start(&Server::dev(), "abc123").unwrap();
        assert!(p.url.starts_with("https://master.apis.dev.openstreetmap.org/oauth2/authorize?response_type=code&client_id=abc123"));
        assert!(p.url.contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A8765%2Fcallback"));
        assert!(p.url.contains("scope=read_prefs%20write_api&"), "notes only when asked for: apps registered without them can sign in");
        assert_eq!(Server::dev().api(), "https://master.apis.dev.openstreetmap.org/api/0.6");
        assert_eq!(Server::live().api(), "https://api.openstreetmap.org/api/0.6");
        assert_eq!(Server::ogf().api(), "https://opengeofiction.net/api/0.6");
    }

    #[test]
    fn callback_parsing() {
        assert_eq!(parse_callback("GET /callback?code=a%2Bb&state=xyz HTTP/1.1").unwrap(), ("a+b".into(), "xyz".into()));
        assert!(parse_callback("GET /callback?error=access_denied HTTP/1.1").unwrap_err().contains("access_denied"));
        assert!(parse_callback("GET /other HTTP/1.1").is_err());
    }

    /// An answer carrying this sign-in's state ends it, and so does a
    /// refusal carrying no state; a code needs the state.
    #[test]
    fn callbacks_for_other_sign_ins_are_ignored() {
        let r = |line: &str| callback_result("s1", line);
        assert_eq!(r("GET /callback?code=abc&state=s1 HTTP/1.1"), Some(Ok("abc".into())));
        assert!(r("GET /callback?error=access_denied&state=s1 HTTP/1.1").unwrap().unwrap_err().contains("access_denied"));
        assert_eq!(r("GET /callback?code=abc&state=other HTTP/1.1"), None);
        assert_eq!(r("GET /callback?code=abc HTTP/1.1"), None);
        assert!(r("GET /callback?error=access_denied HTTP/1.1").unwrap().unwrap_err().contains("access_denied"), "a refusal without state ends it");
        assert_eq!(r("GET /callback?error=x&state=s0 HTTP/1.1"), None);
        assert_eq!(r("garbage"), None);
    }

}
