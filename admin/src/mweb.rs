//! MWEB on tLTC (user 2026-12-21, plan /state/log/mweb-plan-2026-12-21.md): the box hands out its whole MWEB index
//! (chaind mweb_status / mweb_data) the same to everyone; the page scans it itself with the scan key, which never
//! leaves the browser. Nothing here knows or keeps which wallet asks.

use serde_json::{json, Value};

/// Chains whose chaind keeps the MWEB index (chain.conf mweb=on); testnet first
pub const NETS: &[&str] = &["ltctest"];

pub fn api(query: &str) -> Result<Value, String> {
    let q = |k: &str| query.split('&').find_map(|x| x.strip_prefix(k)).unwrap_or_default().to_string();
    let chain = q("chain=");
    if !NETS.contains(&chain.as_str()) {
        return Err("no MWEB on this chain here".into());
    }
    let port = crate::wallets::own_port(&chain).ok_or("this chain is not an own node here")?;
    match q("op=").as_str() {
        "status" => crate::wallets::share_rpc(port, "mweb_status", json!([])),
        "data" => {
            let from = q("from=").parse::<u64>().unwrap_or(0);
            let after = q("after=");
            if !after.chars().all(|c| c.is_ascii_hexdigit()) || after.len() > 18 {
                return Err("after: the next value of the last page".into());
            }
            crate::wallets::share_rpc(port, "mweb_data", json!([from, after]))
        }
        _ => Err("op: status or data".into()),
    }
}
