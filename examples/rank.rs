//! Which transform buys the most per bit for this data?
//! `cargo run --example rank`

use entropy_codec::rank;

fn main() {
    let samples: Vec<(&str, Vec<u8>)> = vec![
        (
            "english-ish",
            b"it was the best of times, it was the worst of times, ".repeat(30),
        ),
        (
            "log lines",
            b"2026-12-26T22:00:00 INFO worker ok\n".repeat(60),
        ),
        ("zeros", vec![0u8; 4096]),
    ];
    for (name, data) in &samples {
        println!("{name} ({} bytes)", data.len());
        for r in rank(data) {
            println!(
                "  {:15} {:5} bytes  L={:.3} bits/sym  R0={:+.3}  R1={:+.3}",
                r.codec, r.output_len, r.bits_per_symbol, r.redundancy0, r.redundancy1
            );
        }
    }
}
