//! Catch-up (a fresh sink attached to an already indexed chain), reset, and H5 (a replay gives the same hashes).
mod common;
use common::*;
use serde_json::{json, Value};

const T: &str = "text/plain";

/// A bit of everything: tokens, settlements, a fee spend, names, maps, a namespace
fn scenario(c: &Context) {
  c.inscribe(T, r#"{"p":"ltc-20","op":"deploy","tick":"CTCH","max":"1000","lim":"500","dec":"1"}"#, &S(1));
  c.inscribe(T, "first.ltc", &S(1));
  c.inscribe(T, "0.litemap", &S(1));
  c.mine();
  c.inscribe(T, r#"{"p":"ltc-20","op":"mint","tick":"ctch","amt":"500"}"#, &S(1));
  c.inscribe(T, r#"{p:'sns',op:'ns',ns:'demo'}"#, &S(2));
  c.mine();
  let t1 = c.inscribe(T, r#"{"p":"ltc-20","op":"transfer","tick":"ctch","amt":"100"}"#, &S(1));
  let t2 = c.inscribe(T, r#"{"p":"ltc-20","op":"transfer","tick":"ctch","amt":"50"}"#, &S(1));
  let n = c.inscribe(T, "moving.ltc", &S(1));
  c.mine();
  c.spend(&t1, 0, &[(SUBSIDY, S(5))]);
  c.spend(&t2, 0, &[]);
  let m = c.spend(&n, 0, &[(SUBSIDY, S(6))]);
  c.mine();
  c.spend(&m, 0, &[(SUBSIDY, vec![0x6a])]);
  c.mine();
}

fn hashes(c: &Context, sink: &chaind_protocols::sink::ProtocolsSink) -> Value {
  c.rpc_on(sink, "ordmeta_state_hashes", Value::Null).unwrap()
}

#[test]
fn a_late_sink_catches_up_to_the_same_state() {
  let c = Context::builder().late_sink().build();
  c.mine_n(8);
  scenario(&c);
  // more than one chunk of blocks
  c.mine_n(chaind_protocols::sink::CHUNK + 5);
  let late = c.late.clone().unwrap();
  assert_eq!(c.dump(&late), vec![], "dormant: nothing written");
  late.activate();
  c.wait_caught_up(&late);
  let a = c.dump(&c.proto);
  assert!(a.len() > 30);
  assert_eq!(a, c.dump(&late));
  // H5: the same hashes from both
  let h = hashes(&c, &c.proto);
  assert_eq!(h, hashes(&c, &late));
  // and it goes on block by block with the index
  c.inscribe(T, "later.ltc", &S(1));
  c.mine();
  c.wait_caught_up(&late);
  assert_eq!(c.dump(&c.proto), c.dump(&late));
  assert_eq!(c.rpc_on(&late, "ltcnames_get_info_of_sns", json!({"name": "later.ltc"})).unwrap()["sns_name"], "later.ltc");
}

#[test]
fn a_reset_replays_to_the_same_state() {
  let c = Context::funded(8);
  scenario(&c);
  let ord_tables = |c: &Context| {
    let (env, store) = c.ord.db().unwrap();
    let r = env.read_txn().unwrap();
    [b"S", b"I", b"U", b"P", b"V", b"!"].iter().flat_map(|p| store.prefix(&r, *p).unwrap()).collect::<Vec<_>>()
  };
  let ord_before = ord_tables(&c);
  let before = c.dump(&c.proto);
  let h = hashes(&c, &c.proto);
  c.proto.reset().unwrap();
  assert_eq!(c.dump(&c.proto), vec![]);
  // the index runs the catch-up (no new block needed)
  c.wait_caught_up(&c.proto);
  assert_eq!(c.dump(&c.proto), before);
  assert_eq!(hashes(&c, &c.proto), h);
  assert_eq!(ord_tables(&c), ord_before, "ord's tables untouched");
}

/// Way B (2026-12-15): a table from before the protocols kept their own occupancy (blocks done, no marker) is not
/// taken on; a fresh table gets the marker
#[test]
fn a_table_from_before_the_own_occupancy_is_refused() {
  let c = Context::funded(8);
  scenario(&c);
  let o = c.own("old");
  c.own_commit(&o, 1, c.height());
  // as a table written before 2026-12-15: blocks done, no marker
  {
    let mut w = o.env.write_txn().unwrap();
    let (_, db) = o.proto.db().unwrap();
    db.del(&mut w, b"occupancy-v1").unwrap();
    w.commit().unwrap();
  }
  let again = chaind_protocols::sink::ProtocolsSink::new(o.proto.config().clone(), o.ord.clone());
  let mut w = o.env.write_txn().unwrap();
  let e = chaind_core::sink::BlockSink::open(&again, &o.env, &mut w).unwrap_err();
  assert!(e.contains("from before the protocols kept their own occupancy"), "{e}");
}

/// 2026-12-15 (tBTC, start 0): chaind has no raw block 0, only the genesis header; a sink starting at 0 must not wait
/// for it. Its data is the same as a sink's starting at 1, and so is every block's event hash and count; it has one
/// empty block more (block 0) at the start of each plugin's cumulative hash, so the cumulative values differ
#[test]
fn a_sink_starting_at_block_0_does_not_need_the_genesis_block() {
  let c = Context::builder().late_start0().build();
  c.mine_n(8);
  scenario(&c);
  assert!(c.store.block(0).is_none(), "the test chain has no raw block 0, as chaind");
  let late = c.late.clone().unwrap();
  late.activate();
  c.wait_caught_up(&late);
  // a plugin's block hash: plugin byte, `h`, height; value: block hash (32), cumulative (32), count (4)
  let is_hash = |k: &[u8]| k.len() == 6 && k[1] == b'h';
  let height = |k: &[u8]| u32::from_be_bytes(k[2..6].try_into().unwrap());
  let (a, b) = (c.dump(&c.proto), c.dump(&late));
  let data = |d: &Vec<(Vec<u8>, Vec<u8>)>| d.iter().filter(|x| !is_hash(&x.0)).cloned().collect::<Vec<_>>();
  assert!(data(&a).len() > 30);
  assert_eq!(data(&a), data(&b));
  let blocks = |d: &Vec<(Vec<u8>, Vec<u8>)>, from: u32| {
    d.iter().filter(|x| is_hash(&x.0) && height(&x.0) >= from).map(|x| (x.0.clone(), x.1[..32].to_vec(), x.1[64..].to_vec())).collect::<Vec<_>>()
  };
  assert!(!blocks(&a, 1).is_empty());
  assert_eq!(blocks(&a, 1), blocks(&b, 1));
  // block 0: an empty block for each plugin
  let empty = blocks(&a, 1)[0].1.clone();
  let zero: Vec<_> = b.iter().filter(|x| is_hash(&x.0) && height(&x.0) == 0).collect();
  assert_eq!(zero.len(), 3);
  assert!(zero.iter().all(|x| x.1[..32] == empty[..] && x.1[64..] == [0, 0, 0, 0]));
}
