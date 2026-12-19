//! Read check of a RocksDB database (2026-12-15, user "Ja, prüfen": ltcmain protocols stuck at Corruption).
//! Opens read only (also while chaind has it open), reads every table forwards with checksum checks, on a
//! Corruption also backwards up to it, and names the SST files whose key range holds the broken part.
//! NOT for the repo: removed again after the check.
//!
//! rockscheck <db-dir> [table ...]

use rocksdb::{ColumnFamilyDescriptor, DBWithThreadMode, MultiThreaded, Options, ReadOptions};
use std::time::Instant;

type Db = DBWithThreadMode<MultiThreaded>;

fn hex(k: &[u8]) -> String {
    let n = k.len().min(48);
    let mut s: String = k[..n].iter().map(|b| format!("{b:02x}")).collect();
    if k.len() > n {
        s.push_str(&format!("..(+{})", k.len() - n));
    }
    s
}

fn ro() -> ReadOptions {
    let mut r = ReadOptions::default();
    r.set_verify_checksums(true);
    r.fill_cache(false);
    r.set_readahead_size(2 << 20);
    r
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let dir = std::path::Path::new(args.get(1).expect("rockscheck <db-dir> [table ...]"));
    let only: Vec<&String> = args[2..].iter().collect();
    let mut o = Options::default();
    o.set_paranoid_checks(true);
    o.set_max_open_files(-1);
    // its own info log elsewhere: never touch the LOG of the chaind that has the database open
    o.set_db_log_dir(std::env::var("ROCKSCHECK_LOG").unwrap_or_else(|_| "/tmp".into()));
    let have = Db::list_cf(&o, dir).expect("list tables");
    let db = Db::open_cf_descriptors_read_only(&o, dir, have.iter().map(|n| ColumnFamilyDescriptor::new(n, Options::default())), false)
        .expect("open read only");
    let files = db.live_files().expect("live files");
    println!("{}: {} tables, {} SST files", dir.display(), have.len(), files.len());
    let mut bad_tables = 0;
    for name in &have {
        if !only.is_empty() && !only.iter().any(|t| *t == name) {
            continue;
        }
        let cf = db.cf_handle(name).expect("table");
        let mine: Vec<_> = files.iter().filter(|f| &f.column_family_name == name).collect();
        let bytes: usize = mine.iter().map(|f| f.size).sum();
        let t = Instant::now();
        // forwards
        let mut it = db.raw_iterator_cf_opt(&cf, ro());
        it.seek_to_first();
        let (mut n, mut last) = (0u64, Vec::new());
        while it.valid() {
            n += 1;
            last.clear();
            last.extend_from_slice(it.key().unwrap());
            let _ = it.value();
            it.next();
        }
        match it.status() {
            Ok(()) => println!(
                "OK   {name}: {n} keys, {} files, {} MB, {:.1} s",
                mine.len(),
                bytes >> 20,
                t.elapsed().as_secs_f64()
            ),
            Err(e) => {
                bad_tables += 1;
                println!("BAD  {name}: after {n} good keys: {e}");
                println!("     last good key forwards: {}", hex(&last));
                // backwards from the end to the broken part
                let mut b = db.raw_iterator_cf_opt(&cf, ro());
                b.seek_to_last();
                let (mut m, mut first) = (0u64, Vec::new());
                while b.valid() {
                    m += 1;
                    first.clear();
                    first.extend_from_slice(b.key().unwrap());
                    let _ = b.value();
                    b.prev();
                }
                match b.status() {
                    Ok(()) => println!("     backwards: all {m} keys readable (the forward error did not repeat)"),
                    Err(e) => {
                        println!("     backwards: {m} good keys, then: {e}");
                        println!("     last good key backwards: {}", hex(&first));
                    }
                }
                let (lo, hi) = (last.clone(), if b.status().is_err() { first.clone() } else { Vec::new() });
                println!("     files whose key range touches the broken part ({} .. {}):", hex(&lo), if hi.is_empty() { "end".into() } else { hex(&hi) });
                for f in &mine {
                    let (s, e) = (f.start_key.clone().unwrap_or_default(), f.end_key.clone().unwrap_or_default());
                    let touches = e >= lo && (hi.is_empty() || s <= hi);
                    if touches {
                        println!("       L{} {} {} MB {} entries  {} .. {}", f.level, f.name, f.size >> 20, f.num_entries, hex(&s), hex(&e));
                    }
                }
            }
        }
    }
    println!("done: {bad_tables} table(s) with errors");
}
