//! kotfaucet: the Kotia faucet, a process of its own (user 2026-12-22). What it does and why: chains/kot/src/faucet.rs.
fn main() {
    let args: Vec<String> = std::env::args().collect();
    std::process::exit(chaind_kot::faucet::main_cli(&args));
}
