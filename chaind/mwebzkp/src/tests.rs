use super::*;

fn load(n: &str) -> Vec<u8> {
    hex::decode(std::fs::read_to_string(format!("{}/testdata/{n}", env!("CARGO_MANIFEST_DIR"))).unwrap().trim()).unwrap()
}

/// Echte tLTC-Erweiterungsbloecke (vom Netz angenommen): Aufbau, alle Signaturen und Range-Proofs bestehen
#[test]
fn real_blocks_pass_body_checks() {
    for (n, i, o) in [("ltctest-ext-5016132.hex", 1, 2), ("ltctest-ext-5016133.hex", 3, 2), ("ltctest-ext-2215584.hex", 0, 2)] {
        let t = parse(&load(n)).unwrap();
        assert_eq!((t.inputs.len(), t.outputs.len()), (i, o), "{n}");
        t.check_body().unwrap_or_else(|e| panic!("{n}: {e}"));
        for k in &t.kernels {
            assert_eq!(MwTx::kernel_bytes(k).len() > 0, true);
            assert_eq!(h(&[&MwTx::kernel_bytes(k)]), k.id, "{n}: kernel re-serialized");
        }
    }
}

/// Mit mwebtx.js (Browser) gebaute Transaktionen: ganz gueltig und Standard, richtige Gebuehr
#[test]
fn browser_built_transactions_are_valid() {
    let t = parse(&load("js-mweb-to-mweb.hex")).unwrap();
    t.validate().unwrap();
    t.standard().unwrap();
    assert_eq!(t.weight(), 39);
    assert_eq!(t.fee(), Some(3_900));
    assert!(t.fee().unwrap() >= admission_fee(t.weight()));

    let p = parse(&load("js-pegout.hex")).unwrap();
    p.validate().unwrap();
    p.standard().unwrap();
    assert_eq!(p.pegouts(), vec![(50_000_000, hex::decode(format!("0014{}", "11".repeat(20))).unwrap())]);
    assert_eq!(p.weight(), 22);

    let g = parse(&load("js-pegin.hex")).unwrap();
    g.validate().unwrap();
    let kid: Id = load("js-pegin.kernel").try_into().unwrap();
    assert_eq!(g.pegins(), vec![(kid, 20_000_000)]);
    let mut s = vec![0x59, 0x20];
    s.extend_from_slice(&kid);
    assert_eq!(pegin_kernel(&s), Some(kid));
}

/// Jede Veraenderung faellt auf
#[test]
fn tampering_is_refused() {
    let raw = load("js-mweb-to-mweb.hex");
    let t = parse(&raw).unwrap();
    // eine Signatur
    let mut a = t.clone();
    a.kernels[0].sig[5] ^= 1;
    assert!(a.validate().is_err());
    // Gebuehr erhoeht (Signatur passt nicht mehr, Summe auch nicht)
    let mut b = t.clone();
    b.kernels[0].fee += 1;
    b.kernels[0].sigmsg = h(&[&[b.kernels[0].features], &b.kernels[0].excess, &{
        let mut o = Vec::new();
        put_varint(&mut o, b.kernels[0].fee);
        o.extend_from_slice(b.kernels[0].stealth.as_ref().unwrap());
        o
    }]);
    assert!(b.validate().is_err());
    // Offset
    let mut c = t.clone();
    c.kernel_offset[31] ^= 1;
    assert_eq!(c.check_sums().unwrap_err(), "kernel sums");
    let mut d = t.clone();
    d.stealth_offset[31] ^= 1;
    assert_eq!(d.check_sums().unwrap_err(), "stealth sums");
    // Range-Proof
    let mut e = t.clone();
    e.outputs[0].proof[100] ^= 1;
    assert!(e.check_body().is_err());
    // Reihenfolge
    let mut f = t.clone();
    f.outputs.swap(0, 1);
    assert_eq!(f.check_body().unwrap_err(), "not sorted");
    // Rest nach dem Ende
    let mut g = raw.clone();
    g.push(0);
    assert!(parse(&g).is_err());
}

#[test]
fn split_mweb_only_and_pegin() {
    let mw = load("js-mweb-to-mweb.hex");
    // reine MWEB-Transaktion: 02000000 00 08 00 00 01 <mw> 00000000
    let mut raw = vec![2, 0, 0, 0, 0, 8, 0, 0, 1];
    raw.extend_from_slice(&mw);
    raw.extend_from_slice(&[0; 4]);
    let s = split(&raw).unwrap().unwrap();
    assert!(s.only);
    assert_eq!(s.mweb, mw);
    assert_eq!(s.canonical, vec![2, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    // Peg-in mit SegWit-Eingang: Flag 09 -> 01, MWEB-Teil weg
    let pg = load("js-pegin.hex");
    let kid = load("js-pegin.kernel");
    let mut c = vec![2, 0, 0, 0, 0, 1, 1];
    c.extend_from_slice(&[0xaa; 36]);
    c.extend_from_slice(&[0, 0xff, 0xff, 0xff, 0xff, 1]);
    c.extend_from_slice(&20_000_000u64.to_le_bytes());
    c.extend_from_slice(&[34, 0x59, 0x20]);
    c.extend_from_slice(&kid);
    c.extend_from_slice(&[2, 1, 0xaa, 1, 0xbb]);
    let mut full = c.clone();
    full[5] = 9;
    full.push(1);
    full.extend_from_slice(&pg);
    full.extend_from_slice(&[0; 4]);
    c.extend_from_slice(&[0; 4]);
    let s = split(&full).unwrap().unwrap();
    assert!(!s.only);
    assert_eq!(s.canonical, c);
    assert_eq!(s.mweb, pg);
    // HogEx (00) und ohne MWEB: nichts
    let mut hog = c.clone();
    hog[5] = 9;
    let n = hog.len();
    hog.insert(n - 4, 0);
    assert_eq!(split(&hog).unwrap(), None);
    assert_eq!(split(&c).unwrap(), None);
    let t = parse(&pg).unwrap();
    assert_eq!(extra_weight(&t, false), 164);
    let p = parse(&load("js-pegout.hex")).unwrap();
    assert_eq!(extra_weight(&p, true), 4 * 31);
}
