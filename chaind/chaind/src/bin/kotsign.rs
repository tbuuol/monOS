//! kotsign: the Kotia stake wallet's secret keys in a process of their own, apart from chaind (security review
//! 2026-12-20 B-04). What it signs and why: chains/kot/src/signer.rs.
fn main() {
    let args: Vec<String> = std::env::args().collect();
    std::process::exit(chaind_kot::signer::main_cli(&args));
}
