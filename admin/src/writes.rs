//! Was Apps auf die Kette schreiben (Plan v1-apps-ledger Schritt 5): das Ledger-Programm prueft eine Bitte und nennt
//! Worte, Nutzlast und Ausgaben (arcledger write.rs), hier werden daraus die Ausgaben der Transaktion, wie arcade-v1 sie
//! baut (arcade-wallet tx.rs arcade_outputs): Class C ("arcd" + Nutzlast in einem OP_RETURN), wenn das hoechstens 80
//! Bytes sind, auf ARCADE 1028; sonst Class B. Bauen, zeigen, unterschreiben und senden: sendreq.rs, repoask.rs, claim.rs.

use serde_json::Value;

/// So viel fasst der OP_RETURN eines Eintrags samt "arcd" (v1 CLASS_C_MAX / ARCADE_CLASS_C_MAX)
fn class_c_max(net: &str) -> usize {
    if net == crate::arc::NET { 1028 } else { 80 }
}

/// Die Ausgaben eines geprueften Eintrags (ohne Wechselgeld): zuerst die Daten, dann was sonst noch jemand bekommt.
/// `key`: der oeffentliche Schluessel zu `from`, nur fuer Class B noetig.
pub fn outputs(net: &str, from: &str, key: Option<&[u8]>, plan: &Value) -> Result<Vec<(u64, String)>, String> {
    let payload = plan["payload"].as_str().and_then(|h| hex::decode(h).ok()).ok_or("the ledger gave no record")?;
    let mut outs = if crate::MARKER.len() + payload.len() <= class_c_max(net) {
        vec![(0, crate::op_return_script(&[crate::MARKER, &payload].concat()))]
    } else {
        let key = key.filter(|k| k.len() == 33 && crate::home::key_hash(from) == Some(crate::hash160(k))).ok_or("this record needs the wallet's public key: sign in again")?;
        crate::msgs::class_b_payload(from, key, &payload)?
    };
    let p = crate::wallets::params(net).ok_or("this chain is not here")?;
    for o in plan["outs"].as_array().into_iter().flatten() {
        let script = crate::wallets::script_to(p, o["address"].as_str().unwrap_or(""))?;
        let least = crate::wallets::dust_hex(net, &script);
        let value = if o["value"].is_null() { least } else { o["value"].as_u64().filter(|v| *v >= least).ok_or("an output under the smallest this chain carries")? };
        outs.push((value, script));
    }
    Ok(outs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_record_is_class_c_while_it_fits_and_class_b_after() {
        let key = k256::SecretKey::from_slice(&[7; 32]).unwrap().public_key();
        let key = k256::elliptic_curve::sec1::ToEncodedPoint::to_encoded_point(&key, true).as_bytes().to_vec();
        let to = crate::appchain::address("test", &[9; 20]);
        let plan = |n: usize| json!({"payload": "00".repeat(n), "outs": [{"address": to, "value": null}]});
        for (net, most) in [("test", 76), (crate::arc::NET, 1024)] {
            let from = crate::appchain::address(net, &crate::hash160(&key));
            let plan = |n: usize| { let mut p = plan(n); p["outs"][0]["address"] = json!(crate::appchain::address(net, &[9; 20])); p };
            let o = outputs(net, &from, None, &plan(most)).unwrap();
            assert_eq!((o.len(), o[0].0), (2, 0));
            assert!(o[0].1.contains(&hex::encode(crate::MARKER)));
            assert!(outputs(net, &from, None, &plan(most + 1)).is_err(), "Class B braucht den Schluessel");
            assert!(outputs(net, &from, Some(&[2; 33]), &plan(most + 1)).is_err(), "und zwar den der Adresse");
            let o = outputs(net, &from, Some(&key), &plan(most + 1)).unwrap();
            // Marker, je zwei Pakete zu 30 Bytes ein Multisig, dann der Empfaenger
            assert_eq!(o.len(), 1 + (most + 1).div_ceil(30).div_ceil(2) + 1);
            assert!(o[..o.len() - 1].iter().all(|x| x.0 == 1_000_000));
            // andere Arcades lesen dieselbe Nutzlast zurueck
            let scripts: Vec<(u64, Vec<u8>)> = o.iter().map(|x| (x.0, hex::decode(&x.1).unwrap())).collect();
            let read = crate::msgs::decode_class_b(&from, &scripts.iter().map(|x| (x.0, x.1.as_slice())).collect::<Vec<_>>()).unwrap();
            assert_eq!(&read[..most + 1], vec![0; most + 1].as_slice());
        }
    }

    #[test]
    fn a_take_pays_the_maker_and_nothing_too_small() {
        let (me, maker) = (crate::appchain::address("test", &[1; 20]), crate::appchain::address("test", &[9; 20]));
        let o = outputs("test", &me, None, &json!({"payload": "0000001d", "outs": [{"address": maker, "value": 5_000_000}]})).unwrap();
        assert_eq!(o[1], (5_000_000, crate::p2pkh_script(&[9; 20])));
        assert!(outputs("test", &me, None, &json!({"payload": "0000001d", "outs": [{"address": maker, "value": 5}]})).is_err());
        assert!(outputs("test", &me, None, &json!({"payload": "", "outs": [{"address": "x", "value": null}]})).is_err());
    }
}
