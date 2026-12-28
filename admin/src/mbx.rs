//! MoonBrix auf Kotia, der Heimat (Plan /state/log/moonbrix-s4-plan-2026-12-19.md, Spec /state/log/moonbrix-spec.md).
//!
//! * Lesen: die mb_*-Methoden von chaind kotia (Freigabe-Port, ohne Cookie). Die Box rechnet nichts selbst nach.
//! * Schreiben: der Browser kodiert den Befehl selbst (moonbrix.js, dieselben Bytes wie chaind-moonbrix cmd.rs) und
//!   schickt nur die Nutzlast. Die Box fragt chaind `mb_outputs`, wohin sie gehoert (auf Kotia: OP_RETURN, bis 15.000
//!   Bytes je Ausgabe, bis 6 je Transaktion; passt sie nicht: der Grund), und baut die UNSIGNIERTE Kotia-Transaktion nur aus den Coins der
//!   Konto-Adresse: zuerst die OP_RETURN-Ausgaben, dann das Ziel (wenn der Befehl eins braucht), dann Zahlungen (z. B.
//!   die TLD-Gebuehr), zuletzt das Wechselgeld. Der Browser prueft vor dem Signieren, dass das OP_RETURN genau seine
//!   Bytes traegt; gesendet wird ueber /api/chainsend (wallets.rs pay_send: nur genau dieses Angebot).
//! * tLTC / tBTC (Upload nach Wahl, Nutzer 2026-12-19): ord.rs mb_offer (/api/ord/mb), von der SegWit-Adresse; zu
//!   grosse Befehle als Taproot-Umschlag (Commit + Reveal wie eine Inschrift).
//! * Gebuehr wie bei jeder Zahlung (wallets.rs pay_offer): der Browser fragt zuerst mit fee 0, signiert, liest die
//!   Groesse ab und fragt mit (vByte + 1) x Satz noch einmal.

use serde_json::{json, Value};

use crate::App;

/// Das Netz der Heimat (chaind kotia)
pub const NET: &str = "kot";

/// Die Lese-Methoden, die die Seite fragen darf (alle nur lesend; mb_outputs fragt nur die Box selbst)
pub const READ: &[&str] = &[
    "mb_status", "mb_tld", "mb_tlds", "mb_ip", "mb_owner", "mb_files", "mb_inscription", "mb_property", "mb_balances", "mb_messages",
    "mb_msgkey", "mb_wallets", "mb_swaps", "mb_events", "mb_apps", "mb_waiting",
    "mb_properties", "mb_holders", "mb_nft", "mb_nfts", "mb_offers", "mb_offer", "mb_trades", "mb_parts",
];

fn port() -> Result<&'static str, String> {
    crate::wallets::own_port(NET).ok_or_else(|| "The Kotia node does not run here.".to_string())
}

/// Eine mb_*-Methode von chaind kotia
pub fn call(method: &str, params: Value) -> Result<Value, String> {
    crate::wallets::share_rpc(port()?, method, params)
}

/// Dieselbe Frage kurz (wallets.rs share_quick): Stand und Namen fragt jede offene Seite, sie duerfen niemanden aufhalten
pub fn quick(method: &str, params: Value) -> Result<Value, String> {
    crate::wallets::share_quick(port()?, method, params)
}

/// Die Ketten mit MoonBrix in dieser Reihenfolge (Apps: Kotia zuerst; Upload nur hierhin, Nutzer 2026-12-19 H1)
// "ltc" = Litecoin main (Nutzer 2026-12-20: MoonBrix-Index auf ltcmain, Aktivierung sendet er selbst)
// "btc" (Nutzer 2026-12-25): bis zur Aktivierung zeigt die Seite Karte und Reiter nur seinem Konto
pub const NETS: [&str; 5] = [NET, "ltctest", "btctest", "ltc", "btc"];

/// Eine mb_*-Methode von chaind auf `net` (eine der NETS, eigener Knoten)
pub fn call_on(net: &str, method: &str, params: Value) -> Result<Value, String> {
    if !NETS.contains(&net) {
        return Err(format!("MoonBrix does not run on {net} here"));
    }
    let port = crate::wallets::own_port(net).ok_or_else(|| format!("the {net} node does not run here"))?;
    if matches!(method, "mb_status" | "mb_owner") {
        return crate::wallets::share_quick(port, method, params);
    }
    crate::wallets::share_rpc(port, method, params)
}

/// Eine MoonBrix-Inschrift (auch grosse Dateien, chaind setzt sie zusammen) auf irgendeiner MoonBrix-Kette:
/// (Inhaltstyp, Bytes)
pub fn inscription(id: &str) -> Option<(String, Vec<u8>)> {
    NETS.iter().find_map(|net| {
        let v = call_on(net, "mb_inscription", json!([id])).ok()?;
        Some((v["mime"].as_str()?.to_string(), hex::decode(v["content"].as_str()?).ok()?))
    })
}

/// Alle Apps einer MoonBrix-Kette (Befehl 27, mb_apps); ohne Knoten leer
pub fn apps(net: &str) -> Vec<Value> {
    call_on(net, "mb_apps", json!([])).ok().and_then(|v| v.as_array().cloned()).unwrap_or_default()
}

/// Fuer die Seite: nur die Lese-Methoden, auf Kotia oder (net) einer anderen MoonBrix-Kette
pub fn read(net: Option<&str>, method: &str, params: Value) -> Result<Value, String> {
    if !READ.contains(&method) {
        return Err("unknown MoonBrix method".into());
    }
    let net = net.unwrap_or(NET);
    let mut v = call_on(net, method, params).map_err(|e| crate::wallets::plain(net, &e))?;
    // mb_status: dazu die Spitze der Kette, damit die Seite sieht, ob MoonBrix schon bis oben gelesen hat (eine
    // Aktivierung zaehlt nur, wenn vorher keine andere stand - erst nach dem Aufholen sicher zu sagen)
    if method == "mb_status" && v.is_object() {
        if let Some(port) = crate::wallets::own_port(net) {
            v["tip"] = crate::wallets::share_quick(port, "getblockcount", json!([])).unwrap_or(Value::Null);
        }
    }
    Ok(v)
}

/// Eine Nutzlast pruefen: "MB" + Befehl, hex
fn payload_of(hex_s: &str) -> Result<Vec<u8>, String> {
    let p = hex::decode(hex_s.trim()).map_err(|_| "payload: hex")?;
    if p.get(..2) != Some(b"MB".as_slice()) {
        return Err("payload: not a MoonBrix command".into());
    }
    Ok(p)
}

/// Wer zahlt und unterschreibt: die Kotia-Adresse der Anmeldung (Account 1), oder ein anderer Account desselben Wallets, wenn der
/// Browser ihn nennt (`from`, Website-Plan Paket 4). Gebaut wird hier nur eine unsignierte Transaktion: ausgeben kann die Coins
/// allein, wem die Adresse gehoert. Immer P2PKH (P2PK zaehlt in MoonBrix nicht, Spec 2.3)
fn payer(account: &str, b: &Value) -> Result<String, String> {
    match b["from"].as_str() {
        None => crate::home::home_address(account).ok_or_else(|| "this account has no Kotia address".into()),
        Some(a) if crate::home::script_of(a).is_some_and(|s| s.starts_with("76a914")) => Ok(a.into()),
        Some(_) => Err("from: not a Kotia address of an account".into()),
    }
}

/// Das Angebot fuer einen MoonBrix-Befehl: `b` = {"payload": hex, "pay": [{"to", "value"}], "fee": sat, "from": Adresse}. Wen ein
/// Befehl meint, steht in ihm selbst (Nutzer 2026-12-25): eine Transaktion an sich selbst, ausser den Zahlungen
pub fn offer(app: &App, account: &str, b: &Value) -> Result<Value, String> {
    let payload = payload_of(b["payload"].as_str().unwrap_or(""))?;
    let from = payer(account, b)?;
    let fee = b["fee"].as_u64().unwrap_or(0);
    // wohin die Nutzlast gehoert, nach den Bau-Werten von chaind kotia (chain.conf moonbrix_*)
    let placed = call("mb_outputs", json!([hex::encode(&payload)]))?;
    if placed["via"] != "opreturn" {
        return Err("This command needs Taproot, which Kotia does not have.".into());
    }
    let mut outputs: Vec<Value> = placed["scripts"].as_array().cloned().unwrap_or_default().into_iter().map(|s| json!({"value": 0, "script": s})).collect();
    let pays = b["pay"].as_array().cloned().unwrap_or_default();
    // dieselbe Zahlung ist schon unterwegs (anderes Geraet, neu geladene Seite): nicht noch einmal (LW1)
    if let Some(to) = pays.first().and_then(|p| p["to"].as_str()) {
        let p = crate::wallets::params(NET).ok_or("unknown chain")?;
        if let Some(t) = crate::waiting::same_command(&|m, q| call(m, q), p, &from, to, &payload)? {
            return Err(crate::waiting::already(&t.txid.to_hex()));
        }
    }
    for p in pays {
        let to = p["to"].as_str().unwrap_or("");
        let v = p["value"].as_u64().ok_or("pay: value missing")?;
        let s = crate::home::script_of(to).ok_or_else(|| format!("{to} is not a Kotia address."))?;
        let dust = crate::wallets::dust_hex(NET, &s);
        if v < dust {
            return Err(format!("A payment below the dust limit for {to} ({} KOT) cannot be sent.", crate::fmt_pep(dust)));
        }
        outputs.push(json!({"value": v, "script": s}));
    }
    // `parent`: eine eigene, noch unbestaetigte MoonBrix-Transaktion, deren Wechselgeld diese ausgibt -> sie steht im
    // Block zwingend danach (Name-Claim: IP claimen + benennen im selben Block, Nutzer 2026-12-19)
    let parent = b["parent"].as_str().filter(|p| p.len() == 64 && p.bytes().all(|c| c.is_ascii_hexdigit()));
    let mut v = fund_after(app, account, &from, outputs, fee, parent)?;
    v["payload"] = json!(hex::encode(&payload));
    Ok(v)
}

/// Eine unsignierte Kotia-Transaktion mit diesen Ausgaben (in dieser Reihenfolge), Coins nur von der Kotia-Adresse
/// des Kontos (bestaetigt, groesste zuerst), genau `fee` Gebuehr, Wechselgeld zurueck; als Angebot gemerkt
/// (/api/chainsend sendet nur genau dieses)
pub fn fund(app: &App, account: &str, outputs: Vec<Value>, fee: u64) -> Result<Value, String> {
    fund_after(app, account, &payer(account, &Value::Null)?, outputs, fee, None)
}

/// Die Kotia-Coins einer Adresse, die ein Befehl ausgeben darf: bestaetigt (oder `also`), reif, nicht gesperrt
fn usable(app: &App, from: &str, also: &dyn Fn(&Value) -> bool) -> Result<Vec<Value>, String> {
    let mut coins = crate::wallets::coins_on(app, NET, from)?;
    coins.retain(|c| (c["confirmations"].as_u64().unwrap_or(0) > 0 || also(c)) && !crate::wallets::blocked(c));
    Ok(coins)
}

/// So viele Teile hat eine grosse Datei hoechstens in einem Rutsch (so viele Coins teilt eine Transaktion auf)
pub const SPLIT_MOST: u64 = 100;

/// Was eine Aufteilung will: (Zahl der Coins, Wert je Coin)
pub fn split_of(b: &Value) -> Result<(u64, u64), String> {
    let n = b["n"].as_u64().filter(|n| (1..=SPLIT_MOST).contains(n)).ok_or(format!("n: 1 to {SPLIT_MOST}"))?;
    let v = b["value"].as_u64().filter(|v| (1_000..=100_000_000_000).contains(v)).ok_or("value: missing or out of range")?;
    Ok((n, v))
}

/// Steht die eigene Transaktion `old` noch im Mempool?
pub fn waiting(old: Option<&str>, call: &dyn Fn(&str, Value) -> Result<Value, String>) -> bool {
    old.filter(|t| t.len() == 64 && t.bytes().all(|c| c.is_ascii_hexdigit()))
        .is_some_and(|t| call("getrawtransaction", json!([t, 1])).is_ok_and(|r| r["height"].is_null()))
}

/// {"sent": [txid, ..]}: welche davon nicht (mehr) im Mempool stehen -> {"gone": [..]}. Bestaetigte zaehlen auch dazu: ob
/// ein Teil im Block steht, sagt der Seite mb_parts
pub fn gone(sent: &Value, call: &dyn Fn(&str, Value) -> Result<Value, String>) -> Result<Value, String> {
    let l: Vec<&str> = sent.as_array().map(|l| l.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    if l.len() as u64 > SPLIT_MOST || l.iter().any(|t| t.len() != 64 || !t.bytes().all(|c| c.is_ascii_hexdigit())) {
        return Err(format!("sent: at most {SPLIT_MOST} txids"));
    }
    let mut gone = Vec::new();
    for t in l {
        // nur die klare Antwort "steht nicht im Mempool" zaehlt, kein Ausfall des Knotens
        match call("getrawtransaction", json!([t, 1])) {
            Err(e) if e.contains("No such") => gone.push(t),
            Err(e) => return Err(e),
            Ok(r) if !r["height"].is_null() => gone.push(t),
            Ok(_) => {}
        }
    }
    Ok(json!({"gone": gone}))
}

/// Grosse Dateien (Plan 2026-12-25, Paket 5): jeder Teil ist eine eigene Transaktion und braucht einen eigenen
/// bestaetigten Coin. `b` = {"n", "value", "old": txid der vorigen Aufteilung, "fee"} -> {"ready": true} (genug Coins
/// da) | {"wait": true} (die vorige wartet auf ihren Block) | ein Angebot: n Coins zu `value` an die eigene Adresse
pub fn split(app: &App, account: &str, b: &Value) -> Result<Value, String> {
    if b["sent"].is_array() {
        return gone(&b["sent"], &|m, p| call(m, p));
    }
    let (n, value) = split_of(b)?;
    let from = payer(account, b)?;
    let coins = usable(app, &from, &|_| false)?;
    if coins.iter().filter(|c| c["sats"].as_u64().unwrap_or(0) >= value).count() as u64 >= n {
        return Ok(json!({"ready": true}));
    }
    if waiting(b["old"].as_str(), &|m, p| call(m, p)) {
        return Ok(json!({"wait": true}));
    }
    let mine = crate::home::script_of(&from).ok_or("this account has no Kotia address")?;
    fund_after(app, account, &from, vec![json!({"value": value, "script": mine}); n as usize], b["fee"].as_u64().unwrap_or(0), None)
}

/// Wie fund, bezahlt von `from`; mit `parent` zuerst (und als einzige unbestaetigte) die Ausgaben dieser Transaktion an `from`.
/// Das Angebot gehoert der Anmeldung (`account`): nur sie kann es senden
fn fund_after(app: &App, account: &str, from: &str, mut outputs: Vec<Value>, fee: u64, parent: Option<&str>) -> Result<Value, String> {
    let h = crate::home::home();
    let mine = crate::home::script_of(from).ok_or("this account has no Kotia address")?;
    let dust = crate::wallets::dust_hex(NET, &mine);
    // Kotia-Relay (qKotia policy/policy.cpp IsStandardTx, "multi-op-return"): mehr als ein OP_RETURN nur, wenn sie
    // hoechstens die Haelfte der Ausgaben sind -> mit Ausgaben an die eigene Adresse (je genau Staub) auffuellen; sie
    // bleiben dem Konto. Ohne Wechselgeld gezaehlt, das wegfallen kann (Nutzer 2026-12-20).
    let data = outputs.iter().filter(|o| o["script"].as_str().is_some_and(|s| s.starts_with("6a"))).count();
    if data > 1 {
        while outputs.len() < 2 * data {
            outputs.push(json!({"value": dust, "script": mine}));
        }
    }
    let need: u64 = outputs.iter().map(|o| o["value"].as_u64().unwrap_or(0)).sum();
    let from_parent = |c: &Value| parent.is_some_and(|p| c["txid"].as_str().is_some_and(|t| t.eq_ignore_ascii_case(p)));
    let mut coins = usable(app, from, &from_parent)?;
    if parent.is_some() && !coins.iter().any(from_parent) {
        return Err("The first transaction is not in the mempool (yet): its change cannot be spent.".into());
    }
    coins.sort_by_key(|c| (!from_parent(c), std::cmp::Reverse(c["sats"].as_u64().unwrap_or(0))));
    // reicht das bestaetigte Geld nicht, zaehlt danach auch das eigene Wechselgeld, das noch auf seinen Block wartet (D4)
    let sum = |l: &[Value]| l.iter().map(|c| c["sats"].as_u64().unwrap_or(0)).sum::<u64>();
    if sum(&coins) < need + fee {
        let p = crate::wallets::params(NET).ok_or("unknown chain")?;
        let mut more = crate::waiting::change(&|m, q| call(m, q), p, from, &[], &|_| {})?;
        more.retain(|c| !coins.iter().any(|k| k["txid"] == c["txid"] && k["vout"] == c["vout"]));
        more.sort_by_key(|c| std::cmp::Reverse(c["sats"].as_u64().unwrap_or(0)));
        coins.extend(more);
    }
    let (mut inputs, mut total) = (Vec::new(), 0u64);
    for c in &coins {
        inputs.push(json!({"txid": c["txid"], "vout": c["vout"], "script": mine, "amount": c["sats"]}));
        total += c["sats"].as_u64().unwrap_or(0);
        if total >= need + fee + dust || total == need + fee {
            break;
        }
    }
    if inputs.is_empty() || total < need + fee {
        let there = crate::wallets::coins_on(app, NET, from).unwrap_or_default();
        return Err(format!("Not enough KOT on {from}: {} needed (with fee), {} free.{}", crate::fmt_pep(need + fee), crate::fmt_pep(total), crate::waiting::note(&there, &coins, "KOT")));
    }
    let change = total - need - fee;
    if change >= dust {
        outputs.push(json!({"value": change, "script": mine}));
    }
    let fee = total - outputs.iter().map(|o| o["value"].as_u64().unwrap_or(0)).sum::<u64>();
    let tx = json!({"version": 1, "locktime": 0, "time": crate::now(), "inputs": inputs, "outputs": outputs, "fee": fee, "chain": NET, "kind": "legacy"});
    let id = crate::wallets::store_offer(app, NET, &tx, account);
    Ok(json!({"offer": id, "tx": tx, "from": from, "unit": h.unit, "min_rate": crate::wallets::min_rate(NET)}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_parent_must_be_a_full_txid() {
        let ok = |p: &str| p.len() == 64 && p.bytes().all(|c| c.is_ascii_hexdigit());
        assert!(ok(&"ab".repeat(32)) && !ok("ab") && !ok(&"zz".repeat(32)));
    }

    /// Ohne `from` zahlt Account 1; genannt werden kann nur eine Kotia-Adresse, die ein Schluessel oeffnet
    #[test]
    fn another_account_can_pay() {
        let (one, two) = (crate::home::address(&[1; 20]), crate::home::address(&[2; 20]));
        assert_eq!(payer(&one, &json!({})).unwrap(), one);
        assert_eq!(payer(&one, &json!({"from": two})).unwrap(), two);
        assert!(payer(&one, &json!({"from": crate::b58check(crate::home::home().p2sh, &[2; 20])})).is_err(), "P2SH");
        assert!(payer(&one, &json!({"from": crate::b58check(113, &[2; 20])})).is_err() && payer(&one, &json!({"from": ""})).is_err());
    }

    #[test]
    fn a_split_names_how_many_and_how_much() {
        assert_eq!(split_of(&json!({"n": 3, "value": 5_000})).unwrap(), (3, 5_000));
        assert!(split_of(&json!({"n": 0, "value": 5_000})).is_err() && split_of(&json!({"n": 101, "value": 5_000})).is_err());
        assert!(split_of(&json!({"n": 3, "value": 10})).is_err() && split_of(&json!({"n": 3})).is_err());
        let t = "ab".repeat(32);
        assert!(waiting(Some(&t), &|_, _| Ok(json!({"height": null}))) && !waiting(Some(&t), &|_, _| Ok(json!({"height": 5}))));
        let ask = |e: &'static str| gone(&json!([t]), &move |_, _| Err(e.into()));
        assert_eq!(ask("No such mempool transaction ab nor in that block").unwrap(), json!({"gone": [t]}));
        assert!(ask("the node does not answer").is_err() && gone(&json!(["x"]), &|_, _| Ok(json!({}))).is_err());
        assert_eq!(gone(&json!([t]), &|_, _| Ok(json!({"height": null}))).unwrap(), json!({"gone": []}));
        assert!(!waiting(Some(&t), &|_, _| Err("unknown".into())) && !waiting(None, &|_, _| Ok(json!({}))));
    }

    #[test]
    fn payloads_must_carry_the_marker() {
        assert!(payload_of("4d4203046d6f6f6e").is_ok());
        assert!(payload_of("4e4203").is_err());
        assert!(payload_of("zz").is_err());
        assert!(READ.iter().all(|m| m.starts_with("mb_")) && !READ.contains(&"mb_outputs"));
    }
}
