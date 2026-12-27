//! Deterministic proving ground: fixed datasets, every transform priced
//! against the budget, FNV-1a checksum over all encoded bytes. The same
//! checksum must print on ProArt (x86_64) and Thor (aarch64).

use entropy_codec::{all_codecs, entropy, huffman, rank};

fn fnv1a(bytes: &[u8], mut hash: u64) -> u64 {
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn main() {
    let mut lcg = 0x2545_f491u32;
    let random: Vec<u8> = (0..8192)
        .map(|_| {
            lcg = lcg.wrapping_mul(1664525).wrapping_add(1013904223);
            (lcg >> 24) as u8
        })
        .collect();
    let skewed: Vec<u8> = (0..8192)
        .map(|i| b"etaoin shrdlu"[(i * i + i / 7) % 13])
        .collect();
    let datasets: Vec<(&str, Vec<u8>)> = vec![
        (
            "text",
            b"the quick brown fox jumps over the lazy dog. ".repeat(200),
        ),
        ("skewed", skewed),
        (
            "runs",
            [vec![0u8; 4096], vec![7u8; 2048], b"ab".repeat(1024)].concat(),
        ),
        ("uniform-cycle", (0..=255u8).cycle().take(8192).collect()),
        ("random", random),
        ("mississippi", b"mississippi river ".repeat(400)),
    ];

    let mut checksum = 0xcbf2_9ce4_8422_2325u64;
    for (name, data) in &datasets {
        let h0 = entropy::shannon_data(data);
        let h1 = entropy::conditional_data(data);
        let (h, l, r) = huffman::budget(data);
        println!(
            "DATA {name} n={} H0={h0:.6} H1={h1:.6} huffman L={l:.6} R={r:.6}",
            data.len()
        );
        assert!((h - h0).abs() < 1e-12 && (-1e-12..=1.0).contains(&r));
        for codec in all_codecs() {
            let encoded = codec.encode(data);
            assert_eq!(
                codec.decode(&encoded).unwrap(),
                *data,
                "{} {name}",
                codec.name()
            );
            checksum = fnv1a(&encoded, checksum);
        }
        for report in rank(data) {
            println!(
                "  {:15} out={:6} L={:.4} R0={:+.4} R1={:+.4} ratio={:.4}",
                report.codec,
                report.output_len,
                report.bits_per_symbol,
                report.redundancy0,
                report.redundancy1,
                report.ratio
            );
        }
    }
    println!("PROVING entropy-codec checksum={checksum:016x}");
}
