//! @names, wie eine App sie auf ihrer Kette sieht (Nutzer 2026-12-22: "tPEP und tARC apps sehen die @names"): zuerst die
//! der eigenen Kette (arcade-v1 walletsvc.rs tag_of, tag_address), dann die der ARCADE-Chain desselben Schluessels - ein
//! Schluessel ist auf beiden dieselbe Person (hometag.rs). Ein ARCADE-Name, den auf der eigenen Kette ein anderer haelt,
//! wird nicht gezeigt: dort meint er den anderen.

use std::sync::Arc;

use arcade_chain::params::ChainParams;
use arcade_ledger::address::{base58check, decode_base58check};
use arcade_ledger::index;

use crate::chains::Kind;
use crate::sync::Led;

/// Eine Frage: die Kette, auf der sie gestellt ist, und alle, deren Ledger hier liegt
#[derive(Clone, Copy)]
pub struct Ask<'a> {
    pub l: &'a Led,
    pub all: &'a [Arc<Led>],
}

/// Dieselbe Adresse (P2PKH oder P2SH) auf einer anderen Kette
pub fn moved(a: &str, from: &ChainParams, to: &ChainParams) -> Option<String> {
    let (v, h) = decode_base58check(a).filter(|(_, h)| h.len() == 20)?;
    if v == from.p2pkh_version {
        Some(base58check(to.p2pkh_version, &h))
    } else if v == from.p2sh_version {
        Some(base58check(to.p2sh_version, &h))
    } else {
        None
    }
}

pub fn norm(t: &str) -> String {
    t.trim().trim_start_matches('@').to_lowercase()
}

impl<'a> Ask<'a> {
    /// Der Ledger der ARCADE-Chain, wenn die Frage auf einer anderen gestellt ist
    pub fn arcade(&self) -> Option<&'a Led> {
        self.all.iter().find(|l| matches!(l.chain.kind, Kind::Arc { .. }) && l.c() != self.l.c()).map(|l| l.as_ref())
    }

    /// Die Heimat-Kette des Ledgers (Pepecoin testnet): dort steht der Markt
    pub fn home(&self) -> &'a Led {
        self.all.iter().find(|l| matches!(l.chain.kind, Kind::Coin)).map_or(self.l, |l| l.as_ref())
    }

    pub fn tag_of(&self, a: &str) -> Option<String> {
        let (l, p) = (self.l, self.l.chain.params);
        if let Some(t) = index::tag_of(&l.db, l.c(), a).ok().flatten() {
            return Some(t);
        }
        // eine Adresse in der Form der Heimat-Kette: so stehen im Startbestand von ARCADEtest die Herausgeber der Tokens
        // (wie arcade-v1 hometag.rs of_address_on)
        if let Some(t) = moved(a, self.home().chain.params, p).and_then(|x| index::tag_of(&l.db, l.c(), &x).ok().flatten()) {
            return Some(t);
        }
        let arc = self.arcade()?;
        let t = index::tag_of(&arc.db, arc.c(), &moved(a, p, arc.chain.params)?).ok().flatten()?;
        index::tag_row(&l.db, l.c(), &t).ok()?.is_none().then_some(t)
    }

    /// Wer den Namen haelt: (Adresse auf der Kette der Frage, Hoehe des Claims, die Kette, auf der er steht)
    pub fn holder(&self, tag: &str) -> Option<(String, u32, &'a Led)> {
        let t = norm(tag);
        if let Some(r) = index::tag_row(&self.l.db, self.l.c(), &t).ok().flatten() {
            return Some((r.address, r.block_height, self.l));
        }
        let arc = self.arcade()?;
        let r = index::tag_row(&arc.db, arc.c(), &t).ok().flatten()?;
        Some((moved(&r.address, arc.chain.params, self.l.chain.params)?, r.block_height, arc))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_key_on_both_chains() {
        let (t, a) = (crate::chains::tpep().params, crate::chains::tarc().unwrap().params);
        for v in [|p: &ChainParams| p.p2pkh_version, |p: &ChainParams| p.p2sh_version] {
            let x = base58check(v(t), &[7; 20]);
            let y = moved(&x, t, a).unwrap();
            assert_eq!(y, base58check(v(a), &[7; 20]));
            assert_eq!(moved(&y, a, t).unwrap(), x);
        }
        assert_eq!(moved("1BoatSLRHtKNngkdXEeobR76b53LETtpyT", t, a), None, "another chain's address");
        assert_eq!(moved("kaputt", t, a), None);
        assert_eq!(norm(" @Alice "), "alice");
    }
}
