//! monOS stand-in, not arcade-v1's file: there this keeps lists of inscriptions by content type for its Explorer, built
//! only on demand. Here they are never built, which arcade-v1 knows as "not built on this chain": `trim` says so and
//! nothing else is ever called.

use arcade_chaindb::undo::Logged;
use arcade_store::Result;

pub const TYPES: &str = "ord.v1.types";

pub struct Meta(());

pub(crate) fn trim(_l: &Logged, _c: u16, _next: u64) -> Result<Option<Meta>> {
    Ok(None)
}

pub(crate) fn add(_l: &Logged, _c: u16, _m: &mut Meta, _number: u64, _ct: &str) -> Result<()> {
    Ok(())
}

pub(crate) fn save(_l: &Logged, _c: u16, _m: &Meta) -> Result<()> {
    Ok(())
}
