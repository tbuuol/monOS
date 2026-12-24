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
];

fn port() -> Result<&'static str, String> {
    crate::wallets::own_port(NET).ok_or_else(|| "The Kotia node does not run here.".to_string())
}

/// Eine mb_*-Methode von chaind kotia
pub fn call(method: &str, params: Value) -> Result<Value, String> {
    crate::wallets::share_rpc(port()?, method, params)
}

/// Die Ketten mit MoonBrix in dieser Reihenfolge (Apps: Kotia zuerst; Upload nur hierhin, Nutzer 2026-12-19 H1)
// "ltc" = Litecoin main (Nutzer 2026-12-20: MoonBrix-Index auf ltcmain, Aktivierung sendet er selbst)
pub const NETS: [&str; 4] = [NET, "ltctest", "btctest", "ltc"];

/// Eine mb_*-Methode von chaind auf `net` (eine der NETS, eigener Knoten)
pub fn call_on(net: &str, method: &str, params: Value) -> Result<Value, String> {
    if !NETS.contains(&net) {
        return Err(format!("MoonBrix does not run on {net} here"));
    }
    let port = crate::wallets::own_port(net).ok_or_else(|| format!("the {net} node does not run here"))?;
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
    let mut v = call_on(net, method, params)?;
    // mb_status: dazu die Spitze der Kette, damit die Seite sieht, ob MoonBrix schon bis oben gelesen hat (eine
    // Aktivierung zaehlt nur, wenn vorher keine andere stand - erst nach dem Aufholen sicher zu sagen)
    if method == "mb_status" && v.is_object() {
        if let Some(port) = crate::wallets::own_port(net) {
            v["tip"] = crate::wallets::share_rpc(port, "getblockcount", json!([])).unwrap_or(Value::Null);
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

/// Das Angebot fuer einen MoonBrix-Befehl: `b` = {"payload": hex, "target": Adresse?, "pay": [{"to", "value"}],
/// "fee": sat}. Absender ist immer die Kotia-Adresse des Kontos (P2PKH; P2PK zaehlt in MoonBrix nicht, Spec 2.3).
pub fn offer(app: &App, account: &str, b: &Value) -> Result<Value, String> {
    let from = crate::home::home_address(account).ok_or("this account has no Kotia address")?;
    let payload = payload_of(b["payload"].as_str().unwrap_or(""))?;
    let fee = b["fee"].as_u64().unwrap_or(0);
    // wohin die Nutzlast gehoert, nach den Bau-Werten von chaind kotia (chain.conf moonbrix_*)
    let placed = call("mb_outputs", json!([hex::encode(&payload)]))?;
    if placed["via"] != "opreturn" {
        return Err("This command needs Taproot, which Kotia does not have.".into());
    }
    let mut outputs: Vec<Value> = placed["scripts"].as_array().cloned().unwrap_or_default().into_iter().map(|s| json!({"value": 0, "script": s})).collect();
    if let Some(t) = b["target"].as_str().filter(|t| !t.trim().is_empty()) {
        let t = t.trim();
        if crate::home::same_key(t, &from) {
            return Err("The target is your own address.".into());
        }
        let s = crate::home::script_of(t).ok_or("The target is not a Kotia address.")?;
        outputs.push(json!({"value": crate::wallets::dust_hex(NET, &s), "script": s}));
    }
    for p in b["pay"].as_array().cloned().unwrap_or_default() {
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
    let mut v = fund_after(app, account, outputs, fee, parent)?;
    v["payload"] = json!(hex::encode(&payload));
    Ok(v)
}

/// Eine unsignierte Kotia-Transaktion mit diesen Ausgaben (in dieser Reihenfolge), Coins nur von der Kotia-Adresse
/// des Kontos (bestaetigt, groesste zuerst), genau `fee` Gebuehr, Wechselgeld zurueck; als Angebot gemerkt
/// (/api/chainsend sendet nur genau dieses)
pub fn fund(app: &App, account: &str, outputs: Vec<Value>, fee: u64) -> Result<Value, String> {
    fund_after(app, account, outputs, fee, None)
}

/// Wie fund; mit `parent` zuerst (und als einzige unbestaetigte) die Ausgaben dieser Transaktion an das Konto
pub fn fund_after(app: &App, account: &str, mut outputs: Vec<Value>, fee: u64, parent: Option<&str>) -> Result<Value, String> {
    let h = crate::home::home();
    let from = crate::home::home_address(account).ok_or("this account has no Kotia address")?;
    let mine = crate::home::script_of(&from).ok_or("this account has no Kotia address")?;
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
    let mut coins = crate::wallets::coins_on(app, NET, &from)?;
    let from_parent = |c: &Value| parent.is_some_and(|p| c["txid"].as_str().is_some_and(|t| t.eq_ignore_ascii_case(p)));
    coins.retain(|c| (c["confirmations"].as_u64().unwrap_or(0) > 0 || from_parent(c)) && !(c["coinbase"] == true && c["confirmations"].as_u64().unwrap_or(0) < 100)
        && !crate::wallets::blocked(c));
    if parent.is_some() && !coins.iter().any(from_parent) {
        return Err("The first transaction is not in the mempool (yet): its change cannot be spent.".into());
    }
    coins.sort_by_key(|c| (!from_parent(c), std::cmp::Reverse(c["sats"].as_u64().unwrap_or(0))));
    let (mut inputs, mut total) = (Vec::new(), 0u64);
    for c in &coins {
        inputs.push(json!({"txid": c["txid"], "vout": c["vout"], "script": mine, "amount": c["sats"]}));
        total += c["sats"].as_u64().unwrap_or(0);
        if total >= need + fee + dust || total == need + fee {
            break;
        }
    }
    if inputs.is_empty() || total < need + fee {
        return Err(format!("Not enough KOT on {from}: {} needed (with fee). Coins from staking (P2PK) do not count: send them to {from} first.",
            crate::fmt_pep(need + fee)));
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

    #[test]
    fn payloads_must_carry_the_marker() {
        assert!(payload_of("4d4203046d6f6f6e").is_ok());
        assert!(payload_of("4e4203").is_err());
        assert!(payload_of("zz").is_err());
        assert!(READ.iter().all(|m| m.starts_with("mb_")) && !READ.contains(&"mb_outputs"));
    }
}
