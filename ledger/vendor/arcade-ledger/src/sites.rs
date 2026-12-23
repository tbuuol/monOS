//! Sites on names (the existing arcades' mesh_web.py and the `mesh` / `mesh_directory` lookups of
//! doginal_index.py). A name is an ordinary p:dns name (names.rs); its site is a JSON inscription
//! of its own:
//!
//!   {"p": "mesh", "name": "yours.mesh", "pages": {"/": "# Hello\n...", "/about": "..."}}
//!
//! A record counts when the address holding it now also holds the name's winning claim; of those
//! the newest wins. A ".mesh" site is at most SITE_MAX bytes and its pages are MeshText only (it
//! also loads over radio). Any other name's record is at most RECORD_MAX bytes and a page is
//! MeshText, {"html": "..."} or {"id": "<inscription id>"}, or (this arcade, 2026-12-06) a door to an App Store app:
//! {"app": {"chain": "<chain key>", "txid": "<any version's txid>"}, "id": "<a page for arcades without doors>"?}.
//! An arcade that doesn't know doors reads the same page as its "id" (or skips it when there is none).
//!
//! Nothing is stored for this: the records are found by the "proto" every ord row already keeps
//! (`records`), and the caller hands the newest of them to `site` and `directory`.
//!
//! **Deploys on coin chains** (2026-12-07, deploy v2 as on ARCADE, docs/ARCADENAMES.md): a JSON inscription
//! `{"p":"deploy","v":2,"name","entry","map":{path: id},"mount":{prefix: deploy id},"sha256":{path: hex}}` of at most
//! RECORD_MAX bytes (the most a JSON "p" is read from, ord::protocol_of). It counts when its **maker** (the key that
//! signed its first reveal, ordlaunch::maker_of) is the name's holder or one of the name's deploy keys, and it is held
//! now by the holder or that key. A key is `{"p":"deploy-key","name","key":<address>,"op":"add"|"remove"}` made by the
//! name's holder and held by it, inscribed since the holder came to hold the claim (the newest such op per key wins).
//! Holding is not making (review of PR 120, 2026-12-08): anybody can inscribe a deploy or a key *to* the holder's
//! address, and before this rule such a gift was the name's site, or a key for the giver. When a maker can't be read
//! here (its reveal or the coin it spends isn't kept) the name has no deploy site here, never an older one.
//! So a name that changes hands has no site until its new holder deploys, and its keys are dropped for good (they don't
//! come back when the name does, as on ARCADE). Of the records and deploys that count, the newest is the site. Blocks
//! and mounted deploys are read by id, whoever holds them. (Records, `{"p":"mesh"}`, still count by where they are held,
//! the existing arcades' rule: one can be gifted to a holder.)

use crate::names::{self, py_space, py_strip};
use crate::{address, ord, ordlaunch};
use arcade_chain::params::ChainParams;
use arcade_chaindb::ChainDb;
use serde::de::{Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

pub const ENDING: &str = ".mesh";
/// A .mesh site's whole inscription.
pub const SITE_MAX: usize = 3000;
/// Any other name's record: as big as a JSON "p" is read from (ord::protocol_of).
pub const RECORD_MAX: usize = 65_536;
pub const PATHS_MAX: usize = 24;
/// Records looked at, newest first, when a name is resolved or the directory made.
pub const SCAN: usize = 400;
pub const PROTO: &str = "mesh";
pub const DEPLOY: &str = "deploy";
pub const DEPLOY_KEY: &str = "deploy-key";
/// The most a coin-chain deploy inscription may be (its map and hashes; the files are blocks of their own): as big as a
/// JSON "p" is read from (ord::protocol_of), so a bigger one is never listed (review of PR 120: it was 1 MiB here, and a
/// deploy over 64 KiB was paid for and never counted). ARCADE deploys may be bigger (arcaded's DEPLOY_MOST).
pub const DEPLOY_MAX: usize = RECORD_MAX;

/// One page of a record.
#[derive(Debug, Clone, PartialEq)]
pub enum Page {
    Text(String),
    Html(String),
    Id(String),
    /// An App Store app (chain key, txid of any version), and the page an arcade without doors shows.
    App { chain: String, txid: String, id: Option<String> },
    /// A live mirror (this arcade, 2026-12-06): the viewer's arcade fetches `url` (https) itself and shows it marked as
    /// live web, not on chain; when it doesn't answer quickly, the inscribed page `id`. On a record's "/" it covers
    /// every path: each is fetched live from `url` + path, else the record's own page of that path.
    Mirror { url: String, id: Option<String> },
}

/// Longest mirror URL.
pub const MIRROR_URL_MAX: usize = 200;
/// Most chains a record names.
pub const CHAINS_MAX: usize = 16;

/// An https URL a mirror may name: https://host[:port][/path], no user, no query, no fragment, and a host on the
/// public internet as far as its name tells ([`public_host`]; the arcade that fetches it checks the addresses the
/// name resolves to as well, [`public_ip`]).
pub fn mirror_url(u: &str) -> Option<String> {
    let u = u.trim();
    let rest = u.strip_prefix("https://")?;
    let host = rest.split('/').next().unwrap_or("");
    let ok = u.len() <= MIRROR_URL_MAX
        && !host.is_empty()
        && host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-' || b == b':')
        && public_host(host)
        && !u.contains(['?', '#', '@', ' ', '"', '\\', '<', '>']);
    ok.then(|| u.to_string())
}

/// Whether an address is one on the public internet: not this computer, the home or office network, or a range set
/// aside (review of PR 98, 2026-12-06: a record's mirror could name 127.0.0.1, a router or any LAN host, and every
/// arcade showing the site knocked on it). Refused: unspecified and "this network" (0/8), loopback, private (10/8,
/// 172.16/12, 192.168/16), link-local (169.254/16, fe80::/10), carrier NAT (100.64/10), benchmarking (198.18/15),
/// multicast, reserved (240/4) and broadcast; IPv6 unique-local (fc00::/7) and site-local (fec0::/10); and an IPv6
/// address that carries one of those IPv4 addresses (mapped, compatible, NAT64 64:ff9b::/96, 6to4 2002::/16).
pub fn public_ip(ip: std::net::IpAddr) -> bool {
    use std::net::{IpAddr, Ipv4Addr};
    fn v4(a: Ipv4Addr) -> bool {
        let o = a.octets();
        !(o[0] == 0
            || o[0] == 127
            || o[0] == 10
            || (o[0] == 172 && (16..=31).contains(&o[1]))
            || (o[0] == 192 && o[1] == 168)
            || (o[0] == 169 && o[1] == 254)
            || (o[0] == 100 && (64..=127).contains(&o[1]))
            || (o[0] == 198 && (18..=19).contains(&o[1]))
            || o[0] >= 224)
    }
    match ip {
        IpAddr::V4(a) => v4(a),
        IpAddr::V6(a) => {
            let s = a.segments();
            let inner = |hi: u16, lo: u16| v4(Ipv4Addr::new((hi >> 8) as u8, hi as u8, (lo >> 8) as u8, lo as u8));
            if s[..5] == [0; 5] && (s[5] == 0xffff || s[5] == 0) {
                // ::ffff:a.b.c.d and the old ::a.b.c.d (:: and ::1 among them: 0.0.0.0 and 0.0.0.1).
                return inner(s[6], s[7]);
            }
            if s[0] == 0x64 && s[1] == 0xff9b && s[2..6] == [0; 4] {
                return inner(s[6], s[7]);
            }
            if s[0] == 0x2002 {
                return inner(s[1], s[2]);
            }
            !((s[0] & 0xfe00) == 0xfc00 || (s[0] & 0xffc0) == 0xfe80 || (s[0] & 0xffc0) == 0xfec0 || (s[0] & 0xff00) == 0xff00)
        }
    }
}

/// Whether a URL's host[:port] may be a public one by its name alone: a real name with a dot, not localhost or a
/// name kept for local networks, and, written as an address, a public one.
pub fn public_host(host_port: &str) -> bool {
    let host = host_port.rsplit_once(':').map_or(host_port, |(h, port)| if port.bytes().all(|b| b.is_ascii_digit()) { h } else { host_port });
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        return public_ip(ip);
    }
    let last = host.rsplit('.').next().unwrap_or("");
    // (A last label of digits, or of hex after 0x, is an address written another way: 127.1, 0x7f.0.0.1, 2130706433.)
    host.contains('.')
        && !host.contains(':')
        && !host.split('.').any(str::is_empty)
        && !last.bytes().all(|b| b.is_ascii_digit())
        && !last.starts_with("0x")
        && !matches!(last, "localhost" | "local" | "lan" | "internal" | "intranet" | "home" | "corp" | "arpa" | "test" | "invalid" | "onion")
}

impl Page {
    pub fn kind(&self) -> &'static str {
        match self {
            Page::Text(_) => "text",
            Page::Html(_) => "html",
            Page::Id(_) => "id",
            Page::App { .. } => "app",
            Page::Mirror { .. } => "mirror",
        }
    }
    /// As the record carries it: MeshText as a string, the others as {"html"} / {"id"}.
    pub fn to_json(&self) -> Value {
        match self {
            Page::Text(t) => json!(t),
            Page::Html(h) => json!({"html": h}),
            Page::Id(i) => json!({"id": i}),
            Page::App { chain, txid, id } => {
                let mut v = json!({"app": {"chain": chain, "txid": txid}});
                if let Some(i) = id {
                    v["id"] = json!(i);
                }
                v
            }
            Page::Mirror { url, id } => {
                let mut v = json!({"mirror": {"url": url}});
                if let Some(i) = id {
                    v["id"] = json!(i);
                }
                v
            }
        }
    }
    pub fn from_json(v: &Value) -> Option<Page> {
        match v {
            Value::String(s) => Some(Page::Text(s.clone())),
            Value::Object(o) => {
                if let Some(Value::String(h)) = o.get("html") {
                    return Some(Page::Html(h.clone()));
                }
                let id = py_strip(o.get("id").and_then(|i| i.as_str()).unwrap_or("")).to_lowercase();
                let id = is_inscription_id(&id).then_some(id);
                if let Some(Value::Object(a)) = o.get("app") {
                    let chain = a.get("chain").and_then(|c| c.as_str()).unwrap_or("").trim().to_lowercase();
                    let txid = a.get("txid").and_then(|t| t.as_str()).unwrap_or("").trim().to_lowercase();
                    let key_ok = (2..=16).contains(&chain.len()) && chain.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
                    if key_ok && txid.len() == 64 && txid.bytes().all(|c| c.is_ascii_hexdigit()) {
                        return Some(Page::App { chain, txid, id });
                    }
                }
                if let Some(Value::Object(m)) = o.get("mirror") {
                    if let Some(url) = m.get("url").and_then(|u| u.as_str()).and_then(mirror_url) {
                        return Some(Page::Mirror { url, id });
                    }
                }
                id.map(Page::Id)
            }
            _ => None,
        }
    }
}

/// "<64 hex>i<1 to 6 digits>", lowercase.
pub fn is_inscription_id(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 66 && b.len() <= 71 && b[..64].iter().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f')) && b[64] == b'i' && b[65..].iter().all(u8::is_ascii_digit)
}

/// "/" or up to four short words of a-z 0-9 . _ - between slashes, none of them "." or ".." (review of PR 102,
/// 2026-12-06: a browser folds those away, so "/site/<chain>/<name>/../.." was an address somewhere else).
pub fn is_path(s: &str) -> bool {
    path_shape(s) && !has_dot_segment(s)
}

/// Whether a path goes through "." or "..".
pub fn has_dot_segment(path: &str) -> bool {
    path.split('/').any(|w| w == "." || w == "..")
}

/// [`is_path`] before dot segments were refused: what makes a page one a record is counted by (`parse`).
fn path_shape(s: &str) -> bool {
    let Some(rest) = s.strip_prefix('/') else { return false };
    if rest.is_empty() {
        return true;
    }
    let words: Vec<&str> = rest.split('/').collect();
    words.len() <= 4 && words.iter().all(|w| (1..=32).contains(&w.len()) && w.bytes().all(|c| matches!(c, b'a'..=b'z' | b'0'..=b'9' | b'.' | b'_' | b'-')))
}

pub fn is_mesh(name: &str) -> bool {
    name.ends_with(ENDING)
}

/// Any p:dns name a site may be made for: the spec reading's, else the JSON reading's; never a
/// block map.
pub fn site_name(raw: &str) -> Option<String> {
    let raw = py_strip(raw);
    let made = names::normalise("spec", "json", raw).or_else(|| names::normalise("json", "json", raw))?;
    let ending = made.rsplit('.').next().unwrap_or("");
    (!made.contains('/') && !names::is_block_map(ending)).then_some(made)
}

/// A .mesh name as the spec reading makes it.
pub fn name_of(raw: &str) -> Option<String> {
    names::normalise("spec", "json", py_strip(raw)).filter(|n| is_mesh(n))
}

/// "yours.mesh/about" -> (Some("yours.mesh"), "/about"); a bare name is its "/". `any_name`: every
/// p:dns name, not only .mesh.
pub fn split_address(address: &str, any_name: bool) -> (Option<String>, String) {
    let mut s = py_strip(address);
    if s.len() >= 7 && s.is_char_boundary(7) && s[..7].eq_ignore_ascii_case("mesh://") {
        s = &s[7..];
    }
    let (name, path) = match s.split_once('/') {
        Some((n, p)) => (n, format!("/{}", p.trim_matches('/'))),
        None => (s, "/".to_string()),
    };
    (if any_name { site_name(name) } else { name_of(name) }, path.to_lowercase())
}

// ---------------- reading a record ----------------

/// A JSON object's members in the order written (a later duplicate replaces the value, as
/// Python's dict does), or Other for any other JSON value.
enum Members {
    Map(Vec<(String, Value)>),
    Other,
}

fn put<T>(list: &mut Vec<(String, T)>, key: String, value: T) {
    match list.iter_mut().find(|(k, _)| *k == key) {
        Some(slot) => slot.1 = value,
        None => list.push((key, value)),
    }
}

impl<'de> serde::Deserialize<'de> for Members {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Members, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Members;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut m: A) -> Result<Members, A::Error> {
                let mut out = Vec::new();
                while let Some(key) = m.next_key::<String>()? {
                    let value = m.next_value::<Value>()?;
                    put(&mut out, key, value);
                }
                Ok(Members::Map(out))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut s: A) -> Result<Members, A::Error> {
                while s.next_element::<IgnoredAny>()?.is_some() {}
                Ok(Members::Other)
            }
            fn visit_bool<E>(self, _: bool) -> Result<Members, E> {
                Ok(Members::Other)
            }
            fn visit_i64<E>(self, _: i64) -> Result<Members, E> {
                Ok(Members::Other)
            }
            fn visit_u64<E>(self, _: u64) -> Result<Members, E> {
                Ok(Members::Other)
            }
            fn visit_f64<E>(self, _: f64) -> Result<Members, E> {
                Ok(Members::Other)
            }
            fn visit_str<E>(self, _: &str) -> Result<Members, E> {
                Ok(Members::Other)
            }
            fn visit_unit<E>(self) -> Result<Members, E> {
                Ok(Members::Other)
            }
        }
        d.deserialize_any(V)
    }
}

struct Top {
    p: Option<Value>,
    name: Option<Value>,
    pages: Option<Members>,
    chains: Option<Value>,
    collections: Option<Value>,
    launch: Option<Value>,
}

impl<'de> serde::Deserialize<'de> for Top {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Top, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Top;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a JSON object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut m: A) -> Result<Top, A::Error> {
                let mut top = Top { p: None, name: None, pages: None, chains: None, collections: None, launch: None };
                while let Some(key) = m.next_key::<String>()? {
                    match key.as_str() {
                        "p" => top.p = Some(m.next_value()?),
                        "name" => top.name = Some(m.next_value()?),
                        "pages" => top.pages = Some(m.next_value()?),
                        "chains" => top.chains = Some(m.next_value()?),
                        "collections" => top.collections = Some(m.next_value()?),
                        "launch" => top.launch = Some(m.next_value()?),
                        _ => {
                            m.next_value::<Value>()?;
                        }
                    }
                }
                Ok(top)
            }
        }
        d.deserialize_map(V)
    }
}

/// A site record: its name and its pages in the order written.
#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    pub name: String,
    pub pages: Vec<(String, Page)>,
    /// The chains its pages load content from, as its maker declares them (chain keys; the Browser marks any other).
    pub chains: Vec<String>,
    /// Matrix collections its pages show (manifest ids): the Browser checks each (sheet hash, cells in range).
    pub collections: Vec<String>,
    /// A launch its holder offers (docs/PIPELINE.md §2 in the site kit): the Browser shows a Mint panel beside the page.
    pub launch: Option<String>,
}

impl Record {
    pub fn page(&self, path: &str) -> Option<&Page> {
        self.pages.iter().find(|(p, _)| p == path).map(|(_, v)| v)
    }
    pub fn pages_json(&self) -> Value {
        Value::Object(self.pages.iter().map(|(p, v)| (p.clone(), v.to_json())).collect::<Map<String, Value>>())
    }
}

/// A record inscription's name and pages, or None when the body is not one that counts.
pub fn parse(body: &[u8]) -> Option<Record> {
    if body.is_empty() || body.len() > RECORD_MAX {
        return None;
    }
    let top: Top = serde_json::from_slice(body).ok()?;
    if top.p.as_ref().and_then(|p| p.as_str()) != Some(PROTO) {
        return None;
    }
    let Some(Members::Map(members)) = top.pages else { return None };
    // (A number is read as its text, as the existing arcades do: 1.5 is the name "1.5".)
    let name = match &top.name {
        Some(Value::String(n)) => site_name(n),
        Some(Value::Number(n)) => site_name(&n.to_string()),
        _ => None,
    }?;
    if is_mesh(&name) && body.len() > SITE_MAX {
        return None;
    }
    let mut pages: Vec<(String, Page)> = Vec::new();
    let mut counts = false;
    for (path, value) in members.into_iter().take(PATHS_MAX) {
        let path = path.to_lowercase();
        let Some(page) = Page::from_json(&value) else { continue };
        if !path_shape(&path) || (is_mesh(&name) && page.kind() != "text") {
            continue;
        }
        // A page at a "." or ".." path is never kept (nor served), but the record counts as it always did: which
        // record is a name's site is the chains' rule, the same on every arcade, and isn't changed here.
        counts = true;
        if !has_dot_segment(&path) {
            put(&mut pages, path, page);
        }
    }
    let mut chains: Vec<String> = Vec::new();
    for c in top.chains.as_ref().and_then(|c| c.as_array()).into_iter().flatten().filter_map(|c| c.as_str()).take(CHAINS_MAX) {
        let c = c.trim().to_lowercase();
        if (2..=16).contains(&c.len()) && c.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()) && !chains.contains(&c) {
            chains.push(c);
        }
    }
    let collections: Vec<String> = top.collections.as_ref().and_then(|c| c.as_array()).into_iter().flatten().filter_map(|c| c.as_str())
        .map(|c| c.trim().to_lowercase()).filter(|c| is_inscription_id(c)).take(CHAINS_MAX).collect();
    let launch = top.launch.as_ref().and_then(|l| l.as_str()).map(|l| l.trim().to_lowercase()).filter(|l| is_inscription_id(l));
    counts.then_some(Record { name, pages, chains, collections, launch })
}

/// Python's str.splitlines().
pub fn py_lines(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut it = s.char_indices().peekable();
    while let Some((i, ch)) = it.next() {
        if matches!(ch, '\n' | '\r' | '\x0b' | '\x0c' | '\x1c' | '\x1d' | '\x1e' | '\u{85}' | '\u{2028}' | '\u{2029}') {
            out.push(&s[start..i]);
            let mut next = i + ch.len_utf8();
            if ch == '\r' && it.peek().is_some_and(|(_, c)| *c == '\n') {
                it.next();
                next += 1;
            }
            start = next;
        }
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

fn first_chars(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// A page's first heading, else its first line; an HTML page's <title>; an inscription's: none.
pub fn title_of(page: Option<&Page>) -> String {
    match page {
        Some(Page::Html(h)) => {
            static T: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
            let re = T.get_or_init(|| regex::Regex::new(r"(?is)<title[^>]*>(.*?)</title>").unwrap());
            match re.captures(h) {
                Some(c) => {
                    let words: Vec<&str> = c[1].split(py_space).filter(|w| !w.is_empty()).collect();
                    first_chars(&words.join(" "), 80)
                }
                None => String::new(),
            }
        }
        Some(Page::Text(t)) => {
            let mut first = "";
            for line in py_lines(t) {
                let s = py_strip(line);
                if s.starts_with('#') {
                    return first_chars(py_strip(s.trim_start_matches('#')), 80);
                }
                if !s.is_empty() && first.is_empty() && !s.starts_with("=>") && !s.starts_with("```") && !s.starts_with("![") {
                    first = s;
                }
            }
            first_chars(first, 80)
        }
        _ => String::new(),
    }
}

/// The inscription id of each picture line ("![alt](id)") outside preformatted blocks, in order.
pub fn pictures_of(text: &str) -> Vec<String> {
    static P: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = P.get_or_init(|| regex::Regex::new(r"^!\[[^\]]*\]\(\s*([0-9a-fA-F]{64}[iI][0-9]{1,6})\s*\)\s*$").unwrap());
    let (mut out, mut pre) = (Vec::new(), false);
    for line in py_lines(text) {
        if line.starts_with("```") {
            pre = !pre;
            continue;
        }
        if !pre {
            if let Some(c) = re.captures(py_strip(line)) {
                out.push(c[1].to_lowercase());
            }
        }
    }
    out
}

// ---------------- reading the chain ----------------

/// (number, id) of the inscriptions numbered lo..hi whose JSON "p" is "mesh", "deploy" or "deploy-key", oldest first.
pub fn records(db: &ChainDb, c: u16, lo: u64, hi: u64) -> Vec<(u64, String)> {
    if hi <= lo {
        return Vec::new();
    }
    let mut out = Vec::new();
    db.ord_read(c, |r| {
        for (n, iid) in r.nums_after((lo > 0).then(|| lo - 1), (hi - lo) as usize)? {
            if n >= hi {
                break;
            }
            if let Some(v) = r.insc(&iid)? {
                // Cheap test first: most rows are not JSON with this "p".
                if (v.windows(6).any(|w| w == b"\"mesh\"") || v.windows(7).any(|w| w == b"\"deploy"))
                    && serde_json::from_slice::<Value>(&v).is_ok_and(|v| v["proto"] == PROTO || v["proto"] == DEPLOY || v["proto"] == DEPLOY_KEY) {
                    out.push((n, ord::iid_str(&iid)));
                }
            }
        }
        Ok(())
    })
    .ok();
    out
}

/// (the name's winning claim, the address holding that claim now): the spec reading for a .mesh
/// name; for any other, the first reading that has a claim of it.
pub fn holder(db: &ChainDb, p: &ChainParams, name: &str) -> (Option<String>, Option<String>) {
    let wins = names::lookup(db, p.chain_no, name);
    let rules: &[&str] = if is_mesh(name) { &names::RULES[..1] } else { &names::RULES[..] };
    match rules.iter().find_map(|r| wins.iter().find(|w| w.0 == *r)) {
        Some((_, _, claim)) => (Some(claim.clone()), ord::inscription(db, p, claim).and_then(|v| v["owner"].as_str().map(String::from))),
        None => (None, None),
    }
}

/// One record, when it is a record of `name` (any name: None) sitting at `holder`'s address now:
/// {id, number, height, name, pages, size, sha256}.
pub fn record(db: &ChainDb, p: &ChainParams, id: &str, name: Option<&str>, holder: Option<&str>) -> Option<Value> {
    let holder = holder?;
    let (_, body) = ord::content(db, p, id).ok()?;
    let rec = parse(&body)?;
    if name.is_some_and(|n| n != rec.name) {
        return None;
    }
    let meta = ord::inscription(db, p, id)?;
    if meta["owner"].as_str() != Some(holder) {
        return None;
    }
    Some(json!({"id": id, "number": meta["n"], "height": meta["h"], "name": rec.name, "pages": rec.pages_json(), "chains": rec.chains, "collections": rec.collections, "launch": rec.launch,
                "size": body.len(), "sha256": hex::encode(Sha256::digest(&body))}))
}

/// A JSON inscription's body with its "p", when it is `proto` (and at most `most` bytes).
fn json_of(db: &ChainDb, p: &ChainParams, id: &str, proto: &str, most: usize) -> Option<Value> {
    let (_, body) = ord::content(db, p, id).ok()?;
    if body.len() > most {
        return None;
    }
    let v: Value = serde_json::from_slice(&body).ok()?;
    (v["p"] == proto).then_some(v)
}

fn owner_now(db: &ChainDb, p: &ChainParams, id: &str) -> Option<String> {
    ord::inscription(db, p, id).and_then(|v| v["owner"].as_str().map(String::from))
}

/// Whether `maker` (a reveal's key, as ordlaunch::reveal_key writes it: a Legacy address on a scriptSig chain, an
/// x-only key as hex on a Taproot one) is the key behind address `addr` of `p`: its P2PKH or P2WPKH address, and on a
/// Taproot chain its key-path (BIP 86) P2TR address too.
pub fn made_by(p: &ChainParams, maker: &str, addr: &str) -> bool {
    if maker.is_empty() || addr.is_empty() {
        return false;
    }
    if maker == addr {
        return true;
    }
    let Some(script) = address::script_for_address(p, addr) else { return false };
    let hashes: Vec<[u8; 20]> = if ord::dialect(p) == ord::Dialect::Ord {
        let Some(x) = hex::decode(maker).ok().filter(|x| x.len() == 32) else { return false };
        if let Some((1, prog)) = address::segwit_of(&script) {
            return bip86_key(&x).is_some_and(|q| prog == q);
        }
        [2u8, 3].iter().map(|b| address::hash160(&[&[*b][..], &x].concat())).collect()
    } else {
        match address::p2pkh_hash_of(p, maker) {
            Some(h) => vec![h],
            None => return false,
        }
    };
    hashes.iter().any(|h| script == address::p2pkh_script(h) || script == address::p2wpkh_script(h))
}

/// The key-path-only Taproot output key of x-only key `x` (BIP 86).
fn bip86_key(x: &[u8]) -> Option<[u8; 32]> {
    let tag = Sha256::digest(b"TapTweak");
    let t: [u8; 32] = Sha256::new().chain_update(tag).chain_update(tag).chain_update(x).finalize().into();
    let pk = secp256k1::XOnlyPublicKey::from_slice(x).ok()?;
    let (q, _) = pk.add_tweak(secp256k1::SECP256K1, &secp256k1::Scalar::from_be_bytes(t).ok()?).ok()?;
    Some(q.serialize())
}

/// Whether inscription `id` was made by `who` or one of `keys`: Err when its maker can't be read here.
fn made_by_any(db: &ChainDb, p: &ChainParams, id: &str, who: &str, keys: &[String]) -> Result<bool, String> {
    let Some(m) = ordlaunch::maker_of(db, p, id)? else { return Ok(false) };
    Ok(made_by(p, &m, who) || keys.iter().any(|k| made_by(p, &m, k)))
}

/// The height from which `claim`'s holder has held it: the block of the coin it sits on now (u32::MAX, nothing since,
/// when that can't be read). A deploy key made before it is one the name's earlier holding made.
pub fn held_since(db: &ChainDb, p: &ChainParams, claim: &str) -> u32 {
    let at = ord::inscription(db, p, claim).and_then(|v| v["at"].as_str().map(String::from));
    let op = at.as_deref().and_then(|a| {
        let mut it = a.split(':');
        Some(arcade_chain::OutPoint { txid: arcade_chain::Hash256::from_hex(it.next()?).ok()?, vout: it.next()?.parse().ok()? })
    });
    op.and_then(|op| db.coin(p, &op).ok().flatten()).map_or(u32::MAX, |c| c.height)
}

/// The deploy keys of `name` now: the newest op per key among deploy-key inscriptions its holder `who` made and holds
/// now, inscribed at or after height `since` ([`held_since`]). Err when a key inscription's maker can't be read here.
pub fn deploy_keys(db: &ChainDb, p: &ChainParams, name: &str, who: &str, since: u32, newest: &[(u64, String)]) -> Result<Vec<String>, String> {
    let mut decided: std::collections::HashMap<String, bool> = Default::default();
    for (_, id) in newest.iter().take(SCAN) {
        let Some(v) = json_of(db, p, id, DEPLOY_KEY, 4096) else { continue };
        if site_name(v["name"].as_str().unwrap_or("")).as_deref() != Some(name) || owner_now(db, p, id).as_deref() != Some(who) {
            continue;
        }
        let Some(key) = v["key"].as_str().map(str::trim).filter(|k| !k.is_empty()) else { continue };
        if decided.contains_key(key) {
            continue;
        }
        let born = ord::inscription(db, p, id).and_then(|m| m["h"].as_u64()).unwrap_or(0);
        if born < since as u64 || !made_by_any(db, p, id, who, &[])? {
            continue;
        }
        decided.insert(key.to_string(), v["op"] == "add");
    }
    Ok(decided.into_iter().filter(|(_, add)| *add).map(|(k, _)| k).collect())
}

/// A deploy of `name` that counts now: made by its holder `who` or one of `keys` and held by one of them. {id, kind:
/// "deploy", number, height, by}. Err when it would count by where it is held but its maker can't be read here.
pub fn deploy(db: &ChainDb, p: &ChainParams, id: &str, name: &str, who: &str, keys: &[String]) -> Result<Option<Value>, String> {
    let Some(v) = json_of(db, p, id, DEPLOY, DEPLOY_MAX) else { return Ok(None) };
    if v["v"] != 2 || site_name(v["name"].as_str().unwrap_or("")).as_deref() != Some(name) {
        return Ok(None);
    }
    let Some(by) = owner_now(db, p, id) else { return Ok(None) };
    if by != who && !keys.contains(&by) {
        return Ok(None);
    }
    if !made_by_any(db, p, id, who, keys).map_err(|e| format!("deploy {id} of {name}: {e}"))? {
        return Ok(None);
    }
    let Some(meta) = ord::inscription(db, p, id) else { return Ok(None) };
    Ok(Some(json!({"id": id, "kind": "deploy", "number": meta["n"], "height": meta["h"], "by": by})))
}

/// A name's site: {name, claim, holder, page, site}. `page` is the newest record its holder holds (null
/// when there is none); `holder` is null when nobody holds the name. `site` is {kind: "deploy", id, …} when the
/// newest that counts is a deploy (then `page` is null). `error`: a deploy or key that may count can't be checked here
/// (its maker's transactions aren't kept), so nothing older is answered as the site. `newest`: the chain's records,
/// newest first (`records`, at most SCAN are read).
pub fn site(db: &ChainDb, p: &ChainParams, name: &str, newest: &[(u64, String)]) -> Value {
    let made = site_name(name);
    let mut out = json!({"name": made, "claim": null, "holder": null, "page": null});
    let Some(made) = made else { return out };
    let (claim, who) = holder(db, p, &made);
    out["claim"] = json!(claim);
    out["holder"] = json!(who);
    if let (Some(who), Some(claim)) = (who, claim) {
        let mut keys: Option<Result<Vec<String>, String>> = None;
        for (_, id) in newest.iter().take(SCAN) {
            if let Some(page) = record(db, p, id, Some(&made), Some(&who)) {
                out["page"] = page;
                break;
            }
            let keys = match keys.get_or_insert_with(|| deploy_keys(db, p, &made, &who, held_since(db, p, &claim), newest)) {
                Ok(k) => &*k,
                Err(e) => {
                    out["error"] = json!(e.clone());
                    break;
                }
            };
            match deploy(db, p, id, &made, &who, keys) {
                Ok(Some(d)) => {
                    out["site"] = d;
                    break;
                }
                Ok(None) => {}
                Err(e) => {
                    out["error"] = json!(e);
                    break;
                }
            }
        }
    }
    out
}

/// Every name with a record that counts, newest record first: [{name, page, number, height,
/// title}]. `mesh_only`: .mesh names only.
pub fn directory(db: &ChainDb, p: &ChainParams, newest: &[(u64, String)], mesh_only: bool) -> Vec<Value> {
    let mut holders: std::collections::HashMap<String, Option<String>> = Default::default();
    let mut claims: std::collections::HashMap<String, (Option<String>, Option<String>)> = Default::default();
    let mut done: std::collections::HashSet<String> = Default::default();
    let mut out = Vec::new();
    for (_, id) in newest.iter().take(SCAN) {
        // A deploy that counts: the name with its deploy as the page.
        if let Some(d) = json_of(db, p, id, DEPLOY, DEPLOY_MAX) {
            let Some(name) = site_name(d["name"].as_str().unwrap_or("")) else { continue };
            if done.contains(&name) || (mesh_only && !is_mesh(&name)) {
                continue;
            }
            let (claim, who) = claims.entry(name.clone()).or_insert_with(|| holder(db, p, &name)).clone();
            let (Some(who), Some(claim)) = (who, claim) else { continue };
            let since = held_since(db, p, &claim);
            // A deploy or key that can't be checked here: the name isn't listed (never with an older deploy).
            let Ok(keys) = deploy_keys(db, p, &name, &who, since, newest) else {
                done.insert(name.clone());
                continue;
            };
            let found = match deploy(db, p, id, &name, &who, &keys) {
                Ok(f) => f,
                Err(_) => {
                    done.insert(name.clone());
                    continue;
                }
            };
            if let Some(found) = found {
                done.insert(name.clone());
                out.push(json!({"name": name, "page": found["id"], "number": found["number"], "height": found["height"], "title": name, "kind": "deploy"}));
            }
            continue;
        }
        let Some(rec) = ord::content(db, p, id).ok().and_then(|(_, body)| parse(&body)) else { continue };
        if done.contains(&rec.name) || (mesh_only && !is_mesh(&rec.name)) {
            continue;
        }
        let who = holders.entry(rec.name.clone()).or_insert_with(|| holder(db, p, &rec.name).1).clone();
        if let Some(found) = record(db, p, id, Some(&rec.name), who.as_deref()) {
            done.insert(rec.name.clone());
            out.push(json!({"name": found["name"], "page": found["id"], "number": found["number"], "height": found["height"],
                            "title": title_of(rec.page("/"))}));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_addresses() {
        assert_eq!(site_name(" Yours.Mesh ").as_deref(), Some("yours.mesh"));
        assert_eq!(site_name("100.pepemap"), None);
        assert_eq!(site_name("nodot"), None);
        assert_eq!(name_of("yours.pepe"), None);
        assert_eq!(split_address("mesh://Yours.mesh/About/", false), (Some("yours.mesh".into()), "/about".into()));
        assert_eq!(split_address("yours.pepe", false), (None, "/".into()));
        assert_eq!(split_address("yours.pepe/a/b", true), (Some("yours.pepe".into()), "/a/b".into()));
        assert!(is_path("/") && is_path("/a/b.c/d_e/f-g") && !is_path("/a/b/c/d/e") && !is_path("/A") && !is_path("a") && !is_path("//"));
        // No "." or ".." words (a browser folds them away); dots inside a word are a file name's.
        for bad in ["/..", "/.", "/a/..", "/a/../b", "/./a", "/a/.", "/../../rpc"] {
            assert!(!is_path(bad) && has_dot_segment(bad), "{bad}");
        }
        assert!(is_path("/a..b") && is_path("/.well-known") && is_path("/a/...") && is_path("/v1.2/x.y.z"));
    }

    /// A mirror's host is one on the public internet: no address of this computer or the home network, written any
    /// way, and no name kept for local use (review of PR 98).
    #[test]
    fn a_mirror_names_only_public_hosts() {
        let ip = |s: &str| public_ip(s.parse().unwrap());
        for private in ["127.0.0.1", "127.255.255.254", "0.0.0.0", "0.1.2.3", "10.0.0.1", "10.255.255.255", "172.16.0.1", "172.31.255.255", "192.168.1.1", "169.254.169.254",
                        "100.64.0.1", "100.127.255.255", "198.18.0.1", "198.19.255.255", "224.0.0.1", "239.255.255.250", "240.0.0.1", "255.255.255.255",
                        "::", "::1", "fc00::1", "fd12:3456::1", "fe80::1", "febf::1", "fec0::1", "ff02::1", "::ffff:127.0.0.1", "::ffff:192.168.1.1", "::10.0.0.1",
                        "64:ff9b::7f00:1", "64:ff9b::c0a8:101", "2002:7f00:1::", "2002:c0a8:101::1", "2002:a00:1::"] {
            assert!(!ip(private), "{private}");
        }
        for public in ["1.1.1.1", "8.8.8.8", "100.63.255.255", "100.128.0.1", "172.15.255.255", "172.32.0.1", "192.167.1.1", "169.253.1.1", "198.17.0.1", "198.20.0.1", "223.255.255.255",
                       "2606:4700:4700::1111", "2001:4860:4860::8888", "::ffff:8.8.8.8", "64:ff9b::808:808", "2002:808:808::1", "fbff::1"] {
            assert!(ip(public), "{public}");
        }
        for ok in ["https://arcade-nodes.com/", "https://sub.example.org:8443/site/", "https://1.1.1.1/", "https://xn--bcher-kva.example/"] {
            assert_eq!(mirror_url(ok).as_deref(), Some(ok), "{ok}");
        }
        for bad in ["https://localhost/", "https://localhost:8420/rpc", "https://LOCALHOST./", "https://127.0.0.1/", "https://127.0.0.1:8420/", "https://10.0.0.5/", "https://192.168.1.1/admin",
                    "https://169.254.169.254/latest/meta-data", "https://100.64.1.1/", "https://0.0.0.0/", "https://router/", "https://nas.local/", "https://printer.lan/",
                    "https://db.internal/", "https://x.localhost/", "https://box.home.arpa/", "https://2130706433/", "https://127.1/", "https://0x7f.0.0.1/", "https://017700000001/",
                    "https://a..b.com/", "https://.com/", "https://hidden.onion/", "https://fe80::1/", "https://::1/"] {
            assert_eq!(mirror_url(bad), None, "{bad}");
        }
        // A record naming one keeps the page as its inscribed copy, or drops it.
        let id = format!("{}i0", "ab".repeat(32));
        assert_eq!(Page::from_json(&json!({"mirror": {"url": "https://192.168.1.1/"}, "id": id})), Some(Page::Id(id)));
        assert_eq!(Page::from_json(&json!({"mirror": {"url": "https://localhost/"}})), None);
    }

    #[test]
    fn an_app_door_page() {
        let t = "1d2b7c4ed3a0ec423aef184706ce9ec05214e7c37db6eb9368a75c9cba47efaa";
        let id = format!("{t}i0");
        let door = Page::App { chain: "peptest".into(), txid: t.into(), id: None };
        assert_eq!(Page::from_json(&json!({"app": {"chain": "PEPTEST", "txid": t.to_uppercase()}})), Some(door.clone()));
        assert_eq!(door.kind(), "app");
        assert_eq!(Page::from_json(&door.to_json()), Some(door));
        // With a page for arcades without doors: they read it as that "id".
        let both = Page::from_json(&json!({"app": {"chain": "peptest", "txid": t}, "id": id})).unwrap();
        assert_eq!(both, Page::App { chain: "peptest".into(), txid: t.into(), id: Some(id.clone()) });
        assert_eq!(both.to_json()["id"], json!(id));
        // A broken door is the plain page, or nothing.
        assert_eq!(Page::from_json(&json!({"app": {"chain": "peptest", "txid": "abc"}, "id": id})), Some(Page::Id(id)));
        assert_eq!(Page::from_json(&json!({"app": {"chain": "x", "txid": t}})), None);
        let r = parse(format!(r#"{{"p":"mesh","name":"ashvale.dgb","pages":{{"/":{{"app":{{"chain":"peptest","txid":"{t}"}}}}}}}}"#).as_bytes()).unwrap();
        assert_eq!(r.page("/").map(Page::kind), Some("app"));
        // A .mesh site stays MeshText only.
        assert!(parse(format!(r#"{{"p":"mesh","name":"yours.mesh","pages":{{"/":{{"app":{{"chain":"peptest","txid":"{t}"}}}}}}}}"#).as_bytes()).is_none());
    }

    #[test]
    fn records_read() {
        let r = parse(br##"{"p":"mesh","name":"yours.mesh","pages":{"/":"# Hello\nhi","/About":"x","/pic":{"id":"00"},"bad path":"y"}}"##).unwrap();
        assert_eq!(r.name, "yours.mesh");
        assert_eq!(r.pages, vec![("/".to_string(), Page::Text("# Hello\nhi".into())), ("/about".to_string(), Page::Text("x".into()))]);
        // A .mesh site holds MeshText only and is small; another name's may hold HTML or an id.
        assert!(parse(br#"{"p":"mesh","name":"yours.mesh","pages":{"/":{"html":"<p>"}}}"#).is_none());
        let id = format!("{}i0", "ab".repeat(32));
        let body = format!(r#"{{"p":"mesh","name":"yours.pepe","pages":{{"/":{{"html":"<TITLE>A  B</title>"}},"/g":{{"id":" {} "}}}}}}"#, id.to_uppercase().replace('I', "i"));
        let r = parse(body.as_bytes()).unwrap();
        assert_eq!(r.page("/g"), Some(&Page::Id(id)));
        assert_eq!(title_of(r.page("/")), "A B");
        assert!(parse(br#"{"p":"dns","name":"yours.pepe","pages":{"/":"x"}}"#).is_none());
        assert!(parse(br#"{"p":"mesh","name":"yours.pepe","pages":["x"]}"#).is_none());
        let big = |n: usize| format!(r#"{{"p":"mesh","name":"yours.pepe","pages":{{"/":"{}"}}}}"#, "a".repeat(n - r#"{"p":"mesh","name":"yours.pepe","pages":{"/":""}}"#.len()));
        assert!(parse(big(RECORD_MAX).as_bytes()).is_some() && parse(big(RECORD_MAX + 1).as_bytes()).is_none());
        assert!(parse(format!(r#"{{"p":"mesh","name":"yours.mesh","pages":{{"/":"{}"}}}}"#, "a".repeat(SITE_MAX)).as_bytes()).is_none());
        // A page at a "." or ".." path is dropped; the record still counts as before (even with no page left).
        let r = parse(br#"{"p":"mesh","name":"yours.pepe","pages":{"/..":"up","/a/../b":"x","/":"home","/./x":"y"}}"#).unwrap();
        assert_eq!(r.pages, vec![("/".to_string(), Page::Text("home".into()))]);
        let r = parse(br#"{"p":"mesh","name":"yours.pepe","pages":{"/..":"up"}}"#).unwrap();
        assert!(r.pages.is_empty() && r.page("/").is_none());
        // The first 24 paths written count, in that order; a later duplicate replaces the value.
        let many: Vec<String> = (0..30).rev().map(|i| format!(r#""/p{i}":"{i}""#)).collect();
        let r = parse(format!(r#"{{"p":"mesh","name":"yours.pepe","pages":{{{},"/p29":"again"}}}}"#, many.join(",")).as_bytes()).unwrap();
        assert_eq!(r.pages.len(), 24);
        assert_eq!(r.pages[0], ("/p29".to_string(), Page::Text("again".into())));
        assert!(r.page("/p5").is_none());
    }

    #[test]
    fn titles_and_pictures() {
        let t = |s: &str| title_of(Some(&Page::Text(s.to_string())));
        assert_eq!(t("\n=> a.mesh A\nfirst line\n## Heading  \nmore"), "Heading");
        assert_eq!(t("```\nart\n```\nplain"), "art");
        assert_eq!(t("![x](y)\nplain\r\nnext"), "plain");
        assert_eq!(t(""), "");
        assert_eq!(title_of(Some(&Page::Id("x".into()))), "");
        let t = "1d2b7c4ed3a0ec423aef184706ce9ec05214e7c37db6eb9368a75c9cba47efaa";
        let app = Page::App { chain: "peptest".into(), txid: t.into(), id: None };
        assert_eq!(title_of(Some(&app)), "");
        let id = format!("{}i12", "0f".repeat(32));
        let text = format!("![A cat]( {} )\n```\n![no]({id})\n```\n  ![]({id})  \n![bad](xyz)", id.to_uppercase());
        assert_eq!(pictures_of(&text), vec![id.clone(), id]);
    }
}
