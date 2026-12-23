//! Fragen an die eigenen Knoten (chaind, arcnode) an ihrem Lese-Port auf 127.0.0.1: JSON-RPC in Paketen

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use arcade_arc::block::Block as ArcBlock;
use arcade_chain::{Block, Hash256, OutPoint};
use serde_json::{json, Value};

use crate::chains::{Chain, Kind};

/// Aufrufe je Paket (arcnode nimmt hoechstens 1000). Ganze Bloecke der ARCADE-Chain nur 100 auf einmal: mit Blobs sind
/// sie bis zu Megabytes gross
const CALLS: usize = 1_000;
const BIG: usize = 100;

pub struct Node {
    pub addr: String,
}

impl Node {
    /// Je Aufruf das Ergebnis oder der Fehlertext, in der Reihenfolge der Aufrufe
    fn ask(&self, method: &str, params: &[Value]) -> Result<Vec<Result<Value, String>>, String> {
        self.ask_by(CALLS, method, params)
    }

    fn ask_by(&self, calls: usize, method: &str, params: &[Value]) -> Result<Vec<Result<Value, String>>, String> {
        let mut out = Vec::with_capacity(params.len());
        for part in params.chunks(calls) {
            let body = Value::Array(part.iter().enumerate().map(|(i, p)| json!({"jsonrpc": "1.0", "id": i, "method": method, "params": p})).collect()).to_string();
            let a = self.post(&body)?;
            let list = a.as_array().filter(|l| l.len() == part.len()).ok_or_else(|| format!("{method}: no list of answers"))?;
            for (i, a) in list.iter().enumerate() {
                if a["id"].as_u64() != Some(i as u64) {
                    return Err(format!("{method}: answers out of order"));
                }
                out.push(if a["error"].is_null() { Ok(a["result"].clone()) } else { Err(a["error"]["message"].as_str().unwrap_or("error").to_string()) });
            }
        }
        Ok(out)
    }

    /// HTTP/1.0: so kommt die Antwort am Stueck (tiny_http stueckelt lange sonst)
    fn post(&self, body: &str) -> Result<Value, String> {
        let at = self.addr.parse().map_err(|_| format!("bad address {}", self.addr))?;
        let mut s = TcpStream::connect_timeout(&at, Duration::from_secs(3)).map_err(|_| "the node is off".to_string())?;
        s.set_read_timeout(Some(Duration::from_secs(60))).ok();
        write!(s, "POST / HTTP/1.0\r\nHost: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", self.addr, body.len()).map_err(|e| e.to_string())?;
        let mut r = Vec::new();
        s.read_to_end(&mut r).map_err(|e| e.to_string())?;
        let at = r.windows(4).position(|w| w == b"\r\n\r\n").ok_or("the node gave no answer")? + 4;
        serde_json::from_slice(&r[at..]).map_err(|_| "the node's answer is not JSON".to_string())
    }

    fn one(&self, method: &str, params: Value) -> Result<Value, String> {
        self.ask(method, &[params])?.remove(0).map_err(|e| format!("{method}: {e}"))
    }

    pub fn tip(&self) -> Result<u32, String> {
        self.one("getblockcount", json!([]))?.as_u64().map(|h| h as u32).ok_or_else(|| "getblockcount".into())
    }

    pub fn hashes(&self, from: u32, to: u32) -> Result<Vec<Hash256>, String> {
        let p: Vec<Value> = (from..=to).map(|h| json!([h])).collect();
        self.ask("getblockhash", &p)?.into_iter().map(|r| r.and_then(|v| Hash256::from_hex(v.as_str().unwrap_or("")).map_err(|e| e.to_string()))).collect()
    }

    pub fn blocks(&self, chain: &Chain, from: u32, to: u32) -> Result<Vec<Block>, String> {
        let mut out = Vec::new();
        let mut from = from;
        if let (Kind::Arc { zero, time, .. }, 0) = (&chain.kind, from) {
            out.push(arcade_arc::store::stored_block_0(*zero, *time));
            from = 1;
        }
        if from > to {
            return Ok(out);
        }
        let ids = self.hashes(from, to)?;
        let calls: Vec<Value> = ids.iter().map(|i| json!([i.to_hex(), false])).collect();
        let by = if matches!(chain.kind, Kind::Coin) { CALLS } else { BIG };
        for (id, r) in ids.iter().zip(self.ask_by(by, "getblock", &calls)?) {
            let raw = r.map_err(|e| format!("getblock {}: {e}", id.to_hex()))?;
            let raw = raw.as_str().and_then(|s| hex::decode(s).ok()).ok_or("getblock: no hex")?;
            let b = match &chain.kind {
                Kind::Coin => Block::parse_with(&raw, &chain.params.format).map_err(|e| format!("block {}: {e}", id.to_hex()))?,
                Kind::Arc { net, .. } => arcade_arc::store::stored_block(&ArcBlock::decode(&raw).map_err(|e| format!("block {}: {e}", id.to_hex()))?.with_blob_ids(net)),
            };
            if b.id != *id {
                return Err(format!("block {}: another block came", id.to_hex()));
            }
            out.push(b);
        }
        Ok(out)
    }

    /// Transaktionen (Bytes, Hoehe); None, wenn der Knoten sie nicht kennt. chaind antwortet {hex, height}, arcnode
    /// (ohne Zusatz) nur mit den Bytes.
    pub fn txs(&self, ids: &[Hash256]) -> Result<Vec<Option<(Vec<u8>, Option<u32>)>>, String> {
        let calls: Vec<Value> = ids.iter().map(|i| json!([i.to_hex()])).collect();
        self.ask("getrawtransaction", &calls)?.into_iter().map(|r| match r {
            Ok(v) => {
                let h = v["height"].as_u64().map(|h| h as u32);
                let raw = v.as_str().or(v["hex"].as_str()).and_then(|s| hex::decode(s).ok()).ok_or("getrawtransaction: no hex")?;
                Ok(Some((raw, h)))
            }
            Err(_) => Ok(None),
        }).collect()
    }

    /// Was im Mempool wartet
    pub fn waiting(&self) -> Result<Vec<Hash256>, String> {
        let v = self.one("getrawmempool", json!([]))?;
        Ok(v.as_array().ok_or("getrawmempool: no list")?.iter().filter_map(|i| Hash256::from_hex(i.as_str()?).ok()).collect())
    }

    /// Je Ausgabe: steht sie in einem Block und hat sie dort noch niemand ausgegeben?
    pub fn unspent(&self, outs: &[OutPoint]) -> Result<Vec<bool>, String> {
        let calls: Vec<Value> = outs.iter().map(|o| json!([o.txid.to_hex(), o.vout, false])).collect();
        self.ask("gettxout", &calls)?.into_iter().map(|r| r.map(|v| !v.is_null()).map_err(|e| format!("gettxout: {e}"))).collect()
    }

    /// Die Zeiten von Bloecken
    pub fn times(&self, ids: &[Hash256]) -> Result<Vec<u32>, String> {
        let calls: Vec<Value> = ids.iter().map(|i| json!([i.to_hex()])).collect();
        self.ask("getblockheader", &calls)?.into_iter().map(|r| r?["time"].as_u64().map(|t| t as u32).ok_or_else(|| "getblockheader: no time".into())).collect()
    }

    /// In welchem Block jede Transaktion steht; None: sie wartet oder ist dem Knoten unbekannt. arcnode nennt die Hoehe
    /// nur auf Wunsch
    pub fn heights(&self, chain: &Chain, ids: &[Hash256]) -> Result<Vec<Option<u32>>, String> {
        let more = matches!(chain.kind, Kind::Arc { .. });
        let calls: Vec<Value> = ids.iter().map(|i| if more { json!([i.to_hex(), true]) } else { json!([i.to_hex()]) }).collect();
        Ok(self.ask("getrawtransaction", &calls)?.into_iter().map(|r| r.ok().and_then(|v| v["height"].as_u64()).map(|h| h as u32)).collect())
    }
}
