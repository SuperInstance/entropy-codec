//! Parity against the narrow originals this crate reinvents.
//! Same inputs -> same entropy, same optimal Huffman expected length L.
//! (Code *assignments* may differ under ties; L, the spend, is unique —
//! and L is what the budget equation prices.)

use entropy_codec::{entropy, huffman};

fn datasets() -> Vec<Vec<u8>> {
    vec![
        b"abracadabra".to_vec(),
        b"hello huffman".to_vec(),
        b"the quick brown fox jumps over the lazy dog".to_vec(),
        b"mississippi river ".repeat(20),
        (0..=255u8).collect(),
        vec![b'x'; 100],
    ]
}

#[test]
fn entropy_matches_all_three_originals() {
    for data in datasets() {
        let ours = entropy::shannon_data(&data);

        // compression-algorithms 0.2
        let ca = compression_algorithms::Entropy::shannon_entropy(&data);
        assert!(
            (ours - ca).abs() < 1e-12,
            "compression-algorithms: {ours} vs {ca}"
        );

        // compress-huffman-rs 0.2.1
        let ft = compress_huffman_rs::frequency::FrequencyTable::from_data(&data);
        assert!(
            (ours - ft.entropy()).abs() < 1e-12,
            "compress-huffman-rs: {ours} vs {}",
            ft.entropy()
        );

        // huffman-entropy 0.2 (probability form)
        let freq = entropy::counts(&data);
        let n = data.len() as f64;
        let probs: Vec<f64> = freq
            .iter()
            .filter(|&&c| c > 0)
            .map(|&c| c as f64 / n)
            .collect();
        let he = huffman_entropy::shannon_entropy(&probs);
        assert!((ours - he).abs() < 1e-12, "huffman-entropy: {ours} vs {he}");
    }
}

#[test]
fn renyi_tsallis_match_huffman_entropy() {
    let probs = [0.4, 0.3, 0.2, 0.1];
    for alpha in [0.5, 2.0, 3.0] {
        let ours = entropy::renyi_probs(&probs, alpha);
        let theirs = huffman_entropy::renyi_entropy(&probs, alpha);
        assert!(
            (ours - theirs).abs() < 1e-12,
            "renyi {alpha}: {ours} vs {theirs}"
        );
    }
    for q in [0.5, 2.0] {
        let ours = entropy::tsallis_probs(&probs, q);
        let theirs = huffman_entropy::tsallis_entropy(&probs, q);
        assert!(
            (ours - theirs).abs() < 1e-12,
            "tsallis {q}: {ours} vs {theirs}"
        );
    }
    // Uniform-4 proving-ground value from huffman-entropy 0.2.0: exactly 2 bits.
    assert!((entropy::shannon_probs(&[0.25; 4]) - 2.0).abs() < 1e-12);
}

#[test]
fn huffman_expected_length_matches_originals() {
    for data in datasets() {
        let freq = entropy::counts(&data);
        let lengths = huffman::code_lengths(&freq);
        let ours = huffman::expected_bits(&freq, &lengths);

        // compress-huffman-rs: canonical codes' expected bits.
        let ft = compress_huffman_rs::frequency::FrequencyTable::from_data(&data);
        if let Some(tree) = compress_huffman_rs::tree::HuffmanTree::from_frequency_table(&ft) {
            let codes = compress_huffman_rs::canonical::CanonicalCodes::from_tree(&tree);
            let theirs = codes.expected_bits(&ft) / ft.total() as f64; // total bits -> per symbol
            assert!(
                (ours - theirs).abs() < 1e-12,
                "compress-huffman-rs L: {ours} vs {theirs} on {:?}",
                String::from_utf8_lossy(&data[..data.len().min(20)])
            );
            // Length multisets may differ under ties (abracadabra: ours
            // [1,2,3,4,4], theirs [1,3,3,3,3] — both spend 23 bits).
            // L, the priced quantity, is identical; that is the parity
            // the budget equation cares about.
        }

        // compression-algorithms: weighted length of its codes.
        let coder = compression_algorithms::HuffmanCoder::from_data(&data);
        let n = data.len() as f64;
        let theirs: f64 = coder
            .codes()
            .iter()
            .map(|(&s, code)| freq[s as usize] as f64 / n * code.len() as f64)
            .sum();
        // Single-symbol data: originals may assign length 0 or 1; only
        // compare where the alphabet has at least two symbols.
        if coder.codes().len() > 1 {
            assert!(
                (ours - theirs).abs() < 1e-12,
                "compression-algorithms L: {ours} vs {theirs}"
            );
        }

        // huffman-entropy: our lengths satisfy its Kraft verifier, and its
        // tree builds for the same symbols.
        let lens_usize: Vec<usize> = lengths
            .iter()
            .filter(|&&l| l > 0)
            .map(|&l| l as usize)
            .collect();
        assert!(huffman_entropy::verify_kraft_inequality(&lens_usize));
        let symbols: Vec<(u8, u64)> = (0..=255u8)
            .filter(|&s| freq[s as usize] > 0)
            .map(|s| (s, freq[s as usize]))
            .collect();
        if symbols.len() > 1 {
            assert!(huffman_entropy::build_huffman_tree(&symbols).is_ok());
        }

        // The budget equation itself, on every dataset.
        let (h, l, r) = huffman::budget(&data);
        assert!(h <= l + 1e-12 && l <= h + 1.0, "H={h} L={l}"); // = only single-symbol
        assert!((r - (l - h)).abs() < 1e-12);
    }
}
