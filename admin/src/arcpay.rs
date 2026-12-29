//! Alle Schreibvorgaenge eines Kontos auf ARCADE, der Heimat (Plan arcade-heimat Schritt 2): Zahlungen an @name oder
//! Adresse, Uebertragungen von Inschriften, @name-Claims, Nachrichten, Schluessel-Ankuendigungen. Die Box baut die
//! UNSIGNIERTE Transaktion (Coins nur von der ARCADE-Adresse des Kontos), der Browser signiert (crypto.js signTx), die
//! Box prueft, dass genau das Angebot zurueckkommt, und reicht nur diese Transaktion beim eigenen Knoten ein
//! (arc.rs broadcast). Die Box hat keine Schluessel und behaelt keine Kopie einer Nachricht.
//!
//! Alles wie arcade-v1 (Stand 2026-11-30) auf ARCADE baut (arcade-wallet tx.rs plan_spend/plan_send/build_claim,
//! arcaded msgsvc.rs send_payloads_arc, walletsvc.rs, claims.rs fees_of): Gebuehr das Doppelte des Mindestsatzes je kB
//! ANTEILIG (fee_for_size: ARCADE zaehlt nicht je angefangenem kB), Groesse geschaetzt wie estimate_size
//! (10 + 148 je Eingabe + 9 + Skript je Ausgabe, Wechselgeld mit 25 Bytes mitgezaehlt), Mindestrest arcade_arc DUST.
//! Eine Nutzlast wie v1 arcade_outputs: Class C ("arcd" + AnyData + Nutzlast), wenn das hoechstens ARCADE_CLASS_C_MAX
//! = 1028 Bytes sind, sonst Class B (Marker + 1-aus-3-Multisig mit dem Schluessel des Kontos, je 0.01, bis 255*30).
//! Ein @name-Claim wie build_claim: hoechstens 80 Bytes, Wechselgeld immer (Eingaben - Gebuehr).
//! Damit zwei Sendungen kurz nacheinander nicht dieselben Coins nehmen: was diese Box gerade eingereicht hat, gilt
//! als verbraucht, und sein Wechselgeld als verfuegbar (unbestaetigt), bis die Teiler es nennen (MoonBrix S5: ARCADE
//! nur noch geliehen, kein eigener Ledger).

use std::sync::{Mutex, OnceLock};

use serde_json::{json, Value};

use crate::{now, App};

/// ein @name-Claim (v1 build_claim): hoechstens 80 Bytes OP_RETURN-Daten samt "arcd"
const CLAIM_MAX: usize = 80;
/// v1 auf ARCADE: 2 * MIN_FEE_PER_KB je kB anteilig, DUST
const FEE_PER_KB: u64 = 2 * arcade_arc::params::MIN_FEE_PER_KB;
const DUST: u64 = arcade_arc::params::DUST;
/// so lange gelten eingereichte Transaktionen als unterwegs (danach zaehlt nur, was die Teiler nennen)
const PENDING_FOR: u64 = 3 * 3600;

/// Eingereicht, von den Teilern noch nicht genannt: (wann, txid, @name eines Claims, Skript, verbrauchte Coins, Wechselgeld)
struct Sent {
    at: u64,
    /// Hoehe der Kette beim Einreichen: bei derselben Hoehe wartet sie sicher noch auf ihren Block
    height: Option<u32>,
    txid: String,
    claim: Option<String>,
    script: String,
    spent: Vec<(String, u32)>,
    change: Option<(String, u32, u64)>,
}

thread_local! {
    /// Was der Nutzer fuer diese Anfrage als Satz gewaehlt hat (je kB); ohne Wahl gilt der uebliche von v1 (FEE_PER_KB)
    static RATE: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

/// Der Satz dieser Anfrage je kB: was der Nutzer gewaehlt hat, sonst der uebliche
pub fn per_kb(usual: u64) -> u64 {
    RATE.get().unwrap_or(usual)
}

/// `f` mit dem Satz des Nutzers (`rate` in sat je Byte, null = der uebliche). Nutzer 2026-12-26: jede Netzgebuehr ist
/// einstellbar. Unter dem Mindestsatz der Kette `net` nimmt sie kein Knoten an.
pub fn at_rate<T>(net: &str, rate: &Value, f: impl FnOnce() -> Result<T, (u16, String)>) -> Result<T, (u16, String)> {
    struct Back;
    impl Drop for Back {
        fn drop(&mut self) {
            RATE.set(None);
        }
    }
    let least = crate::wallets::min_rate(net);
    if let Some(r) = rate.as_f64() {
        let per_kb = (r * 1000.0).ceil();
        if !(r >= least && per_kb <= 1e9) {
            return Err((400, format!("The fee must be at least {least} sat/vByte (otherwise the chain will not take it).")));
        }
        RATE.set(Some(per_kb as u64));
    }
    let _back = Back;
    f()
}

fn sent() -> &'static Mutex<Vec<Sent>> {
    static S: OnceLock<Mutex<Vec<Sent>>> = OnceLock::new();
    S.get_or_init(Default::default)
}

/// Die verfuegbaren Coins einer ARCADE-Adresse zum Ausgeben: (txid, vout, Wert) - wie v1 plan_spend nur bestaetigte
/// Coins und das eigene Wechselgeld, nicht fremde unbestaetigte Eingaenge. Die Coins nennt der eigene Knoten; was
/// diese Box gerade eingereicht hat, gilt als verbraucht, sein Wechselgeld als verfuegbar, bis die Teiler es selbst
/// nennen oder PENDING_FOR um ist.
/// Laeuft der Knoten hier, sieht er jede wartende Transaktion, auch die, die nicht hier entstand (Sendefeld, Tausch, dieselben
/// Woerter in einer anderen Arcade): auch ihr Wechselgeld zaehlt, und was er nicht mehr nennt, ist ausgegeben (D4)
fn coins(app: &App, account: &str, script_hex: &str) -> Result<Vec<(String, u32, u64)>, String> {
    let arc = address(account).ok_or("P2PKH addresses only")?;
    let own = crate::arc::own();
    let change = if own { crate::wallets::waiting_change(crate::arc::NET, &arc, &[], 0, &mut Default::default())? } else { Vec::new() };
    let there = crate::wallets::coins_on(app, crate::arc::NET, &arc)?;
    let mut s = sent().lock().unwrap();
    let t = now();
    s.retain(|x| x.at + PENDING_FOR > t);
    Ok(usable(&there, &change, &s, script_hex, own))
}

/// Was auf `arc` noch auf seinen Block wartet und nicht schon in `counted` steht, fuer eine Absage aus Geldmangel
pub fn waits(app: &App, arc: &str, counted: &[(String, u32, u64)]) -> String {
    let there = crate::wallets::coins_on(app, crate::arc::NET, arc).unwrap_or_default();
    crate::waiting::note(&there, &counted.iter().map(|c| json!({"txid": c.0, "vout": c.1})).collect::<Vec<_>>(), "tARC")
}

/// Dieses Konto auf ARCADE
fn address(account: &str) -> Option<String> {
    Some(crate::b58check(crate::home::arcade().pkh, &crate::home::key_hash(account)?))
}

/// `there`: was der Knoten nennt; `change`: davon eigenes Wechselgeld, das noch wartet; `own`: er laeuft hier
fn usable(there: &[Value], change: &[Value], s: &[Sent], script_hex: &str, own: bool) -> Vec<(String, u32, u64)> {
    let of = |c: &Value| Some((c["txid"].as_str()?.to_string(), c["vout"].as_u64()? as u32, c["sats"].as_u64()?));
    // im Block und frei (wie main.rs utxos)
    let settled = there.iter().filter(|c| c["confirmations"].as_u64() != Some(0) && !crate::wallets::blocked(c));
    let mut all: Vec<_> = settled.chain(change).filter_map(of).collect();
    merge_sent(&mut all, s, script_hex);
    if own {
        let known: std::collections::HashSet<_> = there.iter().filter_map(of).collect();
        all.retain(|c| known.contains(c));
    }
    all
}

/// Eigene Sendungen einrechnen: ihre Eingaben sind weg, ihr Wechselgeld da (wenn nicht schon weiter ausgegeben)
fn merge_sent(all: &mut Vec<(String, u32, u64)>, s: &[Sent], script_hex: &str) {
    for x in s.iter().filter(|x| x.script == script_hex) {
        all.retain(|c| !x.spent.iter().any(|(id, n)| *id == c.0 && *n == c.1));
    }
    for x in s.iter().filter(|x| x.script == script_hex) {
        if let Some(c) = x.change.as_ref() {
            let spent_later = s.iter().any(|y| y.spent.iter().any(|(id, n)| *id == c.0 && *n == c.1));
            if !spent_later && !all.iter().any(|a| a.0 == c.0 && a.1 == c.1) {
                all.push((c.0.clone(), c.1, c.2));
            }
        }
    }
}

/// Unsignierte Transaktion von der ARCADE-Adresse des Kontos mit diesen Ausgaben (Wert, Skript hex): eine Zahlung, eine
/// Uebertragung einer Inschrift (v1 walletsvc: Datenausgabe, dann DUST an den Empfaenger, Wechselgeld zuletzt).
pub fn fund_outputs(app: &App, account: &str, outs: Vec<(u64, String)>, label: &str) -> Result<Value, (u16, String)> {
    build(app, account, outs, label, None, 0, 0)
}



/// Ein Angebot fuer den Browser ablegen (nur dieses wird gesendet)
fn offer(app: &App, account: &str, label: &str, tx: Value) -> Value {
    let id = crate::wallets::keep_offer(app, label, &tx, account);
    json!({"offer": id, "tx": tx, "chain": crate::arc::NET})
}

/// Was ein Eintrag mit diesen Ausgaben kostet, der genau einen Coin ausgibt (samt Wechselgeld)
pub fn record_fee(outs: &[(u64, String)]) -> u64 {
    fee_for(1, &outs.iter().map(|o| o.1.len() / 2).chain(std::iter::once(25)).collect::<Vec<_>>())
}

/// Eine Transaktion, die Blobs auf die Kette bringt (v1 coinsend.rs publish_blobs): je Blob ein Eintrag in einem
/// OP_RETURN, `blob_fee` zur Gebuehr dazu. Ihr Wechselgeld reicht fuer den Eintrag danach (`keep`).
pub fn fund_blobs(app: &App, account: &str, scripts: Vec<String>, blob_fee: u64, keep: u64) -> Result<Value, (u16, String)> {
    build(app, account, scripts.into_iter().map(|s| (0, s)).collect(), "#Blobs by app", None, blob_fee, keep)
}

/// Der Eintrag danach: gibt genau das Wechselgeld `coin` der Blob-Transaktion aus
pub fn fund_after(app: &App, account: &str, coin: (&str, u32, u64), outs: &[(u64, String)]) -> Result<Value, (u16, String)> {
    let h = crate::home::key_hash(account).ok_or((400, "P2PKH addresses only".to_string()))?;
    let mine = crate::p2pkh_script(&h);
    let rest = coin.2.checked_sub(outs.iter().map(|o| o.0).sum::<u64>() + record_fee(outs)).ok_or((400, "the change does not cover the record".to_string()))?;
    let mut outputs: Vec<Value> = outs.iter().map(|(v, s)| json!({"value": v, "script": s})).collect();
    let change = (rest >= DUST).then(|| {
        outputs.push(json!({"value": rest, "script": mine}));
        outputs.len() - 1
    });
    let fee = coin.2 - outputs.iter().map(|o| o["value"].as_u64().unwrap_or(0)).sum::<u64>();
    let tx = json!({"version": 1, "locktime": 0, "inputs": [{"txid": coin.0, "vout": coin.1, "script": mine, "amount": coin.2}], "outputs": outputs, "fee": fee,
        "chain": crate::arc::NET, "from": crate::b58check(crate::home::arcade().pkh, &h), "claim": null, "change": change});
    Ok(offer(app, account, "#Record by app", tx))
}

/// Die Coins, die ein Konto auf ARCADE gerade ausgeben kann (fuer claim.rs)
pub fn spendable(app: &App, account: &str) -> Result<Vec<(String, u32, u64)>, String> {
    let h = crate::home::key_hash(account).ok_or("P2PKH addresses only")?;
    coins(app, account, &crate::p2pkh_script(&h))
}

/// OP_RETURN-Ausgabe (hex) mit "arcd" + `data`, hoechstens `max` Bytes Daten
fn data_output(data: &[u8], max: usize) -> Result<String, (u16, String)> {
    let d = [crate::MARKER, data].concat();
    if d.len() > max {
        return Err((400, format!("too long for one ARCADE transaction ({} bytes, at most {})", data.len(), max - crate::MARKER.len())));
    }
    let mut s = vec![0x6a];
    if d.len() < 0x4c {
        s.push(d.len() as u8);
    } else {
        s.extend([0x4c, d.len() as u8]);
    }
    s.extend(d);
    Ok(hex::encode(s))
}

/// Ein @name-Claim des Betreibers auf ARCADE (Nutzer 2026-12-19: der Admin bleibt auf ARCADE, sonst erkennen andere
/// Arcades uns nicht als @atlantis): `data` = AnyData-Kopf + "INSC" 01 03 + Name, ohne "arcd". Wie v1 build_claim.
pub fn fund_claim(app: &App, account: &str, data: &[u8], tag: &str) -> Result<Value, (u16, String)> {
    build(app, account, vec![(0, data_output(data, CLAIM_MAX)?)], tag, Some(tag), 0, 0)
}

/// Die eingereichten, noch nicht im Ledger stehenden Claims dieses Namens (txids), von dieser Box
pub fn pending_claims(tag: &str) -> Vec<String> {
    let t = now();
    sent().lock().unwrap().iter().filter(|x| x.at + PENDING_FOR > t && x.claim.as_deref() == Some(tag)).map(|x| x.txid.clone()).collect()
}

/// Wie viele Transaktionen dieser Adresse noch auf den naechsten Block warten (der Pool nimmt hoechstens 25 hintereinander)
pub fn waiting_of(address: &str, height: Option<u32>) -> usize {
    let Some(script) = crate::home::key_hash(address).map(|h| crate::p2pkh_script(&h)) else { return 0 };
    sent().lock().unwrap().iter().filter(|x| x.script == script && x.height.is_some() && x.height == height).count()
}

/// Der @name, den diese Adresse gerade nimmt (eingereicht, noch nicht im Ledger)
pub fn claim_of(address: &str) -> Option<String> {
    let script = crate::p2pkh_script(&crate::home::key_hash(address)?);
    let t = now();
    sent().lock().unwrap().iter().rev().find(|x| x.at + PENDING_FOR > t && x.script == script && x.claim.is_some()).and_then(|x| x.claim.clone())
}

/// v1 tx.rs estimate_size + fee_for_size (ARCADE: anteilig); `lens` = Skriptlaengen aller Ausgaben samt Wechselgeld
fn fee_for(n_in: usize, lens: &[usize]) -> u64 {
    let size = 10 + 148 * n_in + lens.iter().map(|l| 9 + l).sum::<usize>();
    (size as u64 * per_kb(FEE_PER_KB)).div_ceil(1000)
}


/// Coins nur von der ARCADE-Adresse des Kontos (groesste zuerst), bis Ausgaben + Gebuehr + Mindestrest gedeckt sind;
/// der Rest geht zurueck, wenn er nicht unter dem Mindestrest liegt (sonst wird er Gebuehr) - v1 plan_spend. Ein
/// Claim (v1 build_claim) braucht Gebuehr + Mindestrest und gibt den Rest immer zurueck. Welche Ausgabe das
/// Wechselgeld ist, steht im Angebot ("change"), damit send() es als verfuegbar merkt.
/// `extra`: Gebuehr fuer die Blobs, die mitreisen; `keep`: so viel Wechselgeld muss mindestens bleiben (fuer den Eintrag,
/// der es gleich weiter ausgibt).
fn build(app: &App, account: &str, outs: Vec<(u64, String)>, label: &str, claim: Option<&str>, extra: u64, keep: u64) -> Result<Value, (u16, String)> {
    let h = crate::home::key_hash(account).ok_or((400, "P2PKH addresses only".to_string()))?;
    let arc = crate::b58check(crate::home::arcade().pkh, &h);
    let mine = crate::p2pkh_script(&h);
    let need: u64 = outs.iter().map(|o| o.0).sum();
    let lens: Vec<usize> = outs.iter().map(|o| o.1.len() / 2).chain(std::iter::once(25)).collect();
    let mut list = coins(app, account, &mine).map_err(|e| (503, format!("tARC coins of {arc}: {e}")))?;
    list.sort_by_key(|c| std::cmp::Reverse(c.2));
    let (mut inputs, mut total) = (Vec::new(), 0u64);
    for c in &list {
        inputs.push(json!({"txid": c.0, "vout": c.1, "script": mine, "amount": c.2}));
        total += c.2;
        if total >= need + fee_for(inputs.len(), &lens) + extra + keep + DUST {
            break;
        }
    }
    let fee = fee_for(inputs.len().max(1), &lens) + extra;
    // v1: ein Claim braucht Gebuehr + Mindestrest, alles andere Ausgaben + Gebuehr
    let short = if claim.is_some() { total < fee + DUST } else { total < need + fee + keep };
    if inputs.is_empty() || short {
        let t = |v: u64| format!("{}.{:08}", v / crate::COIN, v % crate::COIN);
        return Err((400, format!("Not enough tARC on {arc}: about {} tARC needed, {} there.{}", t(need + fee + keep + DUST), t(total), waits(app, &arc, &list))));
    }
    let mut outputs: Vec<Value> = outs.iter().map(|(v, s)| json!({"value": v, "script": s})).collect();
    let rest = total - need - fee;
    let change = (claim.is_some() || rest >= DUST).then(|| {
        outputs.push(json!({"value": rest, "script": mine}));
        outputs.len() - 1
    });
    let fee = total - outputs.iter().map(|o| o["value"].as_u64().unwrap_or(0)).sum::<u64>();
    let tx = json!({"version": 1, "locktime": 0, "inputs": inputs, "outputs": outputs, "fee": fee, "chain": crate::arc::NET, "from": arc, "claim": claim, "change": change});
    Ok(offer(app, account, label, tx))
}

/// Ist das die signierte Fassung genau dieses Angebots?
pub fn checked(tx: &Value, hexs: &str) -> Result<arcade_chain::Tx, (u16, String)> {
    let raw = hex::decode(hexs.trim()).map_err(|_| (400, "transaction unreadable: not hex".to_string()))?;
    let t = arcade_chain::Tx::parse_with(&raw, &crate::arc::params().format).map_err(|_| (400, "transaction unreadable".to_string()))?;
    let got = (t.inputs.iter().map(|i| (i.prevout.txid.to_hex(), i.prevout.vout)).collect::<Vec<_>>(),
        t.outputs.iter().map(|o| (o.value, hex::encode(&o.script_pubkey))).collect::<Vec<_>>(), t.time);
    if t.raw.len() != raw.len() || t.version != 1 || t.lock_time != 0 || !crate::is_offered(tx, &got) {
        return Err((400, "That is not the offered transaction - nothing sent.".into()));
    }
    Ok(t)
}

/// Eine Transaktion gilt als eingereicht: ihre Coins sind weg, ihr Wechselgeld ist da. `held`: es gehoert einem
/// Eintrag, der noch wartet - bis release() nimmt es niemand sonst.
pub fn note(tx: &Value, txid: &str, held: bool) {
    let coins: Vec<(String, u32)> = tx["inputs"].as_array().into_iter().flatten()
        .filter_map(|i| Some((i["txid"].as_str()?.to_string(), i["vout"].as_u64()? as u32))).collect();
    // die Coins des Kontos: sein P2PKH-Skript; das Wechselgeld steht im Angebot
    let script = tx["inputs"].as_array().and_then(|i| i.last()).and_then(|i| i["script"].as_str()).unwrap_or("").to_string();
    let change = change_of(tx, txid);
    let height = crate::ledger::height(crate::arc::NET);
    let mut s = sent().lock().unwrap();
    if let (true, Some(c)) = (held, &change) {
        s.push(Sent { at: now(), height: None, txid: format!("held:{txid}"), claim: None, script: script.clone(), spent: vec![(c.0.clone(), c.1)], change: None });
    }
    s.push(Sent { at: now(), height, txid: txid.to_string(), claim: tx["claim"].as_str().map(str::to_string), script, spent: coins, change });
}

/// Das zurueckgehaltene Wechselgeld dieser Transaktion wieder freigeben
pub fn release(txid: &str) {
    let k = format!("held:{txid}");
    sent().lock().unwrap().retain(|x| x.txid != k);
}

/// Das Wechselgeld eines Angebots, sobald seine txid feststeht
pub fn change_of(tx: &Value, txid: &str) -> Option<(String, u32, u64)> {
    let n = tx["change"].as_u64()?;
    tx["outputs"][n as usize]["value"].as_u64().filter(|v| *v > 0).map(|v| (txid.to_string(), n as u32, v))
}

/// Ein Angebot auf ARCADE senden (aus send_offer): genau das Angebot, dann beim Knoten einreichen
pub fn send(tx: &Value, hexs: &str) -> Result<String, (u16, String)> {
    let t = checked(tx, hexs)?;
    crate::arc::broadcast(hexs.trim()).map_err(|e| (502, crate::wallets::refused("the ARCADE chain", e)))?;
    // die txid kommt aus den signierten Bytes
    let txid = t.txid.to_hex();
    note(tx, &txid, false);
    Ok(txid)
}



#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_user_may_choose_the_fee_for_one_request() {
        let usual = fee_for(1, &[25, 25]);
        // doppelter Satz = doppelte Gebuehr, danach gilt wieder der uebliche
        assert_eq!(at_rate(crate::arc::NET, &json!(400), || Ok(fee_for(1, &[25, 25]))).unwrap(), 2 * usual);
        assert_eq!(at_rate(crate::arc::NET, &json!(100), || Ok(fee_for(1, &[25, 25]))).unwrap(), usual / 2);
        assert_eq!(at_rate(crate::arc::NET, &Value::Null, || Ok(fee_for(1, &[25, 25]))).unwrap(), usual);
        assert_eq!(fee_for(1, &[25, 25]), usual);
        // auch nach einem Fehler; unter dem Mindestsatz wird gar nicht erst gebaut
        assert!(at_rate(crate::arc::NET, &json!(400), || Err::<(), _>((400, "nein".into()))).is_err());
        assert_eq!(fee_for(1, &[25, 25]), usual);
        for bad in [json!(99.9), json!(0), json!(-5), json!(1e12)] {
            assert!(at_rate(crate::arc::NET, &bad, || -> Result<(), (u16, String)> { panic!("gebaut") }).is_err(), "{bad}");
        }
    }

    /// v1 arcade_outputs: bis 1028 Bytes Class C, darueber Class B - Marker und Datenschluessel genau wie v1
    /// (arcl/extract.rs = v1 extract.rs class_b_marker/class_b_keys), je 0.01, eigener Schluessel zuerst
    #[test]
    fn fees_like_v1_on_arcade() {
        // v1 estimate_size(1, [25, 25]) = 10 + 148 + 34 + 34 = 226 Bytes, fee_for_size anteilig bei 0.002 je kB
        assert_eq!(fee_for(1, &[25, 25]), 226 * 200);
        assert_eq!(fee_for(2, &[40, 25]), (10 + 296 + 49 + 34) * 200);
        assert_eq!(FEE_PER_KB, 200_000);
        assert_eq!(DUST, 100_000);
        assert_eq!(crate::home::arcade().fee_per_kb, FEE_PER_KB);
        assert_eq!(crate::home::arcade().dust, DUST);
    }

    #[test]
    fn a_claim_is_one_op_return_with_arcd() {
        let out = data_output(b"xy", CLAIM_MAX).unwrap();
        assert_eq!(out, format!("6a06{}{}", hex::encode(crate::MARKER), hex::encode(b"xy")));
        assert!(data_output(&[0; 77], CLAIM_MAX).is_err());
    }

    #[test]
    fn sent_coins_are_taken_and_change_offered() {
        let s = "76a914".to_string() + &"07".repeat(20) + "88ac";
        let mk = |txid: &str, spent: (String, u32), change: (String, u32, u64)| Sent { at: now(), height: None, txid: txid.into(), claim: None, script: s.clone(), spent: vec![spent], change: Some(change) };
        let mut all = vec![("aa".repeat(32), 0, 9000)];
        let sent = vec![mk("t1", ("aa".repeat(32), 0), ("bb".repeat(32), 1, 5000))];
        merge_sent(&mut all, &sent, &s);
        assert_eq!(all, vec![("bb".repeat(32), 1, 5000)]);
        // das Wechselgeld weiter ausgegeben: nicht mehr da, das neue Wechselgeld schon
        let mut all = vec![("aa".repeat(32), 0, 9000)];
        let sent = vec![mk("t1", ("aa".repeat(32), 0), ("bb".repeat(32), 1, 5000)), mk("t2", ("bb".repeat(32), 1), ("cc".repeat(32), 1, 4000))];
        merge_sent(&mut all, &sent, &s);
        assert_eq!(all, vec![("cc".repeat(32), 1, 4000)]);
    }

    /// Erst eine Nachricht, dann eine Zahlung aus dem Sendefeld, dann wieder eine Nachricht: das Wechselgeld der ersten ist
    /// ausgegeben, das der Zahlung ist da (27.12.2026: "missing_coin")
    #[test]
    fn the_own_node_knows_what_is_left() {
        let s = "76a914".to_string() + &"0c".repeat(20) + "88ac";
        let (first, paid, gift) = ("e1".repeat(32), "e2".repeat(32), "e3".repeat(32));
        let c = |t: &str, n: u32, sats: u64, conf: u64| json!({"txid": t, "vout": n, "sats": sats, "confirmations": conf, "coinbase": false});
        let sent = [Sent { at: now(), height: None, txid: first.clone(), claim: None, script: s.clone(), spent: vec![("e0".repeat(32), 0)], change: Some((first.clone(), 1, 900)) }];
        let there = [c("e4", 0, 50, 7), c(&paid, 1, 800, 0), c(&gift, 0, 70, 0)];
        let change = [there[1].clone()];
        assert_eq!(usable(&there, &change, &sent, &s, true), [("e4".to_string(), 0, 50), (paid.clone(), 1, 800)]);
        // sieht der Knoten das Wechselgeld der Nachricht noch, bleibt es verfuegbar, auch wenn er es nicht als eigenes erkennt
        let there = [c(&first, 1, 900, 0)];
        assert_eq!(usable(&there, &[], &sent, &s, true), [(first.clone(), 1, 900)]);
        // geliehen: dort weiss es nur diese Box
        assert_eq!(usable(&[], &[], &sent, &s, false), [(first, 1, 900)]);
    }

    #[test]
    fn change_that_waits_for_its_record_is_not_offered() {
        let me = "76a914".to_string() + &"0b".repeat(20) + "88ac";
        let tx = json!({"inputs": [{"txid": "d1".repeat(32), "vout": 0, "script": me, "amount": 900}], "outputs": [{"value": 0, "script": "6a00"}, {"value": 700, "script": me}], "change": 1});
        let id = "d2".repeat(32);
        let see = || { let mut all = vec![("d1".repeat(32), 0, 900u64)]; merge_sent(&mut all, &sent().lock().unwrap(), &me); all };
        note(&tx, &id, true);
        assert!(see().is_empty(), "der Coin ist weg, sein Wechselgeld gehoert dem wartenden Eintrag");
        release(&id);
        assert_eq!(see(), vec![(id.clone(), 1, 700)]);
        assert_eq!(change_of(&tx, &id), Some((id, 1, 700)));
    }

    #[test]
    fn a_record_after_blobs_spends_only_their_change() {
        // ein Eintrag mit 60 Bytes Daten, ein Coin, Wechselgeld
        let outs = vec![(0u64, "00".repeat(62))];
        assert_eq!(record_fee(&outs), (10 + 148 + 71 + 34) * 200);
    }
}
