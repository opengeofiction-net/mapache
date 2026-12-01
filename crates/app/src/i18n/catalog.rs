//! The interface's texts for translators: `crates/app/locales/mapache.pot`.
//!
//! Gathered from the sources and from what the app lists at run time:
//! - `tr`/`trf`/`trn`/`trc` calls in the app, with the `// TRANSLATORS:`
//!   comment above them as a note;
//! - names of tools, actions, categories, palette commands, keys, modules
//!   and servers;
//! - messages built in other crates (editor, tools, validator, io, the
//!   modules), translated by template with `tr_msg`;
//! - texts that reach `tr` through a variable (a category's name, a value
//!   of a tag): those the Spanish translation has and the sources still
//!   write. Spanish is kept by the project, so a new one of these goes into
//!   `es.po` by hand and stays in the template while the code uses it.
//!
//! `MAPACHE_UPDATE_POT=1 cargo test -p mapache-app i18n` writes the
//! template and brings every `locales/*.po` in line with it (new texts
//! empty, gone ones dropped), as msgmerge does.

use super::po::{self, Entry};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap()
}

pub fn locales() -> PathBuf {
    root().join("crates/app/locales")
}

/// The texts, sorted by context and text, each with the files that use it.
pub fn template() -> Vec<Entry> {
    let es = std::fs::read_to_string(locales().join("es.po")).unwrap_or_default().replace("\r\n", "\n");
    let es = po::parse(&es).unwrap();
    template_with(es.iter().filter(|e| e.ctxt.is_none() && e.plural.is_none()).map(|e| e.id.as_str()))
}

/// The template, with `known` texts that the sources write.
pub fn template_with<'a>(known: impl Iterator<Item = &'a str>) -> Vec<Entry> {
    let mut c = Collector::default();
    app_calls(&mut c);
    listed_names(&mut c);
    built_messages(&mut c);
    module_texts(&mut c);
    for (id, file) in MADE_AT_RUN_TIME {
        c.add(None, id, None, Some(file), None);
    }
    let index = LiteralIndex::new();
    for id in known.filter(|id| !id.is_empty()) {
        if !c.at.contains_key(id)
            && let Some(f) = index.file_of(id)
        {
            c.add(None, id, None, Some(&f), None);
        }
    }
    let mut entries: Vec<Entry> = c.entries;
    for e in &mut entries {
        if e.refs.is_empty()
            && let Some(f) = index.file_of(&e.id)
        {
            e.refs.push(f);
        }
        e.refs.sort();
        e.refs.dedup();
        e.notes.dedup();
    }
    entries.sort_by(|a, b| (&a.id, &a.ctxt).cmp(&(&b.id, &b.ctxt)));
    let mut header = Entry::new(None, "", None);
    header.comments = vec![
        "Mapache's interface texts, in English: the template for translations.".into(),
        "Generated: MAPACHE_UPDATE_POT=1 cargo test -p mapache-app i18n".into(),
        "This file is distributed under the same license as Mapache (GPL-3.0-or-later).".into(),
    ];
    header.strs = vec!["Project-Id-Version: Mapache\nMIME-Version: 1.0\nContent-Type: text/plain; charset=UTF-8\nContent-Transfer-Encoding: 8bit\n".into()];
    entries.insert(0, header);
    entries
}

/// A translation brought in line with the template: its header and its
/// translations kept, plurals with as many forms as the language has.
pub fn merge(old: &[Entry], template: &[Entry]) -> Vec<Entry> {
    let forms = po::header(old, "Plural-Forms").and_then(po::Plural::parse).map(|p| p.forms).unwrap_or(2);
    let by_key: HashMap<String, &Entry> = old.iter().map(|e| (e.key(), e)).collect();
    template
        .iter()
        .map(|t| {
            let mut e = t.clone();
            if t.id.is_empty() {
                return by_key.get("").map(|h| (*h).clone()).unwrap_or(e);
            }
            if e.plural.is_some() {
                e.strs = vec![String::new(); forms];
            }
            if let Some(o) = by_key.get(&t.key()).filter(|o| o.plural.is_some() == t.plural.is_some()) {
                for (s, o) in e.strs.iter_mut().zip(&o.strs) {
                    s.clone_from(o);
                }
                e.fuzzy = o.fuzzy;
                e.comments.clone_from(&o.comments);
            }
            e
        })
        .collect()
}

/// Texts no source writes as they are shown: tag values made readable
/// ("paving_stones" → "paving stones") and errors of the regex crate.
const MADE_AT_RUN_TIME: &[(&str, &str)] = &[
    ("concrete plates", "crates/app/src/profile_ui.rs"),
    ("paving stones", "crates/app/src/profile_ui.rs"),
    ("traffic signals", "crates/app/src/profile_ui.rs"),
    ("very bad", "crates/app/src/profile_ui.rs"),
    ("very horrible", "crates/app/src/profile_ui.rs"),
    ("incomplete escape sequence, reached end of pattern prematurely", "crates/editor/src/replace.rs"),
    ("repetition operator missing expression", "crates/editor/src/replace.rs"),
    ("unclosed character class", "crates/editor/src/replace.rs"),
    ("unclosed group", "crates/editor/src/replace.rs"),
    ("unopened group", "crates/editor/src/replace.rs"),
    ("unrecognized escape sequence", "crates/editor/src/replace.rs"),
];

#[derive(Default)]
struct Collector {
    entries: Vec<Entry>,
    at: HashMap<String, usize>,
}

impl Collector {
    fn add(&mut self, ctxt: Option<&str>, id: &str, plural: Option<&str>, file: Option<&str>, note: Option<&str>) {
        let key = po::key(ctxt, id);
        let i = *self.at.entry(key).or_insert_with(|| {
            self.entries.push(Entry::new(ctxt, id, plural));
            self.entries.len() - 1
        });
        let e = &mut self.entries[i];
        if e.plural.is_none() && plural.is_some() {
            e.plural = plural.map(str::to_string);
            e.strs = vec![String::new(); 2];
        }
        e.refs.extend(file.map(str::to_string));
        e.notes.extend(note.map(str::to_string));
    }

    fn text(&mut self, id: &str) {
        self.add(None, id, None, None, None);
    }
}

/// A string literal's text from just after its opening quote, and the
/// bytes it took up to the closing quote.
pub fn literal(s: &str) -> (String, usize) {
    let mut out = String::new();
    let mut chars = s.char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            '"' => return (out, i + 1),
            '\\' => match chars.next().map(|(_, c)| c) {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('0') => out.push('\0'),
                // A line continuation: the break and the next line's indent go.
                Some('\n') => {
                    let rest = chars.as_str();
                    let skip = rest.len() - rest.trim_start().len();
                    for _ in 0..rest[..skip].chars().count() {
                        chars.next();
                    }
                }
                Some(c) => out.push(c),
                None => {}
            },
            c => out.push(c),
        }
    }
    (out, s.len())
}

fn rel(path: &Path) -> String {
    path.strip_prefix(root()).unwrap_or(path).to_string_lossy().replace('\\', "/")
}

/// The code without its test modules (each `#[cfg(test)] mod … {` up to
/// the `}` that closes it at the start of a line).
fn code(src: &str) -> String {
    let mut out = String::new();
    let mut rest = src;
    // A test module, private or not (`mod`, `pub mod`, `pub(crate) mod`).
    let next = |r: &str| ["#[cfg(test)]\nmod ", "#[cfg(test)]\npub mod ", "#[cfg(test)]\npub(crate) mod "].iter().filter_map(|m| r.find(m)).min();
    while let Some(i) = next(rest) {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let line_end = rest.find('\n').map_or(rest.len(), |i| i + 1);
        let header = &rest[line_end..rest[line_end..].find('\n').map_or(rest.len(), |j| line_end + j)];
        rest = if header.trim_end().ends_with(';') { &rest[line_end + header.len()..] } else { rest.find("\n}\n").map_or("", |j| &rest[j + 3..]) };
    }
    out.push_str(rest);
    out
}

/// `tr("…")`, `trf("…", …)`, `trn("one", "other", n)`, `trnf(…)` and
/// `trc("context", "…")` in the app's sources.
fn app_calls(c: &mut Collector) {
    let dir = root().join("crates/app/src");
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == "rs") && !p.ends_with("i18n.rs")).collect();
    files.sort();
    for path in files {
        let file = rel(&path);
        let src = read_src(&path);
        calls(c, &file, &code(&src), &[("tr", 1), ("trf", 1), ("trn", 2), ("trnf", 2), ("trc", 2)]);
    }
}

/// The calls of these functions (name, string literals they take) in
/// `src`, added to the template; where each call's text is (start, end).
fn calls(c: &mut Collector, file: &str, src: &str, names: &[(&str, usize)]) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    for &(name, args) in names {
        let start = format!("{name}(\"");
        let mut from = 0;
        while let Some(i) = src[from..].find(&start).map(|i| from + i) {
            from = i + start.len();
            // Only the functions, not words ending in tr/trf.
            if src[..i].chars().last().is_some_and(|c| c.is_alphanumeric() || c == '_') {
                continue;
            }
            let (first, used) = literal(&src[from..]);
            let mut lits = vec![first];
            let mut end = from + used;
            while lits.len() < args {
                let rest = &src[end..];
                let Some(r) = rest.trim_start().strip_prefix(',').map(str::trim_start).and_then(|r| r.strip_prefix('"')) else { break };
                let (lit, used) = literal(r);
                lits.push(lit);
                end = src.len() - r.len() + used;
            }
            spans.push((i, end));
            // Symbols alone ("—", "×") need no translation.
            if !lits.iter().any(|l| l.chars().any(char::is_alphabetic)) {
                continue;
            }
            let note = translators_note(src, i);
            match (name, lits.as_slice()) {
                ("trn" | "trnf", [one, other]) => c.add(None, one, Some(other), Some(file), note.as_deref()),
                ("trc", [ctxt, text]) => c.add(Some(ctxt), text, None, Some(file), note.as_deref()),
                (_, [text]) => c.add(None, text, None, Some(file), note.as_deref()),
                _ => panic!("{file}: {name}(…) needs {args} string literals"),
            }
        }
    }
    spans
}

/// The `// TRANSLATORS:` comment on the lines just above `at`, if any.
fn translators_note(src: &str, at: usize) -> Option<String> {
    let line_start = src[..at].rfind('\n').map_or(0, |i| i + 1);
    let mut lines: Vec<&str> = Vec::new();
    for line in src[..line_start].lines().rev() {
        let Some(text) = line.trim_start().strip_prefix("//") else { break };
        lines.push(text.trim());
        if text.trim_start().starts_with("TRANSLATORS:") {
            lines.reverse();
            return Some(lines.join(" "));
        }
    }
    None
}

/// Names the app lists at run time.
fn listed_names(c: &mut Collector) {
    let ed = mapache_editor::Editor::new();
    for tool in mapache_tools::builtin() {
        let i = tool.info();
        for s in [i.name, i.description].into_iter().chain(i.params.iter().map(|p| p.label)) {
            c.text(s);
        }
    }
    for a in ed.actions() {
        c.text(&a.name);
        c.text(&a.category);
    }
    for (label, ..) in crate::outliner::QUICK_FILTERS {
        c.text(label);
    }
    for t in crate::tips::TIPS {
        c.text(t);
    }
    for cmd in crate::palette::APP_COMMANDS {
        c.text(cmd.name);
    }
    for b in &crate::keymap::Keymap::new(&ed, Default::default(), "mapache").bindings {
        c.text(&b.name);
        c.text(&b.category);
    }
    for m in mapache_modules::all() {
        let i = m.info();
        c.text(i.name);
        c.text(i.description);
        for tool in m.tools() {
            let i = tool.info();
            c.text(i.name);
            c.text(i.description);
        }
        for a in m.actions() {
            c.text(&a.name);
            c.text(&a.category);
        }
    }
    for s in mapache_io::osm_auth::Server::known().map(|s| s.name) {
        c.text(&s);
    }
    // Titles and fix labels of the validator's built-in checks.
    let path = root().join("crates/validator/src/lib.rs");
    let src = read_src(&path);
    for start in ["message: \"", "label: \""] {
        for part in src.split(start).skip(1) {
            c.add(None, &literal(part).0, None, Some(&rel(&path)), None);
        }
    }
}

/// Messages of the editor, tools, validator and server code that users see
/// (errors of script parameters, with quotes or "missing …", stay English).
fn built_messages(c: &mut Collector) {
    let crates = root().join("crates");
    let mut files = Vec::new();
    for dir in ["editor/src", "tools/src", "core/src"] {
        for e in std::fs::read_dir(crates.join(dir)).unwrap() {
            files.push(e.unwrap().path());
        }
    }
    for f in ["validator/src/lib.rs", "io/src/api.rs", "io/src/upload.rs", "io/src/notes.rs", "io/src/history.rs", "io/src/changesets.rs"] {
        files.push(crates.join(f));
    }
    files.sort();
    for path in files.iter().filter(|p| p.extension().is_some_and(|x| x == "rs")) {
        let src = read_src(path);
        let mut src = code(&src);
        // Counts (`core::text::trn`) are plural entries, and their texts
        // not single ones.
        for (a, b) in calls(c, &rel(path), &src, &[("trn", 2), ("trnf", 2)]) {
            src.replace_range(a..b, &" ".repeat(b - a));
        }
        let src = &src;
        // A check's issue (`validator::issue`): its message and detail.
        for (msg, file) in issue_texts(src).into_iter().map(|m| (m, rel(path))) {
            c.add(None, &msg, None, Some(&file), None);
        }
        // (A server status and its words: `http::refused`'s pairs.)
        for start in ["Command::new(format!(\"", "Command::new(\"", "Event::Message(format!(\"", "Err(format!(\"", "Err(\"", "detail: format!(\"", "detail: \"", ".ok_or(\"", "401, \"", "403, \"", "404, \"", "409, \"", "410, \""] {
            for chunk in src.split(start).skip(1) {
                let lit = template_of(&literal(chunk).0);
                let words: String = super::split(&lit).iter().filter_map(|p| if let super::Part::Text(t) = p { Some(t.as_str()) } else { None }).collect();
                let script_error = lit.contains('"') || lit.starts_with(['{']) || ["missing ", "no such ", "bad ", "expected ", "unknown ", "mode is", "side is", "ids are", "Specify a path"].iter().any(|p| lit.starts_with(p));
                if words.chars().filter(|c| c.is_alphabetic()).count() < 2 || script_error || chunk.starts_with('\\') {
                    continue;
                }
                c.add(None, &lit, None, Some(&rel(path)), None);
            }
        }
    }
}

/// The message and detail of each `issue(severity, code, message,
/// detail, …)` call in `src`, when written out (a literal, `format!` or
/// `&format!`); a variable reaches `tr_msg` as itself.
fn issue_texts(src: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (i, _) in src.match_indices("issue(") {
        if src[..i].chars().last().is_some_and(|c| c.is_alphanumeric() || c == '_') {
            continue;
        }
        // The top-level arguments, up to the call's closing parenthesis.
        let (mut args, mut depth, mut cur, mut quoted, mut esc) = (Vec::new(), 0i32, String::new(), false, false);
        for c in src[i + 6..].chars() {
            if quoted {
                cur.push(c);
                match c {
                    _ if esc => esc = false,
                    '\\' => esc = true,
                    '"' => quoted = false,
                    _ => {}
                }
                continue;
            }
            match c {
                '"' => {
                    quoted = true;
                    cur.push(c);
                }
                '(' | '[' | '{' => {
                    depth += 1;
                    cur.push(c);
                }
                ')' | ']' | '}' if depth == 0 => break,
                ')' | ']' | '}' => {
                    depth -= 1;
                    cur.push(c);
                }
                ',' if depth == 0 => args.push(std::mem::take(&mut cur)),
                c => cur.push(c),
            }
            if args.len() >= 4 {
                break;
            }
        }
        for a in args.iter().skip(2).take(2) {
            let a = a.trim().trim_start_matches('&');
            let lit = if let Some(r) = a.strip_prefix("format!(\"") { template_of(&literal(r).0) } else if let Some(r) = a.strip_prefix('"') { literal(r).0 } else { continue };
            let words: String = super::split(&lit).iter().filter_map(|p| if let super::Part::Text(t) = p { Some(t.as_str()) } else { None }).collect();
            if words.chars().filter(|c| c.is_alphabetic()).count() >= 2 {
                out.push(lit);
            }
        }
    }
    out
}

/// The modules' texts (issue titles and details, inspector rows, tool
/// messages), and the validator's Wikidata checks': every literal that
/// reads as words.
fn module_texts(c: &mut Collector) {
    let crates = root().join("crates");
    let files = ["lib.rs", "checks.rs", "tools.rs", "panel.rs", "edit.rs", "routing.rs", "others.rs", "master.rs"].map(|f| ("mod-transit", f)).into_iter().chain(["lib.rs", "checks.rs", "tools.rs", "junction.rs"].map(|f| ("mod-turns", f))).chain(["lib.rs", "tools.rs", "tags.rs", "crossings.rs", "draw.rs", "generate.rs", "checks.rs", "shift.rs", "facades.rs"].map(|f| ("mod-sidewalks", f)))
        .chain(["lib.rs", "tools.rs", "checks.rs", "draw.rs", "parts.rs"].map(|f| ("mod-buildings", f)))
        .chain(["lib.rs", "tools.rs", "checks.rs", "connectivity.rs"].map(|f| ("mod-lanes", f)))
        .chain(["lib.rs", "tools.rs"].map(|f| ("mod-hours", f)))
        .chain(["lib.rs", "tools.rs", "checks.rs"].map(|f| ("mod-brands", f)))
        .chain(["lib.rs", "checks.rs"].map(|f| ("mod-ontology", f)))
        .chain(["lib.rs"].map(|f| ("mod-analysis", f)))
        .chain(["lib.rs"].map(|f| ("mod-view3d", f)))
        .chain(["lib.rs"].map(|f| ("mod-shapes", f)))
        .chain(["wikidata.rs"].map(|f| ("validator", f)));
    for (dir, f) in files {
        let path = crates.join(dir).join("src").join(f);
        let src = read_src(&path);
        let mut code: String = code(&src).lines().filter(|l| !l.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n");
        // Counts (`mapache_editor::trn`) are plural entries, and their
        // texts not single ones.
        for (a, b) in calls(c, &rel(&path), &code, &[("trn", 2), ("trnf", 2)]) {
            code.replace_range(a..b, &" ".repeat(b - a));
        }
        let mut rest = code.as_str();
        while let Some(i) = rest.find('"') {
            let (raw, used) = literal(&rest[i + 1..]);
            rest = &rest[i + 1 + used..];
            // Words: a space, or a capitalized word ("Route"); not keys, ids
            // or icon names.
            let words = raw.chars().filter(|c| c.is_alphabetic()).count() >= 2 && (raw.contains(' ') || raw.starts_with(|c: char| c.is_uppercase()));
            if words {
                c.add(None, &template_of(&raw), None, Some(&rel(&path)), None);
            }
        }
    }
}

/// A source file as text with Unix line ends (a Windows checkout has
/// \r\n: the scanners look for "#[cfg(test)]\nmod " and the like).
fn read_src(path: impl AsRef<std::path::Path>) -> String {
    std::fs::read_to_string(path).unwrap().replace("\r\n", "\n")
}

/// A Rust format string as a template: {} → {0}, {x:.1} → {x}.
pub fn template_of(fmt: &str) -> String {
    let mut out = String::new();
    let mut n = 0;
    let mut rest = fmt;
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        // A "{" that nothing closes is text.
        let Some(j) = rest[i..].find('}').map(|j| i + j) else {
            out.push_str(&rest[i..]);
            return out;
        };
        let inner = &rest[i + 1..j];
        let name = inner.split(':').next().unwrap_or("").split('.').next().unwrap_or("");
        if name.is_empty() || name.chars().all(|c| c.is_ascii_digit()) {
            out.push_str(&format!("{{{n}}}"));
            n += 1;
        } else {
            out.push_str(&format!("{{{name}}}"));
        }
        rest = &rest[(j + 1).min(rest.len())..];
    }
    out.push_str(rest);
    out
}

/// The first file of the workspace that writes each string literal (also
/// as a template), for texts gathered at run time.
struct LiteralIndex(HashMap<String, String>);

impl LiteralIndex {
    fn new() -> Self {
        let mut map = HashMap::new();
        let crates = root().join("crates");
        let mut dirs: Vec<PathBuf> = std::fs::read_dir(&crates).unwrap().map(|e| e.unwrap().path().join("src")).filter(|p| p.is_dir()).collect();
        dirs.sort();
        for dir in dirs {
            let mut files: Vec<PathBuf> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == "rs") && !p.ends_with("tests.rs")).collect();
            files.sort();
            for path in files {
                let src = read_src(&path);
                let file = rel(&path);
                let code = code(&src);
                let mut rest = code.as_str();
                while let Some(i) = rest.find('"') {
                    // A quote as a character ('"') opens no string.
                    if rest[..i].ends_with('\'') && rest[i + 1..].starts_with('\'') {
                        rest = &rest[i + 2..];
                        continue;
                    }
                    let (lit, used) = literal(&rest[i + 1..]);
                    rest = &rest[i + 1 + used..];
                    map.entry(template_of(&lit)).or_insert_with(|| file.clone());
                    map.entry(lit).or_insert_with(|| file.clone());
                }
            }
        }
        LiteralIndex(map)
    }

    fn file_of(&self, text: &str) -> Option<String> {
        self.0.get(text).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_brace_nothing_closes_is_text() {
        assert_eq!(template_of("{n} m"), "{n} m");
        assert_eq!(template_of("{:.1} of {}"), "{0} of {1}");
        assert_eq!(template_of("ends with {"), "ends with {");
        assert_eq!(template_of("{"), "{");
    }

    #[test]
    fn windows_line_ends_read_like_unix_ones() {
        let dir = std::env::temp_dir().join(format!("mapache-crlf-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("x.rs");
        std::fs::write(&f, "fn a() {}\r\n#[cfg(test)]\r\nmod tests {\r\n    fn t() { \"{\"; }\r\n}\r\n").unwrap();
        let src = read_src(&f);
        assert!(!src.contains('\r'));
        assert!(!code(&src).contains("mod tests"), "the test module is left out");
        std::fs::remove_dir_all(&dir).ok();
    }
}
