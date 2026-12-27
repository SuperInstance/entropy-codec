//! # entropy-codec
//!
//! Entropy is the budget; a codec is a transform that spends it.
//!
//! Reinvented purpose-first from the ten narrow compression/entropy crates
//! in the SuperInstance estate (synergy-brainstorming COMBINATIONS.md #2):
//! `bwt-compress`, `compress-{huffman,lz77,rle}-rs`,
//! `compression-algorithms`, `huffman-entropy`, `ternary-{compression,
//! entropy}`, `terminal-entropy-harness`, `entropy-conservation`.
//! Huffman alone was implemented three times. Here it is implemented once.
//!
//! Each narrow piece asked its own question — how do I encode this symbol?
//! exploit repeats? runs? context? what is the entropy (off to the side)?
//! The unasked question in their negative space: **what does each transform
//! spend, in bits, against the entropy budget — and which buys the most per
//! bit for this data?** The higher-structure equation:
//!
//! ```text
//! H(X) <= L < H(X) + 1        (Huffman, order-0)
//! R = L - H(X)                (redundancy: what a transform overspends)
//! ```
//!
//! So the core is not a pile of codecs. It is one budget ([`entropy`]), one
//! bitstream, interchangeable transforms ([`Codec`]: [`Huffman`], [`Rle`],
//! [`Lz77`], [`BwtHuffman`], [`Store`]), and one accounting ([`Report`],
//! [`rank`]) that prices every transform in the same currency: measured
//! redundancy. A transform that exploits order (LZ77, BWT) can spend *below*
//! the order-0 budget `H0`; that is not a paradox, it is a sign the budget
//! was conditioned on too little — so reports also price against the
//! order-1 conditional entropy `H1 = H(X_t | X_{t-1})`.
//!
//! ```
//! use entropy_codec::{rank, Huffman, Codec};
//!
//! let data = b"abracadabra abracadabra abracadabra";
//! let reports = rank(data);
//! // Cheapest transform first, priced by redundancy against the budget.
//! assert!(reports[0].output_len <= reports[reports.len() - 1].output_len);
//! for r in &reports {
//!     println!("{:12} L={:.3} H0={:.3} R0={:+.3}", r.codec, r.bits_per_symbol, r.h0, r.redundancy0);
//! }
//! assert_eq!(Huffman.decode(&Huffman.encode(data)).unwrap(), data);
//! ```
//!
//! Zero dependencies. MIT. Decoders refuse damaged input and cap output at
//! [`MAX_LEN`]; no format carries a checksum, so a flipped bit can still
//! decode to wrong bytes (the narrow originals' `pack` formats detect that;
//! this core prices transforms, it is not a container format).

#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

/// Largest output any decoder here will produce (64 MiB), matching
/// `compression-algorithms`.
pub const MAX_LEN: usize = 1 << 26;

/// Why input was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodecError {
    /// Encoded input is not something the encoder can produce.
    Invalid(&'static str),
    /// Output would be larger than [`MAX_LEN`].
    TooLong,
}

impl std::fmt::Display for CodecError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(why) => write!(f, "invalid input: {why}"),
            Self::TooLong => write!(f, "output would exceed {MAX_LEN} bytes"),
        }
    }
}
impl std::error::Error for CodecError {}

type Result<T> = std::result::Result<T, CodecError>;

// ---------------------------------------------------------------- entropy

/// The budget. Entropy estimators: the price floor every transform is
/// measured against.
pub mod entropy {
    /// Byte counts of `data`.
    pub fn counts(data: &[u8]) -> [u64; 256] {
        let mut c = [0u64; 256];
        for &b in data {
            c[b as usize] += 1;
        }
        c
    }

    fn valid_probs(probs: &[f64]) -> bool {
        !probs.is_empty()
            && probs.iter().all(|p| p.is_finite() && *p >= 0.0)
            && (probs.iter().sum::<f64>() - 1.0).abs() < 1e-9
    }

    /// Shannon entropy `H = -Σ p log2 p` in bits. NaN if `probs` is not a
    /// distribution (matching `huffman-entropy`).
    pub fn shannon_probs(probs: &[f64]) -> f64 {
        if !valid_probs(probs) {
            return f64::NAN;
        }
        probs
            .iter()
            .filter(|&&p| p > 0.0)
            .map(|p| -p * p.log2())
            .sum()
    }

    /// Order-0 Shannon entropy of byte data, bits/symbol. Empty data: 0.
    pub fn shannon_data(data: &[u8]) -> f64 {
        if data.is_empty() {
            return 0.0;
        }
        let n = data.len() as f64;
        counts(data)
            .iter()
            .filter(|&&c| c > 0)
            .map(|&c| {
                let p = c as f64 / n;
                -p * p.log2()
            })
            .sum()
    }

    /// Rényi entropy of order `alpha` (bits). `alpha = 1` is Shannon.
    /// NaN for a non-distribution or negative/non-finite alpha.
    pub fn renyi_probs(probs: &[f64], alpha: f64) -> f64 {
        if !valid_probs(probs) || !alpha.is_finite() || alpha < 0.0 {
            return f64::NAN;
        }
        if (alpha - 1.0).abs() < 1e-12 {
            return shannon_probs(probs);
        }
        let s: f64 = probs.iter().map(|p| p.powf(alpha)).sum();
        s.log2() / (1.0 - alpha)
    }

    /// Tsallis entropy with parameter `q`. NaN for a non-distribution or
    /// `q = 1` handled as the Shannon limit.
    pub fn tsallis_probs(probs: &[f64], q: f64) -> f64 {
        if !valid_probs(probs) || !q.is_finite() {
            return f64::NAN;
        }
        if (q - 1.0).abs() < 1e-12 {
            // Limit is Shannon in nats; report bits for consistency with
            // the rest of this module. (huffman-entropy returns the raw
            // (1-Σ p^q)/(q-1) form, which at q=2 is 0.5 for a fair coin;
            // that form is preserved for q != 1 below.)
            return shannon_probs(probs);
        }
        (1.0 - probs.iter().map(|p| p.powf(q)).sum::<f64>()) / (q - 1.0)
    }

    /// Cross-entropy `H(p,q) = -Σ p log2 q` in bits. Infinite where the
    /// model `q` gives zero probability to an event `p` produces.
    pub fn cross_entropy_probs(p: &[f64], q: &[f64]) -> f64 {
        if p.len() != q.len() || !valid_probs(p) || !valid_probs(q) {
            return f64::NAN;
        }
        p.iter()
            .zip(q)
            .filter(|(&pi, _)| pi > 0.0)
            .map(|(&pi, &qi)| {
                if qi == 0.0 {
                    f64::INFINITY
                } else {
                    -pi * qi.log2()
                }
            })
            .sum()
    }

    /// KL divergence `D(p‖q) = H(p,q) - H(p)` in bits: the redundancy of
    /// coding `p`'s data with `q`'s budget. This is `R` for a mismatched
    /// model, before integer code lengths add their own.
    pub fn kl_probs(p: &[f64], q: &[f64]) -> f64 {
        cross_entropy_probs(p, q) - shannon_probs(p)
    }

    /// Order-1 conditional entropy `H(X_t | X_{t-1})` of byte data,
    /// bits/symbol: the budget once yesterday's symbol is known. LZ77 and
    /// BWT spend against something closer to this than to `H0`.
    pub fn conditional_data(data: &[u8]) -> f64 {
        if data.len() < 2 {
            return 0.0;
        }
        let mut pair = [[0u64; 256]; 256];
        let mut prev_count = [0u64; 256];
        for w in data.windows(2) {
            pair[w[0] as usize][w[1] as usize] += 1;
            prev_count[w[0] as usize] += 1;
        }
        let total = (data.len() - 1) as f64;
        let mut h = 0.0;
        for a in 0..256 {
            if prev_count[a] == 0 {
                continue;
            }
            let pa = prev_count[a] as f64 / total;
            let mut ha = 0.0;
            for &c in pair[a].iter() {
                if c > 0 {
                    let p = c as f64 / prev_count[a] as f64;
                    ha -= p * p.log2();
                }
            }
            h += pa * ha;
        }
        h
    }
}

// ---------------------------------------------------------------- huffman

/// The one Huffman implementation. The estate had three
/// (`compress-huffman-rs`, `compression-algorithms`, `huffman-entropy`)
/// plus a ternary variant; parity tests pin this one's entropy and
/// expected code length `L` to all three.
pub mod huffman {
    use super::*;

    /// Optimal code lengths for byte frequencies (0 = symbol absent).
    /// Deterministic: ties break by smallest symbol in the subtree, so the
    /// same frequencies always yield the same lengths on any device.
    /// A single distinct symbol gets length 1 (Huffman spends ≥1 bit/byte).
    pub fn code_lengths(freq: &[u64; 256]) -> [u8; 256] {
        let mut lengths = [0u8; 256];
        let present: Vec<u8> = (0..=255u8).filter(|&s| freq[s as usize] > 0).collect();
        match present.len() {
            0 => return lengths,
            1 => {
                lengths[present[0] as usize] = 1;
                return lengths;
            }
            _ => {}
        }
        // Node arena: leaves first, then merges. Heap key (weight,
        // min_symbol, node_id) — fully deterministic.
        struct Node {
            left: Option<usize>,
            right: Option<usize>,
            symbol: Option<u8>,
        }
        let mut nodes: Vec<Node> = Vec::new();
        let mut heap: BinaryHeap<Reverse<(u64, u8, usize)>> = BinaryHeap::new();
        for &s in &present {
            let id = nodes.len();
            nodes.push(Node {
                left: None,
                right: None,
                symbol: Some(s),
            });
            heap.push(Reverse((freq[s as usize], s, id)));
        }
        while heap.len() > 1 {
            let Reverse((w1, m1, a)) = heap.pop().unwrap();
            let Reverse((w2, m2, b)) = heap.pop().unwrap();
            let id = nodes.len();
            nodes.push(Node {
                left: Some(a),
                right: Some(b),
                symbol: None,
            });
            heap.push(Reverse((w1 + w2, m1.min(m2), id)));
        }
        let root = heap.pop().unwrap().0 .2;
        let mut stack = vec![(root, 0u8)];
        while let Some((id, depth)) = stack.pop() {
            let node = &nodes[id];
            if let Some(s) = node.symbol {
                lengths[s as usize] = depth.max(1);
            } else {
                stack.push((node.left.unwrap(), depth + 1));
                stack.push((node.right.unwrap(), depth + 1));
            }
        }
        lengths
    }

    /// Canonical codes `(bits, length)` from code lengths: sorted by
    /// (length, symbol), assigned in order. Lengths alone rebuild the code,
    /// which is why the wire format stores only lengths.
    pub fn canonical_codes(lengths: &[u8; 256]) -> [(u32, u8); 256] {
        let mut order: Vec<u8> = (0..=255u8).filter(|&s| lengths[s as usize] > 0).collect();
        order.sort_by_key(|&s| (lengths[s as usize], s));
        let mut codes = [(0u32, 0u8); 256];
        let mut code: u32 = 0;
        let mut prev_len = 0u8;
        for s in order {
            let len = lengths[s as usize];
            code <<= len - prev_len;
            codes[s as usize] = (code, len);
            code += 1;
            prev_len = len;
        }
        codes
    }

    /// Kraft sum `Σ 2^-len`. A complete prefix code sums to exactly 1.
    pub fn kraft_sum(lengths: &[u8; 256]) -> f64 {
        lengths
            .iter()
            .filter(|&&l| l > 0)
            .map(|&l| 2.0f64.powi(-(l as i32)))
            .sum()
    }

    /// Expected bits/symbol `L = Σ p_i len_i` for these frequencies.
    pub fn expected_bits(freq: &[u64; 256], lengths: &[u8; 256]) -> f64 {
        let total: u64 = freq.iter().sum();
        if total == 0 {
            return 0.0;
        }
        freq.iter()
            .zip(lengths)
            .map(|(&f, &l)| f as f64 * l as f64)
            .sum::<f64>()
            / total as f64
    }

    /// `(H, L, R)` for byte data under optimal Huffman: the budget, what
    /// Huffman spends, and the redundancy `R = L - H ∈ [0, 1], with R = 1 only for a single-symbol alphabet`.
    pub fn budget(data: &[u8]) -> (f64, f64, f64) {
        let freq = entropy::counts(data);
        let lengths = code_lengths(&freq);
        let h = entropy::shannon_data(data);
        let l = expected_bits(&freq, &lengths);
        (h, l, l - h)
    }

    /// Encode: `[orig_len u32 LE][distinct u16 LE][(symbol,len)*][bits]`.
    pub fn encode(data: &[u8]) -> Vec<u8> {
        let freq = entropy::counts(data);
        let lengths = code_lengths(&freq);
        let codes = canonical_codes(&lengths);
        let distinct: Vec<u8> = (0..=255u8).filter(|&s| lengths[s as usize] > 0).collect();
        let mut out = Vec::new();
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(distinct.len() as u16).to_le_bytes());
        for &s in &distinct {
            out.push(s);
            out.push(lengths[s as usize]);
        }
        let mut w = BitWriter::new();
        for &b in data {
            let (bits, len) = codes[b as usize];
            w.write(bits, len);
        }
        out.extend_from_slice(&w.finish());
        out
    }

    /// Decode [`encode`]'s format. Refuses truncated headers, duplicate
    /// symbols, lengths over 32, Kraft sum over 1, and short bitstreams.
    pub fn decode(input: &[u8]) -> Result<Vec<u8>> {
        if input.len() < 6 {
            return Err(CodecError::Invalid("huffman header truncated"));
        }
        let orig_len = u32::from_le_bytes(input[0..4].try_into().unwrap()) as usize;
        if orig_len > MAX_LEN {
            return Err(CodecError::TooLong);
        }
        let distinct = u16::from_le_bytes(input[4..6].try_into().unwrap()) as usize;
        if input.len() < 6 + 2 * distinct {
            return Err(CodecError::Invalid("huffman table truncated"));
        }
        let mut lengths = [0u8; 256];
        for i in 0..distinct {
            let (s, l) = (input[6 + 2 * i], input[7 + 2 * i]);
            if l == 0 || l > 32 || lengths[s as usize] != 0 {
                return Err(CodecError::Invalid("huffman code length"));
            }
            lengths[s as usize] = l;
        }
        if kraft_sum(&lengths) > 1.0 + 1e-12 {
            return Err(CodecError::Invalid("kraft sum over 1"));
        }
        if orig_len > 0 && distinct == 0 {
            return Err(CodecError::Invalid("huffman table empty"));
        }
        // Decode table keyed by (len, bits).
        let codes = canonical_codes(&lengths);
        let mut table: HashMap<(u8, u32), u8> = HashMap::new();
        let mut max_len = 0u8;
        for s in 0..=255u8 {
            let (bits, len) = codes[s as usize];
            if len > 0 {
                table.insert((len, bits), s);
                max_len = max_len.max(len);
            }
        }
        let mut r = BitReader::new(&input[6 + 2 * distinct..]);
        let mut out = Vec::with_capacity(orig_len);
        for _ in 0..orig_len {
            let (mut bits, mut len) = (0u32, 0u8);
            loop {
                let bit = r
                    .read_bit()
                    .ok_or(CodecError::Invalid("huffman bitstream short"))?;
                bits = (bits << 1) | bit as u32;
                len += 1;
                if let Some(&s) = table.get(&(len, bits)) {
                    out.push(s);
                    break;
                }
                if len >= max_len {
                    return Err(CodecError::Invalid("huffman code not in table"));
                }
            }
        }
        Ok(out)
    }
}

// ---------------------------------------------------------------- bitstream

/// The one bitstream type every transform shares.
pub struct BitWriter {
    bytes: Vec<u8>,
    acc: u32,
    nbits: u8,
}
impl BitWriter {
    pub fn new() -> Self {
        Self {
            bytes: Vec::new(),
            acc: 0,
            nbits: 0,
        }
    }
    /// Write the low `len` bits of `bits`, most-significant first.
    pub fn write(&mut self, bits: u32, len: u8) {
        for i in (0..len).rev() {
            self.acc = (self.acc << 1) | ((bits >> i) & 1);
            self.nbits += 1;
            if self.nbits == 8 {
                self.bytes.push(self.acc as u8);
                self.acc = 0;
                self.nbits = 0;
            }
        }
    }
    pub fn finish(mut self) -> Vec<u8> {
        if self.nbits > 0 {
            self.bytes.push((self.acc << (8 - self.nbits)) as u8);
        }
        self.bytes
    }
}
impl Default for BitWriter {
    fn default() -> Self {
        Self::new()
    }
}

/// Reader counterpart of [`BitWriter`].
pub struct BitReader<'a> {
    bytes: &'a [u8],
    pos: usize,
    bit: u8,
}
impl<'a> BitReader<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            pos: 0,
            bit: 0,
        }
    }
    pub fn read_bit(&mut self) -> Option<u8> {
        if self.pos >= self.bytes.len() {
            return None;
        }
        let b = (self.bytes[self.pos] >> (7 - self.bit)) & 1;
        self.bit += 1;
        if self.bit == 8 {
            self.bit = 0;
            self.pos += 1;
        }
        Some(b)
    }
}

// ---------------------------------------------------------------- transforms

/// PackBits run-length encoding (the `compress-rle-rs` / `compression-
/// algorithms` RLE, one form): header byte `n` means copy `n+1` literals
/// (`n < 128`), repeat next byte `257-n` times (`n > 128`), or no-op
/// (`n = 128`).
pub mod rle {
    use super::*;

    pub fn encode(data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < data.len() {
            let run = {
                let mut j = i + 1;
                while j < data.len() && data[j] == data[i] && j - i < 128 {
                    j += 1;
                }
                j - i
            };
            if run >= 3 {
                out.push((257 - run) as u8);
                out.push(data[i]);
                i += run;
            } else {
                // Literal block: extend until a run of 3+ or 128 bytes.
                let start = i;
                i += run;
                while i < data.len() && i - start < 128 {
                    if i + 2 < data.len() && data[i] == data[i + 1] && data[i] == data[i + 2] {
                        break;
                    }
                    i += 1;
                }
                out.push((i - start - 1) as u8);
                out.extend_from_slice(&data[start..i]);
            }
        }
        out
    }

    pub fn decode(input: &[u8]) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < input.len() {
            let n = input[i] as usize;
            i += 1;
            match n {
                0..=127 => {
                    let count = n + 1;
                    if i + count > input.len() {
                        return Err(CodecError::Invalid("rle literal truncated"));
                    }
                    if out.len() + count > MAX_LEN {
                        return Err(CodecError::TooLong);
                    }
                    out.extend_from_slice(&input[i..i + count]);
                    i += count;
                }
                128 => {}
                _ => {
                    if i >= input.len() {
                        return Err(CodecError::Invalid("rle run truncated"));
                    }
                    let count = 257 - n;
                    if out.len() + count > MAX_LEN {
                        return Err(CodecError::TooLong);
                    }
                    out.extend(std::iter::repeat_n(input[i], count));
                    i += 1;
                }
            }
        }
        Ok(out)
    }
}

/// LZ77 sliding-window (the `compress-lz77-rs` transform): flag-grouped
/// tokens — `[orig_len u32]` then one flag byte per 8 tokens (bit set =
/// match), literals are 1
/// byte, matches are `dist u16 LE, len u16 LE`. It spends against order,
/// not symbol frequency, so its `R0` can go negative — read its `R1`.
pub mod lz77 {
    use super::*;

    pub const WINDOW: usize = 4096;
    pub const MAX_MATCH: usize = 258;
    pub const MIN_MATCH: usize = 3;

    enum Token {
        Literal(u8),
        Match { dist: u16, len: u16 },
    }

    pub fn encode(data: &[u8]) -> Vec<u8> {
        let mut tokens: Vec<Token> = Vec::new();
        // Hash chains on 3-byte sequences: candidate positions, newest last.
        let mut chains: HashMap<u32, Vec<usize>> = HashMap::new();
        let key = |i: usize| -> u32 {
            ((data[i] as u32) << 16) | ((data[i + 1] as u32) << 8) | data[i + 2] as u32
        };
        let mut i = 0;
        while i < data.len() {
            let (mut best_len, mut best_dist) = (0usize, 0usize);
            if i + MIN_MATCH <= data.len() {
                if let Some(cands) = chains.get(&key(i)) {
                    for &pos in cands.iter().rev().take(32) {
                        if i - pos > WINDOW {
                            break;
                        }
                        let mut len = 0;
                        while i + len < data.len()
                            && len < MAX_MATCH
                            && data[pos + len] == data[i + len]
                        {
                            len += 1;
                        }
                        if len > best_len {
                            best_len = len;
                            best_dist = i - pos;
                            if len >= MAX_MATCH {
                                break;
                            }
                        }
                    }
                }
            }
            if best_len >= MIN_MATCH {
                tokens.push(Token::Match {
                    dist: best_dist as u16,
                    len: best_len as u16,
                });
                let end = i + best_len;
                while i < end {
                    if i + MIN_MATCH <= data.len() {
                        chains.entry(key(i)).or_default().push(i);
                    }
                    i += 1;
                }
            } else {
                tokens.push(Token::Literal(data[i]));
                if i + MIN_MATCH <= data.len() {
                    chains.entry(key(i)).or_default().push(i);
                }
                i += 1;
            }
        }
        let mut out = Vec::new();
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        for group in tokens.chunks(8) {
            let mut flag = 0u8;
            for (j, t) in group.iter().enumerate() {
                if matches!(t, Token::Match { .. }) {
                    flag |= 1 << j;
                }
            }
            out.push(flag);
            for t in group {
                match t {
                    Token::Literal(b) => out.push(*b),
                    Token::Match { dist, len } => {
                        out.extend_from_slice(&dist.to_le_bytes());
                        out.extend_from_slice(&len.to_le_bytes());
                    }
                }
            }
        }
        out
    }

    pub fn decode(input: &[u8]) -> Result<Vec<u8>> {
        if input.len() < 4 {
            return Err(CodecError::Invalid("lz77 header truncated"));
        }
        let orig_len = u32::from_le_bytes(input[0..4].try_into().unwrap()) as usize;
        if orig_len > MAX_LEN {
            return Err(CodecError::TooLong);
        }
        let mut out: Vec<u8> = Vec::new();
        let mut i = 4;
        while out.len() < orig_len {
            if i >= input.len() {
                return Err(CodecError::Invalid("lz77 stream short"));
            }
            let flag = input[i];
            i += 1;
            for j in 0..8 {
                if out.len() >= orig_len {
                    break;
                }
                if i >= input.len() {
                    return Err(CodecError::Invalid("lz77 stream short"));
                }
                if flag & (1 << j) == 0 {
                    if out.len() + 1 > MAX_LEN {
                        return Err(CodecError::TooLong);
                    }
                    out.push(input[i]);
                    i += 1;
                } else {
                    if i + 3 >= input.len() {
                        return Err(CodecError::Invalid("lz77 match truncated"));
                    }
                    let dist = u16::from_le_bytes(input[i..i + 2].try_into().unwrap()) as usize;
                    let len = u16::from_le_bytes(input[i + 2..i + 4].try_into().unwrap()) as usize;
                    i += 4;
                    if dist == 0 || dist > out.len() || len < MIN_MATCH {
                        return Err(CodecError::Invalid("lz77 match out of range"));
                    }
                    if out.len() + len > MAX_LEN {
                        return Err(CodecError::TooLong);
                    }
                    let start = out.len() - dist;
                    for k in 0..len {
                        let b = out[start + k];
                        out.push(b);
                    }
                }
            }
        }
        if out.len() != orig_len {
            return Err(CodecError::Invalid("lz77 length mismatch"));
        }
        Ok(out)
    }
}

/// Burrows–Wheeler + move-to-front (the `bwt-compress` transform): a
/// reversible permutation that clusters like symbols, then MTF turns the
/// clusters into small integers a Huffman coder spends almost nothing on.
/// BWT alone compresses nothing; it re-conditions the budget.
pub mod bwt {
    use super::*;

    /// Cyclic-shift (rotation) order by prefix doubling, O(n log n).
    /// Rotations, not suffixes: on periodic data the two orders differ,
    /// and BWT is defined on rotations.
    fn rotation_order(data: &[u8]) -> Vec<usize> {
        let n = data.len();
        let mut sa: Vec<usize> = (0..n).collect();
        let mut rank: Vec<usize> = data.iter().map(|&b| b as usize).collect();
        let mut tmp = vec![0usize; n];
        let mut k = 1;
        loop {
            sa.sort_by_key(|&i| (rank[i], rank[(i + k) % n]));
            tmp[sa[0]] = 0;
            for w in 1..n {
                let (a, b) = (sa[w - 1], sa[w]);
                let ka = (rank[a], rank[(a + k) % n]);
                let kb = (rank[b], rank[(b + k) % n]);
                tmp[b] = tmp[a] + usize::from(ka < kb);
            }
            rank.copy_from_slice(&tmp);
            if rank[sa[n - 1]] == n - 1 || k >= n {
                break;
            }
            k *= 2;
        }
        sa
    }

    /// Forward BWT: `(transformed, primary_index)`.
    pub fn forward(data: &[u8]) -> (Vec<u8>, usize) {
        if data.is_empty() {
            return (Vec::new(), 0);
        }
        let sa = rotation_order(data);
        let n = data.len();
        let out: Vec<u8> = sa.iter().map(|&i| data[(i + n - 1) % n]).collect();
        let primary = sa.iter().position(|&i| i == 0).unwrap();
        (out, primary)
    }

    /// Inverse BWT via LF-mapping.
    pub fn inverse(data: &[u8], primary: usize) -> Result<Vec<u8>> {
        let n = data.len();
        if n == 0 {
            return if primary == 0 {
                Ok(Vec::new())
            } else {
                Err(CodecError::Invalid("bwt primary"))
            };
        }
        if primary >= n {
            return Err(CodecError::Invalid("bwt primary out of range"));
        }
        // LF[i] = row of the rotation starting one step before row i's.
        let mut count = [0usize; 256];
        for &b in data {
            count[b as usize] += 1;
        }
        let mut start = [0usize; 256];
        let mut sum = 0;
        for s in 0..256 {
            start[s] = sum;
            sum += count[s];
        }
        let mut seen = [0usize; 256];
        let mut lf = vec![0usize; n];
        for (i, &b) in data.iter().enumerate() {
            lf[i] = start[b as usize] + seen[b as usize];
            seen[b as usize] += 1;
        }
        let mut out = vec![0u8; n];
        let mut row = primary;
        for slot in (0..n).rev() {
            out[slot] = data[row];
            row = lf[row];
        }
        Ok(out)
    }

    /// Move-to-front encode.
    pub fn mtf_forward(data: &[u8]) -> Vec<u8> {
        let mut table: Vec<u8> = (0..=255u8).collect();
        data.iter()
            .map(|&b| {
                let pos = table.iter().position(|&x| x == b).unwrap();
                table.remove(pos);
                table.insert(0, b);
                pos as u8
            })
            .collect()
    }

    /// Move-to-front decode.
    pub fn mtf_inverse(data: &[u8]) -> Vec<u8> {
        let mut table: Vec<u8> = (0..=255u8).collect();
        data.iter()
            .map(|&pos| {
                let b = table[pos as usize];
                table.remove(pos as usize);
                table.insert(0, b);
                b
            })
            .collect()
    }
}

// ---------------------------------------------------------------- accounting

/// A transform that spends the entropy budget. Encode is total; decode
/// refuses what encode cannot produce.
pub trait Codec {
    fn name(&self) -> &'static str;
    fn encode(&self, data: &[u8]) -> Vec<u8>;
    fn decode(&self, input: &[u8]) -> Result<Vec<u8>>;
}

/// Identity baseline: spends exactly 8 bits/symbol, `R0 = 8 - H0`. The
/// transform every other transform must beat to justify itself.
pub struct Store;
impl Codec for Store {
    fn name(&self) -> &'static str {
        "store"
    }
    fn encode(&self, data: &[u8]) -> Vec<u8> {
        data.to_vec()
    }
    fn decode(&self, input: &[u8]) -> Result<Vec<u8>> {
        if input.len() > MAX_LEN {
            Err(CodecError::TooLong)
        } else {
            Ok(input.to_vec())
        }
    }
}

/// Canonical Huffman (one implementation; see [`huffman`]).
pub struct Huffman;
impl Codec for Huffman {
    fn name(&self) -> &'static str {
        "huffman"
    }
    fn encode(&self, data: &[u8]) -> Vec<u8> {
        huffman::encode(data)
    }
    fn decode(&self, input: &[u8]) -> Result<Vec<u8>> {
        huffman::decode(input)
    }
}

/// PackBits RLE (see [`rle`]).
pub struct Rle;
impl Codec for Rle {
    fn name(&self) -> &'static str {
        "rle"
    }
    fn encode(&self, data: &[u8]) -> Vec<u8> {
        rle::encode(data)
    }
    fn decode(&self, input: &[u8]) -> Result<Vec<u8>> {
        rle::decode(input)
    }
}

/// LZ77 sliding window (see [`lz77`]).
pub struct Lz77;
impl Codec for Lz77 {
    fn name(&self) -> &'static str {
        "lz77"
    }
    fn encode(&self, data: &[u8]) -> Vec<u8> {
        lz77::encode(data)
    }
    fn decode(&self, input: &[u8]) -> Result<Vec<u8>> {
        lz77::decode(input)
    }
}

/// BWT → MTF → RLE → Huffman chain: `[orig_len u32][primary u32][huffman(rle(mtf))]`.
/// The context transform re-conditions the budget; Huffman collects.
pub struct BwtHuffman;
impl Codec for BwtHuffman {
    fn name(&self) -> &'static str {
        "bwt+mtf+huffman"
    }
    fn encode(&self, data: &[u8]) -> Vec<u8> {
        let (transformed, primary) = bwt::forward(data);
        let mtf = bwt::mtf_forward(&transformed);
        // Zero-run RLE before Huffman (bzip2's trick): Huffman alone has a
        // 1-bit/symbol floor, so long MTF zero runs need collapsing first.
        let collapsed = rle::encode(&mtf);
        let mut out = Vec::new();
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(primary as u32).to_le_bytes());
        out.extend_from_slice(&huffman::encode(&collapsed));
        out
    }
    fn decode(&self, input: &[u8]) -> Result<Vec<u8>> {
        if input.len() < 8 {
            return Err(CodecError::Invalid("bwt header truncated"));
        }
        let orig_len = u32::from_le_bytes(input[0..4].try_into().unwrap()) as usize;
        let primary = u32::from_le_bytes(input[4..8].try_into().unwrap()) as usize;
        if orig_len > MAX_LEN {
            return Err(CodecError::TooLong);
        }
        let collapsed = huffman::decode(&input[8..])?;
        let mtf = rle::decode(&collapsed)?;
        if mtf.len() != orig_len {
            return Err(CodecError::Invalid("bwt length mismatch"));
        }
        let transformed = bwt::mtf_inverse(&mtf);
        bwt::inverse(&transformed, primary)
    }
}

/// Every built-in transform, for ranking.
pub fn all_codecs() -> Vec<Box<dyn Codec>> {
    vec![
        Box::new(Store),
        Box::new(Huffman),
        Box::new(Rle),
        Box::new(Lz77),
        Box::new(BwtHuffman),
    ]
}

/// One transform priced against the budget. All bit figures are *total*
/// (header included) — a transform does not get to hide its table.
#[derive(Debug, Clone)]
pub struct Report {
    pub codec: &'static str,
    pub input_len: usize,
    pub output_len: usize,
    /// Order-0 entropy `H0`, bits/symbol.
    pub h0: f64,
    /// Order-1 conditional entropy `H1`, bits/symbol.
    pub h1: f64,
    /// Measured spend `L = 8 * output_len / input_len`, bits/symbol.
    pub bits_per_symbol: f64,
    /// Redundancy `R0 = L - H0`. Negative means the transform exploited
    /// order the order-0 budget cannot see.
    pub redundancy0: f64,
    /// Redundancy `R1 = L - H1`, priced against the conditioned budget.
    pub redundancy1: f64,
    /// `output_len / input_len`.
    pub ratio: f64,
}

/// Price one codec on one input.
pub fn report(codec: &dyn Codec, data: &[u8]) -> Report {
    let encoded = codec.encode(data);
    let h0 = entropy::shannon_data(data);
    let h1 = entropy::conditional_data(data);
    let l = if data.is_empty() {
        0.0
    } else {
        8.0 * encoded.len() as f64 / data.len() as f64
    };
    Report {
        codec: codec.name(),
        input_len: data.len(),
        output_len: encoded.len(),
        h0,
        h1,
        bits_per_symbol: l,
        redundancy0: l - h0,
        redundancy1: l - h1,
        ratio: if data.is_empty() {
            0.0
        } else {
            encoded.len() as f64 / data.len() as f64
        },
    }
}

/// Rank every built-in transform on `data`, cheapest spend first — the
/// unasked question, answered per dataset: which transform buys the most
/// per bit against the budget?
pub fn rank(data: &[u8]) -> Vec<Report> {
    let mut reports: Vec<Report> = all_codecs()
        .iter()
        .map(|c| report(c.as_ref(), data))
        .collect();
    reports.sort_by_key(|r| r.output_len);
    reports
}

/// Lego stud: Kraft-sum deviation of a Huffman length table (0.0 = complete code).
pub fn max_constraint_error(lengths: &[u8; 256]) -> f64 {
    (huffman::kraft_sum(lengths) - 1.0).abs()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn datasets() -> Vec<Vec<u8>> {
        let mut lcg = 0x1234_5678u32;
        let random: Vec<u8> = (0..4096)
            .map(|_| {
                lcg = lcg.wrapping_mul(1664525).wrapping_add(1013904223);
                (lcg >> 24) as u8
            })
            .collect();
        vec![
            Vec::new(),
            b"a".to_vec(),
            b"abracadabra".to_vec(),
            b"the quick brown fox jumps over the lazy dog ".repeat(40),
            vec![0u8; 1000],
            (0..=255u8).cycle().take(2560).collect(),
            random,
            b"mississippi river ".repeat(100),
        ]
    }

    #[test]
    fn roundtrip_every_codec_every_dataset() {
        for data in datasets() {
            for codec in all_codecs() {
                let encoded = codec.encode(&data);
                assert_eq!(
                    codec.decode(&encoded).unwrap(),
                    data,
                    "{} failed on {} bytes",
                    codec.name(),
                    data.len()
                );
            }
        }
    }

    #[test]
    fn entropy_known_values() {
        assert!((entropy::shannon_probs(&[0.25; 4]) - 2.0).abs() < 1e-12);
        assert!((entropy::shannon_probs(&[1.0]) - 0.0).abs() < 1e-12);
        assert!(entropy::shannon_probs(&[]).is_nan());
        assert!(entropy::shannon_probs(&[0.5, 0.6]).is_nan());
        // Uniform over all 256 bytes is exactly 8 bits.
        let uniform: Vec<u8> = (0..=255u8).collect();
        assert!((entropy::shannon_data(&uniform) - 8.0).abs() < 1e-12);
        assert!((entropy::renyi_probs(&[0.25; 4], 2.0) - 2.0).abs() < 1e-12);
        assert!((entropy::tsallis_probs(&[0.5, 0.5], 2.0) - 0.5).abs() < 1e-12);
        // KL of a distribution against itself is zero; mismatched model pays.
        assert!(entropy::kl_probs(&[0.5, 0.5], &[0.5, 0.5]).abs() < 1e-12);
        assert!(entropy::kl_probs(&[0.9, 0.1], &[0.5, 0.5]) > 0.5);
    }

    #[test]
    fn huffman_classic_lengths_and_budget() {
        // CLRS example: a45 b13 c12 d16 e9 f5 -> lengths 1,3,3,3,4,4, L=2.24
        let mut data = Vec::new();
        for (s, n) in [
            (b'a', 45),
            (b'b', 13),
            (b'c', 12),
            (b'd', 16),
            (b'e', 9),
            (b'f', 5),
        ] {
            data.extend(std::iter::repeat_n(s, n));
        }
        let freq = entropy::counts(&data);
        let lengths = huffman::code_lengths(&freq);
        assert_eq!(lengths[b'a' as usize], 1);
        assert_eq!(lengths[b'e' as usize], 4);
        assert_eq!(lengths[b'f' as usize], 4);
        assert!((huffman::kraft_sum(&lengths) - 1.0).abs() < 1e-12);
        let (h, l, r) = huffman::budget(&data);
        assert!((l - 2.24).abs() < 1e-12, "L={l}");
        assert!(h <= l && l < h + 1.0, "H={h} L={l}");
        assert!((r - (l - h)).abs() < 1e-12 && (0.0..1.0).contains(&r));
    }

    #[test]
    fn huffman_budget_holds_on_all_datasets() {
        for data in datasets() {
            if data.is_empty() {
                continue;
            }
            let (h, l, r) = huffman::budget(&data);
            assert!(
                (-1e-12..=1.0).contains(&r),
                "R={r} H={h} L={l} n={}",
                data.len()
            );
        }
    }

    #[test]
    fn conditional_entropy_below_order0_on_text() {
        let text = b"the quick brown fox jumps over the lazy dog ".repeat(40);
        let h0 = entropy::shannon_data(&text);
        let h1 = entropy::conditional_data(&text);
        assert!(h1 < h0, "H1={h1} H0={h0}");
        // A pure run: both budgets are zero.
        assert_eq!(entropy::conditional_data(&[7u8; 100]), 0.0);
    }

    #[test]
    fn ranking_prices_every_transform() {
        let text = b"mississippi river ".repeat(100);
        let reports = rank(&text);
        assert_eq!(reports.len(), 5);
        // Sorted by spend; store is never cheapest on compressible text.
        assert!(reports
            .windows(2)
            .all(|w| w[0].output_len <= w[1].output_len));
        assert_ne!(reports[0].codec, "store");
        // Order-exploiting transforms spend below the order-0 budget.
        assert!(reports[0].redundancy0 < 0.0, "{:?}", reports[0]);
        for r in &reports {
            assert!((r.redundancy0 - (r.bits_per_symbol - r.h0)).abs() < 1e-12);
            assert!((r.redundancy1 - (r.bits_per_symbol - r.h1)).abs() < 1e-12);
        }
    }

    #[test]
    fn decoders_refuse_damage() {
        assert!(Huffman.decode(&[1, 2, 3]).is_err());
        assert!(Huffman.decode(&huffman::encode(b"hello")[..5]).is_err());
        assert!(Rle.decode(&[200]).is_err());
        assert!(Lz77.decode(&[1, 5]).is_err());
        assert!(Lz77.decode(&[3, 0, 0, 0, 1, 5, 0, 3, 0]).is_err()); // match dist beyond output
        assert!(BwtHuffman.decode(&[0, 0]).is_err());
        // Kraft-violating table: three symbols of length 1.
        let mut bad = Vec::new();
        bad.extend_from_slice(&3u32.to_le_bytes());
        bad.extend_from_slice(&3u16.to_le_bytes());
        bad.extend_from_slice(&[b'a', 1, b'b', 1, b'c', 1, 0]);
        assert!(Huffman.decode(&bad).is_err());
    }

    #[test]
    fn bwt_banana() {
        let (t, primary) = bwt::forward(b"banana");
        assert_eq!(bwt::inverse(&t, primary).unwrap(), b"banana");
        let mtf = bwt::mtf_forward(&t);
        assert_eq!(bwt::mtf_inverse(&mtf), t);
    }
}
