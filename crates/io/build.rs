include!("../../build/version.rs");

fn main() {
    emit_version();
    emit_contact();
    emit_client_ids();
}

/// The OAuth 2 client ids of an app registration on openstreetmap.org, on
/// the development server and on OpenGeofiction, built in from
/// MAPACHE_OSM_CLIENT_ID_LIVE, MAPACHE_OSM_CLIENT_ID_DEV and
/// MAPACHE_OSM_CLIENT_ID_OGF so users don't register the app themselves.
/// They aren't secrets (a public client with PKCE), but they stay out of
/// the code: CI takes them from repository variables, a machine from its
/// environment or an untracked `.cargo/config.toml` ([env]). Unset or
/// empty: that build can't sign in there. Only the characters an id has
/// are kept.
fn emit_client_ids() {
    for server in ["LIVE", "DEV", "OGF"] {
        let var = format!("MAPACHE_OSM_CLIENT_ID_{server}");
        println!("cargo:rerun-if-env-changed={var}");
        let id: String = std::env::var(&var).unwrap_or_default().chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')).collect();
        println!("cargo:rustc-env=MAPACHE_BUILT_CLIENT_ID_{server}={id}");
    }
}

/// MAPACHE_CONTACT (a URL or address where whoever builds Mapache can be
/// reached) goes in the User-Agent: Wikimedia gives clients that say how
/// to reach them a higher rate limit, and Nominatim and the OSM API ask
/// for it. Parentheses and control characters are dropped (they would
/// break the header). Unset: no contact.
fn emit_contact() {
    println!("cargo:rerun-if-env-changed=MAPACHE_CONTACT");
    let contact: String = std::env::var("MAPACHE_CONTACT").unwrap_or_default().chars().filter(|c| !c.is_control() && !matches!(c, '(' | ')')).collect();
    let contact = contact.trim();
    let part = if contact.is_empty() { String::new() } else { format!("; {contact}") };
    println!("cargo:rustc-env=MAPACHE_CONTACT_PART={part}");
}
