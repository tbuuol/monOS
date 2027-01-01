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
//! * Ein Vorhaben aus mehreren Befehlen: waiting.rs `Row` ("after", "parent", "loose"), alle mit einer Bestaetigung in einem Block.

use serde_json::{json, Value};

use crate::waiting::{Choice, Need, Picked, Row};
use crate::App;

/// Das Netz der Heimat (chaind kotia)
pub const NET: &str = "kot";

/// Die Lese-Methoden, die die Seite fragen darf (alle nur lesend; mb_outputs fragt nur die Box selbst)
pub const READ: &[&str] = &[
    "mb_status", "mb_tld", "mb_tlds", "mb_ip", "mb_owner", "mb_files", "mb_inscription", "mb_property", "mb_balances", "mb_messages", "mb_sent",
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
/// Befehl meint, steht in ihm selbst (Nutzer 2026-12-25): eine Transaktion an sich selbst, ausser den Zahlungen. Mit "after", "parent"
/// und "loose" ein Schritt eines Vorhabens (waiting.rs Row); {"later"}: er geht erst nach dem naechsten Block
pub fn offer(app: &App, account: &str, b: &Value) -> Result<Value, String> {
    crate::waiting::later(b, command(app, account, b))
}

fn command(app: &App, account: &str, b: &Value) -> Result<Value, String> {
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
            return Err(format!("A payment below the dust limit for {to} ({} KOT) cannot be sent.", crate::nice(dust)));
        }
        outputs.push(json!({"value": v, "script": s}));
    }
    // `parent`: eine eigene, noch unbestaetigte MoonBrix-Transaktion, deren Wechselgeld diese ausgibt -> sie steht im
    // Block zwingend danach (Name-Claim: IP claimen + benennen im selben Block, Nutzer 2026-12-19)
    let mut row = Row::of(app, account, NET, b)?;
    if let (true, Some(t)) = (row.is_empty(), b["parent"].as_str()) {
        row.waits_on(&|m, q| call(m, q), crate::wallets::params(NET).ok_or("unknown chain")?, &from, t)?;
    }
    let mut v = fund_after(app, account, &from, outputs, fee, &row)?;
    v["payload"] = json!(hex::encode(&payload));
    Ok(v)
}

/// Eine unsignierte Kotia-Transaktion mit diesen Ausgaben (in dieser Reihenfolge), Coins nur von der Kotia-Adresse
/// des Kontos (bestaetigt, groesste zuerst), genau `fee` Gebuehr, Wechselgeld zurueck; als Angebot gemerkt
/// (/api/chainsend sendet nur genau dieses)
pub fn fund(app: &App, account: &str, outputs: Vec<Value>, fee: u64) -> Result<Value, String> {
    fund_after(app, account, &payer(account, &Value::Null)?, outputs, fee, &Row::default())
}

/// Die Kotia-Coins einer Adresse, die ein Befehl ausgeben darf: bestaetigt, reif, nicht gesperrt
fn usable(app: &App, from: &str) -> Result<Vec<Value>, String> {
    let mut coins = crate::wallets::coins_on(app, NET, from)?;
    coins.retain(|c| c["confirmations"].as_u64().unwrap_or(0) > 0 && !crate::wallets::blocked(c));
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
    let coins = usable(app, &from)?;
    if coins.iter().filter(|c| c["sats"].as_u64().unwrap_or(0) >= value).count() as u64 >= n {
        return Ok(json!({"ready": true}));
    }
    if waiting(b["old"].as_str(), &|m, p| call(m, p)) {
        return Ok(json!({"wait": true}));
    }
    let mine = crate::home::script_of(&from).ok_or("this account has no Kotia address")?;
    fund_after(app, account, &from, vec![json!({"value": value, "script": mine}); n as usize], b["fee"].as_u64().unwrap_or(0), &Row::default())
}

/// So viele Bytes hat eine Kotia-Transaktion mit diesen Ausgaben hoechstens (Unterschrift 72, Schluessel 33)
fn raw_size(ins: usize, outputs: &[Value]) -> u64 {
    let len = |n: usize| crate::ord::varint(n as u64).len();
    let out = |o: &Value| { let n = o["script"].as_str().map_or(0, str::len) / 2; 8 + len(n) + n };
    // Version, Zeit und Sperrzeit; je Eingang 41 + 107
    (12 + len(ins) + 148 * ins + len(outputs.len()) + outputs.iter().map(out).sum::<usize>()) as u64
}

/// Die Coins einer Zahlung ueber `need` sat mit genau `fee` Gebuehr, der Reihe nach, bis es reicht (die ersten `fixed` immer); Wechselgeld
/// unter `dust` geht in die Gebuehr
fn pick(fixed: usize, coins: &[Value], need: u64, fee: u64, dust: u64) -> Option<Picked> {
    let (mut k, mut total) = (0, 0);
    for c in coins {
        (k, total) = (k + 1, total + c["amount"].as_u64().unwrap_or(0));
        if k >= fixed && (total >= need + fee + dust || total == need + fee) {
            break;
        }
    }
    let rest = total.checked_sub(need + fee).filter(|_| k > 0)?;
    let (fee, change) = if rest >= dust { (fee, rest) } else { (fee + rest, 0) };
    Some(Picked { inputs: coins[..k].to_vec(), fee, change })
}

/// Wie fund, bezahlt von `from`, als naechste Transaktion der Reihe `row`. Das Angebot gehoert der Anmeldung (`account`): nur sie
/// kann es senden
fn fund_after(app: &App, account: &str, from: &str, mut outputs: Vec<Value>, fee: u64, row: &Row) -> Result<Value, String> {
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
    let input = |c: &Value| json!({"txid": c["txid"], "vout": c["vout"], "script": mine, "amount": c["sats"]});
    let mut coins = usable(app, from)?;
    coins.sort_by_key(|c| std::cmp::Reverse(c["sats"].as_u64().unwrap_or(0)));
    let with_change = [outputs.clone(), vec![json!({"script": mine})]].concat();
    let size = |ins: usize| raw_size(ins, &with_change);
    let p = crate::wallets::params(NET).ok_or("unknown chain")?;
    // reicht das bestaetigte Geld nicht, zaehlt danach auch das eigene Wechselgeld, das noch auf seinen Block wartet (D4)
    let change = |room: crate::waiting::Room| Ok(crate::waiting::change(&|m, q| call(m, q), p, from, &[], &|_| {}, Some(room))?.iter().map(input).collect());
    let choice = row.choose(&mine, coins.iter().map(input).collect(), &Need { fixed: Vec::new(), n: 1, size: &size, pick: &|fixed, l| pick(fixed, l, need, fee, dust), change: &change })?;
    let (got, pile) = match choice {
        Choice::Go(got, pile) => (got, pile),
        Choice::Short(coins) => {
            let there = crate::wallets::coins_on(app, NET, from).unwrap_or_default();
            let free: u64 = coins.iter().map(|c| c["amount"].as_u64().unwrap_or(0)).sum();
            return Err(format!("Not enough KOT on {from}: {} needed (with fee), {} free.{}", crate::nice(need + fee), crate::nice(free), crate::waiting::note(&there, &coins, "KOT")));
        }
    };
    if got.change > 0 {
        outputs.push(json!({"value": got.change, "script": mine}));
    }
    let size = raw_size(got.inputs.len(), &outputs);
    let mut tx = json!({"version": 1, "locktime": 0, "time": crate::now(), "inputs": got.inputs, "outputs": outputs, "fee": got.fee, "chain": NET, "kind": "legacy"});
    crate::waiting::note_size(&mut tx, size, &pile);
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

    /// Die Coins eines Befehls: was feststeht, immer; dann nur so viele wie noetig; Wechselgeld unter der Staubgrenze wird Gebuehr
    #[test]
    fn a_command_takes_what_it_needs() {
        let c = |sats: u64| json!({"txid": "ab".repeat(32), "vout": 0, "amount": sats});
        let told = |fixed: usize, l: &[Value], need: u64, fee: u64| pick(fixed, l, need, fee, 600).map(|x| (x.inputs.len(), x.fee, x.change));
        assert_eq!(told(0, &[c(5_000), c(4_000)], 1_000, 200), Some((1, 200, 3_800)));
        assert_eq!(told(2, &[c(5_000), c(700), c(4_000)], 1_000, 200), Some((2, 200, 4_500)), "both have to go along");
        assert_eq!(told(0, &[c(1_300), c(4_000)], 1_000, 200), Some((2, 200, 4_100)), "no dust as long as there is another coin");
        assert_eq!(told(0, &[c(1_300)], 1_000, 200), Some((1, 300, 0)));
        assert_eq!(told(0, &[c(1_200), c(4_000)], 1_000, 200), Some((1, 200, 0)));
        assert_eq!((told(0, &[c(1_100)], 1_000, 200), told(0, &[], 0, 0)), (None, None));
        // Groesse mit einer Unterschrift von 72 Bytes: 4 + 4 + 1 + 148 + 1 + 19 + 34 + 4
        assert_eq!(raw_size(1, &[json!({"value": 0, "script": "6a084d42030474657374"}), json!({"value": 5, "script": "76a914".to_string() + &"07".repeat(20) + "88ac"})]), 215);
        assert_eq!(raw_size(2, &[json!({"value": 0, "script": "6a".repeat(300)})]), 12 + 1 + 296 + 1 + 8 + 3 + 300);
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
