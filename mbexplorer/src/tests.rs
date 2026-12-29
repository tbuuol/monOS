//! Liste und Antworten gegen einen nachgebauten Knoten: echte Transaktionen aus echten Befehlen, mb_events wie chaind

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use arcade_chain::params::LITECOIN_TEST;
use arcade_chain::{Hash256, OutPoint, Tx, TxIn, TxOut};
use serde_json::{json, Value};

use crate::api::Api;
use crate::cmd::{id_of, Cmd, What};
use crate::extract::op_returns;
use crate::list::{List, Net};
use crate::node::Node;
use crate::wire::Addr;

const A: Addr = Addr::P2wpkh([1; 20]);
const B: Addr = Addr::P2wpkh([2; 20]);

fn text(a: &Addr) -> String {
    crate::addr::address_of(&LITECOIN_TEST, &a.script()).unwrap().1
}

/// Eine Transaktion mit diesem Befehl; `n` macht sie einmalig
fn tx(n: u32, c: &Cmd) -> (String, String) {
    let mut outputs: Vec<TxOut> = op_returns(&c.encode(), 100_000, 1).unwrap().into_iter().map(|s| TxOut { value: 0, script_pubkey: s }).collect();
    outputs.push(TxOut { value: 5, script_pubkey: A.script() });
    let t = Tx { version: 2, time: None, inputs: vec![TxIn { prevout: OutPoint { txid: Hash256([9; 32]), vout: n }, script_sig: vec![], sequence: 0, witness: vec![] }],
        outputs, lock_time: 0, txid: Hash256::ZERO, raw: vec![], hogex: false };
    let raw = t.encode_legacy();
    let t = Tx::parse_with(&raw, &LITECOIN_TEST.format).unwrap();
    (t.txid.to_string(), raw.iter().map(|b| format!("{b:02x}")).collect())
}

#[derive(Clone)]
struct Made {
    txid: String,
    hex: String,
    event: Value,
}

fn made(n: u32, from: &Addr, c: &Cmd, why: Option<&str>, note: Value) -> Made {
    let (txid, hex) = tx(n, c);
    let mut event = json!({"txid": txid, "op": c.op(), "sender": text(from), "ok": why.is_none(), "why": why});
    if !note.is_null() {
        event["note"] = note;
    }
    Made { txid, hex, event }
}

struct Fake {
    blocks: Vec<(String, Vec<Made>)>,
    active: Value,
    rules: u64,
    extra: HashMap<String, Value>,
}

impl Fake {
    fn call(&self, m: &str, p: &Value) -> Result<Value, (i64, String)> {
        let at = |i: usize| p[i].as_u64().and_then(|h| self.blocks.get(h as usize));
        match m {
            "mb_status" => Ok(json!({"height": self.blocks.len() - 1, "activation": self.active, "rules": self.rules})),
            "getblockhash" => at(0).map(|b| json!(b.0)).ok_or((-8, "out of range".into())),
            "getblockheader" => self.blocks.iter().position(|b| b.0 == p[0]).map(|h| json!({"time": 1000 + h})).ok_or((-5, "not found".into())),
            "mb_events" => Ok(json!(at(0).map_or(vec![], |b| b.1.iter().map(|x| x.event.clone()).collect()))),
            "getrawtransaction" => at(1).and_then(|b| b.1.iter().find(|x| x.txid == p[0])).map(|x| json!({"hex": x.hex, "height": p[1]})).ok_or((-5, "not found".into())),
            m => self.extra.get(m).cloned().ok_or((-32601, format!("no {m}"))),
        }
    }
}

fn node(f: Arc<Mutex<Fake>>) -> Node {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap().to_string();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let mut s = s.unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut len = 0;
            loop {
                let mut h = String::new();
                r.read_line(&mut h).unwrap();
                if let Some(n) = h.strip_prefix("Content-Length: ") { len = n.trim().parse().unwrap(); }
                if h.trim().is_empty() { break; }
            }
            let mut b = vec![0; len];
            r.read_exact(&mut b).unwrap();
            let q: Value = serde_json::from_slice(&b).unwrap();
            let f = f.lock().unwrap();
            let a: Vec<Value> = q.as_array().unwrap().iter().map(|c| match f.call(c["method"].as_str().unwrap(), &c["params"]) {
                Ok(v) => json!({"id": c["id"], "result": v, "error": null}),
                Err((n, m)) => json!({"id": c["id"], "result": null, "error": {"code": n, "message": m}}),
            }).collect();
            let _ = write!(s, "HTTP/1.1 200 OK\r\n\r\n{}", Value::Array(a));
        }
    });
    Node { addr }
}

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("mbexp-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn ip_name(name: &str) -> Cmd {
    Cmd::IpName { tld: "moon".into(), ip: [1, 0, 0, 1], name: name.into() }
}

/// Block 1 davor, 2 Aktivierung + TLD, 3 IP mit Name + Token, 4 Angebot, 5 zwei Annahmen, 6 eine bezahlt, 7 ein Fehler
fn fake() -> Fake {
    let id = |m: &Made| id_of(&Hash256::from_hex(&m.txid).unwrap());
    let act = made(1, &A, &Cmd::Activate { text: "MoonBrix on Litecoin Testnet4 activated".into(), genesis: [3; 32], fee_addr: text(&A), prices: vec![(1, 100)], mono: None, message: "hi".into() }, None, Value::Null);
    let tld = made(2, &A, &Cmd::TldClaim { tld: "Moon".into(), mode: 1, message: "<b>first</b>".into() }, None, Value::Null);
    let ip = made(3, &A, &Cmd::IpClaim { tld: "moon".into(), ip: [1, 0, 0, 1] }, None, Value::Null);
    let name = made(4, &A, &ip_name("home"), None, Value::Null);
    let tok = made(5, &A, &Cmd::PropCreate { tld: "moon".into(), ip: [1, 0, 0, 1], kind: 2, name: "Moon Gold".into(), ticker: "gold".into(), supply: Some(500) }, None, Value::Null);
    let sell = made(6, &A, &Cmd::Sell { replaces: [0; 32], ticker: "GOLD".into(), what: What::Amount(100), price: 7, window: 2 }, None, Value::Null);
    let got = |until: u32| json!({"ticker": "GOLD", "amount": "50", "price": "4", "until": until});
    let take = made(7, &B, &Cmd::Accept { offer: id(&sell), amount: 50 }, None, got(7));
    let late = made(8, &B, &Cmd::Accept { offer: id(&sell), amount: 50 }, None, got(9));
    let pay = made(9, &B, &Cmd::Pay { accept: id(&take) }, None, json!({"ticker": "GOLD", "amount": "50", "price": "4", "seller": text(&A)}));
    let bad = made(10, &B, &Cmd::TokenSend { ticker: "GOLD".into(), amount: 999, to: A }, Some("not enough"), Value::Null);
    let mut junk = made(11, &B, &Cmd::Part { data: vec![1] }, Some("unknown command"), Value::Null);
    junk.event["op"] = Value::Null;
    let b = |h: u32, t: Vec<Made>| (format!("h{h}"), t);
    Fake {
        active: json!({"h": 2, "txid": act.txid, "owner": text(&A), "prices": [[1, 100]], "message": "hi"}),
        blocks: vec![b(0, vec![]), b(1, vec![]), b(2, vec![act, tld]), b(3, vec![ip, name, tok]), b(4, vec![sell]), b(5, vec![take, late]), b(6, vec![pay]), b(7, vec![bad, junk])],
        rules: 2,
        extra: HashMap::from([("mb_offers".to_string(), json!([])), ("mb_tlds".to_string(), json!([{"tld": "moon", "owner": text(&A), "mode": 1, "limit": 1}])),
            ("mb_property".to_string(), json!({"ticker": "GOLD", "total": "500", "owner": text(&A)})), ("mb_ip".to_string(), Value::Null),
            ("mb_holders".to_string(), json!([{"address": "x", "free": "100", "offered": "0", "reserved": "0"}, {"address": "y", "free": "250", "offered": "100", "reserved": "50"}, {"address": "z", "free": "0", "offered": "0", "reserved": "0"}]))]),
    }
}

fn list(d: &Path, f: &Arc<Mutex<Fake>>) -> List {
    List::open(d, Net { id: "tltc", name: "Litecoin testnet", unit: "tLTC", params: &LITECOIN_TEST, mono_ref: false }, node(f.clone())).unwrap()
}

fn read(name: &str, f: Fake) -> (PathBuf, Arc<Mutex<Fake>>, List) {
    let (d, f) = (dir(name), Arc::new(Mutex::new(f)));
    let l = list(&d, &f);
    assert!(!l.step().unwrap());
    (d, f, l)
}

fn ops(l: &List) -> Vec<(u32, u32, Option<u64>, bool)> {
    l.read().rows.iter().map(|r| (r.h, r.i, r.op, r.ok)).collect()
}

fn all() -> Vec<(u32, u32, Option<u64>, bool)> {
    vec![(2, 0, Some(0), true), (2, 1, Some(2), true), (3, 0, Some(9), true), (3, 1, Some(11), true), (3, 2, Some(19), true), (4, 0, Some(31), true),
        (5, 0, Some(33), true), (5, 1, Some(33), true), (6, 0, Some(34), true), (7, 0, Some(20), false), (7, 1, None, false)]
}

#[test]
fn the_list_holds_every_command_in_order_and_survives_its_file() {
    let (d, f, l) = read("order", fake());
    assert_eq!((ops(&l), l.done()), (all(), 7));
    let before = l.read().rows.clone();
    drop(l);
    // ohne Knoten steht alles da
    f.lock().unwrap().blocks.truncate(1);
    let l = list(&d, &f);
    assert_eq!((l.read().rows.clone(), l.done()), (before, 7));
    let st = l.read();
    assert_eq!((st.tlds.len(), st.ips, st.sales.len(), st.props["GOLD"].decimals()), (1, 1, 1, 8));
    assert_eq!(st.names[&("moon".to_string(), "1.0.0.1".to_string())], "home");
    // angelegt, angeboten, zweimal angenommen, bezahlt, vergeblich gesendet
    assert_eq!(st.by_tick["GOLD"].len(), 6);
    // der Verkaeufer sieht auch, was andere mit seinem Angebot tun
    assert_eq!((st.by_addr[&text(&A)].len(), st.by_addr[&text(&B)].len()), (10, 5));
}

#[test]
fn a_half_written_step_is_forgotten() {
    let (d, f, l) = read("half", fake());
    drop(l);
    let p = d.join("tltc.rows");
    let good = std::fs::read_to_string(&p).unwrap();
    std::fs::write(&p, format!("{good}[8,0,1,\"aa\",2,tr")).unwrap();
    let l = list(&d, &f);
    assert_eq!((l.read().rows.len(), std::fs::read_to_string(&p).unwrap() == good), (11, true));
    drop(l);
    std::fs::write(&p, good.lines().next().unwrap()).unwrap();
    let l = list(&d, &f);
    assert_eq!((l.read().rows.len(), l.done()), (0, 0));
    l.step().unwrap();
    assert_eq!(ops(&l), all());
}

#[test]
fn a_reorg_and_a_changed_verdict_are_read_again() {
    let (_, f, l) = read("reorg", fake());
    {
        let mut f = f.lock().unwrap();
        f.blocks[6] = ("x6".into(), vec![]);
        f.blocks[7] = ("x7".into(), vec![made(12, &A, &ip_name(""), None, Value::Null)]);
    }
    l.step().unwrap();
    assert_eq!(ops(&l)[8..], [(7, 0, Some(11), true)]);
    {
        let st = l.read();
        assert!(st.names.is_empty() && st.paid.is_empty() && st.sales.is_empty());
    }
    // derselbe Block, aber der Index hatte noch das alte Ereignis
    f.lock().unwrap().blocks[7].1[0].event["ok"] = json!(false);
    l.step().unwrap();
    assert_eq!(ops(&l)[8..], [(7, 0, Some(11), false)]);
    assert_eq!(l.read().names.len(), 1);
}

#[test]
fn new_rules_in_the_node_read_everything_again() {
    let (_, f, l) = read("rules", fake());
    {
        let mut f = f.lock().unwrap();
        f.rules = 3;
        f.blocks[7].1.clear();
    }
    l.step().unwrap();
    assert_eq!(ops(&l), all()[..9]);
}

#[test]
fn a_node_that_reads_again_does_not_empty_the_list() {
    let (_, f, l) = read("behind", fake());
    let kept = {
        let mut f = f.lock().unwrap();
        f.active = Value::Null;
        f.blocks.split_off(2)
    };
    l.step().unwrap();
    assert_eq!(ops(&l), all());
    // zurueck ist sie erst weg, wenn der Knoten so weit ist und es dort keine Aktivierung mehr gibt
    f.lock().unwrap().blocks.extend(kept);
    l.step().unwrap();
    assert_eq!((l.read().rows.len(), l.read().active.is_none()), (0, true));
}

#[test]
fn a_command_that_differs_from_the_nodes_is_an_error() {
    let mut f = fake();
    f.blocks[7].1[0].event["op"] = json!(21);
    let l = list(&dir("differs"), &Arc::new(Mutex::new(f)));
    assert!(l.step().unwrap_err().contains("command 20"));
    assert_eq!(l.done(), 0);
}

fn api(name: &str) -> Api {
    Api::new(vec![Arc::new(read(name, fake()).2)])
}

fn ask(a: &Api, url: &str) -> Value {
    let (code, body) = a.answer(url);
    assert_eq!(code, 200, "{url}: {body}");
    serde_json::from_str(&body).unwrap()
}

#[test]
fn a_chain_without_activation_is_not_there() {
    let mut f = fake();
    f.active = Value::Null;
    let a = Api::new(vec![Arc::new(read("hidden", f).2)]);
    assert_eq!(ask(&a, "/api/status"), json!([]));
    assert_eq!(a.answer("/api/tltc/home").0, 404);
}

#[test]
fn start_lists_and_filters() {
    let a = api("start");
    let v = ask(&a, "/api/tltc/home");
    assert_eq!(v["counts"], json!({"txs": 11, "tlds": 1, "ips": 1, "tokens": 1, "nfts": 0, "inscriptions": 0, "sales": 1}));
    assert_eq!((&v["txs"][1]["why"], &v["names"]["GOLD"]["decimals"], &v["activation"]["prices"]), (&json!("not enough"), &json!(8), &json!([[1, "100"]])));
    let n = |k: &str| ask(&a, &format!("/api/tltc/txs?kind={k}"))["total"].as_u64().unwrap();
    assert_eq!((n(""), n("names"), n("tokens"), n("dex"), n("files"), n("other"), n("invalid")), (11, 3, 2, 4, 0, 1, 2));
    let v = ask(&a, "/api/tltc/tlds");
    assert_eq!((&v["tlds"][0]["tld"], &v["tlds"][0]["ips"], &v["tlds"][0]["message"]), (&json!("moon"), &json!(1), &json!("<b>first</b>")));
}

/// "Your files" der Arcade: nur was die Adresse selbst eingeschrieben hat, neueste zuerst, nichts Abgelehntes
#[test]
fn the_files_of_one_address() {
    let mut f = fake();
    let file = |n: u32, from: &Addr, name: &str, why| made(n, from, &Cmd::Inscribe { mime: "image/png".into(), name: name.into(), data: vec![n as u8] }, why, Value::Null);
    f.blocks.push(("h8".into(), vec![file(20, &A, "one", None), file(21, &B, "two", None), file(22, &A, "bad", Some("too large"))]));
    f.blocks.push(("h9".into(), vec![file(23, &A, "three", None)]));
    let a = Api::new(vec![Arc::new(read("files", f).2)]);
    let names = |q: &str| {
        let v = ask(&a, &format!("/api/tltc/inscriptions?{q}"));
        (v["total"].as_u64().unwrap(), v["inscriptions"].as_array().unwrap().iter().map(|i| i["name"].as_str().unwrap().to_string()).collect::<Vec<_>>())
    };
    assert_eq!(names("page=1"), (3, vec!["three".into(), "two".into(), "one".into()]));
    assert_eq!(names(&format!("by={}", text(&A))), (2, vec!["three".into(), "one".into()]));
    assert_eq!(names(&format!("by={}&kind=text", text(&A))).0, 0);
    assert_eq!(names("by=nobody").0, 0);
}

#[test]
fn an_offer_and_what_became_of_it() {
    let a = api("offer");
    let v = ask(&a, "/api/tltc/dex");
    assert_eq!((v["running"].as_array().unwrap().len(), &v["running"][0]["of"]["ticker"]), (1, &json!("GOLD")));
    assert_eq!((&v["sales"][0]["price"], &v["sales"][0]["seller"]), (&json!("4"), &json!(text(&A))));
    let v = ask(&a, "/api/tltc/block/5");
    assert_eq!((&v["txs"][0]["state"], &v["txs"][1]["state"], &v["before"], &v["after"]), (&json!("paid"), &json!("running"), &json!(4), &json!(6)));
}

#[test]
fn holders_are_sorted_with_all_three_balances() {
    let v = ask(&api("holders"), "/api/tltc/token/gold/holders");
    let h = v["holders"].as_array().unwrap();
    assert_eq!((h.len(), &h[0]["address"], &h[0]["total"], &h[0]["share"]), (2, &json!("y"), &json!("400"), &json!(80.0)));
}

#[test]
fn the_search_finds_names_tokens_blocks_and_addresses() {
    let a = api("search");
    let hit = |q: &str| ask(&a, &format!("/api/tltc/search?q={q}"))["hits"].clone();
    assert_eq!(hit("home.moon"), json!([{"kind": "ip", "ip": "1.0.0.1.moon", "name": "home.moon"}]));
    assert_eq!(hit("%40HOM")[0]["kind"], "ip");
    assert_eq!(hit("moon")[0], json!({"kind": "tld", "tld": "moon"}));
    assert_eq!(hit("gold")[0]["token"]["ticker"], "GOLD");
    assert_eq!(hit("5"), json!([{"kind": "block", "block": 5, "txs": 2}]));
    assert_eq!(hit(&text(&B))[0]["kind"], "address");
    assert_eq!(hit("nothing"), json!([]));
    assert_eq!(a.answer("/api/tltc/address/ltc1qnotanaddressofthischain00000").0, 404);
    assert_eq!(a.answer("/api/tltc/ip/2.0.0.1.moon").0, 404);
}
