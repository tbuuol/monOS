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
  assert!(a.len() > 12, "{}", a.len());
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

/// A table with the history (from before 2026-12-24) is neither taken on nor silently built anew (days on Litecoin)
#[test]
fn a_table_with_the_history_is_refused() {
  use chaind_core::sink::BlockSink;
  let c = Context::funded(8);
  let o = c.own("old");
  let dir = std::env::temp_dir().join(format!("chaind-protocols-refused-{}", std::process::id()));
  let env = chaind_core::kv::Env::open(&dir).unwrap();
  let again = || chaind_protocols::sink::ProtocolsSink::new(o.proto.config().clone(), o.ord.clone()).with_table("protocols-x");
  let mut w = env.write_txn().unwrap();
  let old = chaind_protocols::store::Db::open(&env, &mut w, "protocols-x").unwrap();
  // an old table without a block done: nothing in it, the new one starts
  again().open(&env, &mut w).unwrap();
  w.commit().unwrap();
  let mut w = env.write_txn().unwrap();
  let new = chaind_protocols::store::Db::open(&env, &mut w, "protocols-x-lean").unwrap();
  assert!(new.has(&w, b"lean-v1").unwrap());
  old.put(&mut w, b"done", &[0, 0, 0, 9]).unwrap();
  let e = again().open(&env, &mut w).unwrap_err();
  assert!(e.contains("convert it"), "{e}");
  // converted: it goes on
  new.put(&mut w, b"done", &[0, 0, 0, 9]).unwrap();
  again().open(&env, &mut w).unwrap();
  drop(w);
  drop(env);
  let _ = std::fs::remove_dir_all(&dir);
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
  // the last block's hash record of a plugin: height (4), block hash (32), cumulative (32), count (4)
  let is_hash = |k: &[u8]| k.len() == 2 && k[1] == b'h';
  let (a, b) = (c.dump(&c.proto), c.dump(&late));
  let data = |d: &Vec<(Vec<u8>, Vec<u8>)>| d.iter().filter(|x| !is_hash(&x.0)).cloned().collect::<Vec<_>>();
  assert!(data(&a).len() > 12);
  assert_eq!(data(&a), data(&b));
  let last = |d: &Vec<(Vec<u8>, Vec<u8>)>| d.iter().filter(|x| is_hash(&x.0)).map(|x| (x.0.clone(), x.1[..36].to_vec(), x.1[68..].to_vec())).collect::<Vec<_>>();
  assert_eq!(last(&a).len(), 3);
  assert_eq!(last(&a), last(&b));
}

/// User 2026-12-24: the table does not grow with moves, only with new registrations and valid token inscriptions
#[test]
fn moving_things_around_adds_nothing() {
  let c = Context::funded(30);
  scenario(&c);
  let n = c.inscribe(T, "wander.ltc", &S(1));
  let m = c.inscribe(T, "1.litemap", &S(1));
  let x = c.inscribe(T, "nothing", &S(1));
  c.mine();
  let before = c.dump(&c.proto);
  let (mut n, mut m, mut x) = (n, m, x);
  for i in 0..5 {
    n = c.spend(&n, 0, &[(SUBSIDY, S(20 + i))]);
    m = c.spend(&m, 0, &[(SUBSIDY, S(20 + i))]);
    x = c.spend(&x, 0, &[(SUBSIDY, S(20 + i))]);
    c.mine();
  }
  let after = c.dump(&c.proto);
  let keys = |d: &Vec<(Vec<u8>, Vec<u8>)>| d.iter().map(|x| x.0.clone()).collect::<Vec<_>>();
  assert_eq!(keys(&before), keys(&after));
  assert!(!keys(&after).iter().any(|k| k[0] == b'O'), "no open transfer, nothing followed");
  // and the owner is the one of now
  assert_eq!(c.ok("ltcnames_claim", json!({"key": "wander.ltc"}))["data"]["inscription"]["owner"]["script"], hex(&S(24)));
  assert_eq!(c.ok("litemaps_claim", json!({"key": "1"}))["data"]["inscription"]["owner"]["script"], hex(&S(24)));
}
