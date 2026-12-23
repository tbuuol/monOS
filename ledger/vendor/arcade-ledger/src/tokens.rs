//! monOS stand-in, not arcade-v1's file: there this reads DRC-20-style tokens from the ordinals index. No chain here
//! does (`OrdIndexer::new` is only given "names"), so the rider the index can be given is one that keeps nothing.

use arcade_chaindb::undo::Logged;
use arcade_store::{Result, TableDef};

use crate::ord::{Born, OrdHook};

pub struct TokensHook {
    pub groups: Option<Vec<u8>>,
}

impl OrdHook for TokensHook {
    fn name(&self) -> &'static str {
        "tokens"
    }
    fn tables(&self) -> Vec<TableDef> {
        Vec::new()
    }
    fn born(&self, _l: &Logged, _c: u16, _b: &Born) -> Result<()> {
        Ok(())
    }
}
