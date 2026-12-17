//! Time a generator natively: `cargo run --release -p efpc-core --example gen -- ID [PARAMS] [SEED]`.
//! Prints how long generating and loading took and how large the description is.

use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(id) = args.first() else {
        eprintln!("usage: gen ID [PARAMS] [SEED]   (ids: {})", ids());
        std::process::exit(2);
    };
    let params = args.get(1).map(String::as_str).unwrap_or("");
    let seed = args.get(2).map(String::as_str).unwrap_or("example");
    let start = Instant::now();
    let desc = efpc_core::generate(id, params, seed).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1);
    });
    let generated = start.elapsed();
    let start = Instant::now();
    let game = efpc_core::load(id, &desc).expect("a generated description loads");
    println!(
        "{id} [{}]: generated in {generated:.2?}, loaded in {:.2?}, {} bytes; {}",
        efpc_core::normalize(id, params).unwrap(),
        start.elapsed(),
        desc.len(),
        game.status()
    );
}

fn ids() -> String {
    efpc_core::puzzles::all().iter().map(|p| p.id()).collect::<Vec<_>>().join(", ")
}
