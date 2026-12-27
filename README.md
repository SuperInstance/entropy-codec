# entropy-codec

Entropy is the budget; a codec is a transform that spends it.

Reinvented purpose-first from the ten narrow compression/entropy crates in
the SuperInstance estate
([synergy-brainstorming](https://github.com/SuperInstance/synergy-brainstorming)
COMBINATIONS.md #2): `bwt-compress`, `compress-huffman-rs`,
`compress-lz77-rs`, `compress-rle-rs`, `compression-algorithms`,
`huffman-entropy`, `ternary-compression`, `ternary-entropy`,
`terminal-entropy-harness`, `entropy-conservation`. Huffman alone was
implemented three times, plus a ternary variant. Here it is implemented
once. The originals stay published; they become parity tests, not separate
surfaces to maintain.

## The unasked question

Each narrow piece asked its own question: how do I encode this symbol
(Huffman ×3)? exploit repeats (LZ77)? runs (RLE)? context (BWT)? what is
the entropy (`huffman-entropy`, off to the side)? None asked: **what does
each transform spend, in bits, against the entropy budget — and which buys
the most per bit for this data?** That question lives in the negative space
between them, and it has an equation:

```text
H(X) ≤ L < H(X) + 1     Huffman spends within a bit of the budget
R = L − H(X)            redundancy: what any transform overspends
```

So this crate is not a pile of codecs. It is one budget, one bitstream,
interchangeable transforms, and one accounting that prices every transform
in the same currency — measured redundancy, header included. A transform
that exploits order (LZ77, BWT) can spend *below* the order-0 budget `H0`;
that is the sign the budget was conditioned on too little, so reports also
price against the order-1 conditional entropy `H1 = H(X_t | X_{t−1})`.

## Use

```toml
[dependencies]
entropy-codec = "0.1"
```

```rust
use entropy_codec::{rank, Huffman, Codec};

let data = b"abracadabra abracadabra abracadabra";
for r in rank(data) {
    println!("{:15} L={:.3} H0={:.3} R0={:+.3} R1={:+.3}",
             r.codec, r.bits_per_symbol, r.h0, r.redundancy0, r.redundancy1);
}
assert_eq!(Huffman.decode(&Huffman.encode(data)).unwrap(), data);
```

Transforms: `Store` (identity baseline, `R0 = 8 − H0` — what every other
transform must beat), `Huffman` (canonical, deterministic tie-breaks),
`Rle` (PackBits), `Lz77` (sliding window, hash-chain match finding),
`BwtHuffman` (BWT → MTF → Huffman). Entropy: Shannon (data/probs), Rényi,
Tsallis, cross-entropy, KL divergence (redundancy of a mismatched model),
order-1 conditional entropy. `huffman::budget(data)` returns `(H, L, R)`
directly.

## Parity, not faith

`tests/parity.rs` dev-depends on the three Huffman originals and pins, on
shared inputs: Shannon entropy identical to all three (1e-12), Rényi/Tsallis
identical to `huffman-entropy`, Huffman expected length `L` identical to
`compress-huffman-rs` (length multisets may differ under ties — on
`abracadabra` ours is `[1,2,3,4,4]`, theirs `[1,3,3,3,3]`, both spend
23 bits; `L` is the priced quantity), `L` identical to
`compression-algorithms`, and our lengths pass `huffman-entropy`'s Kraft
verifier. `H ≤ L < H + 1` is asserted on every dataset. Measured
proving-ground numbers (ProArt + Thor, identical checksums) are in
[docs/PROVING-GROUND.md](docs/PROVING-GROUND.md).

Zero dependencies. MIT. Decoders refuse damaged input and cap output at
64 MiB; no format carries a checksum — this core prices transforms, it is
not a container format.

## References

- Shannon, C. E. (1948). A mathematical theory of communication. *Bell
  System Technical Journal* 27(3), 379–423. (Entropy, redundancy.)
- Huffman, D. A. (1952). A method for the construction of minimum-redundancy
  codes. *Proc. IRE* 40(9), 1098–1101. (H ≤ L < H + 1.)
- Ziv, J. & Lempel, A. (1977). A universal algorithm for sequential data
  compression. *IEEE Trans. Information Theory* 23(3), 337–343. (LZ77.)
- Burrows, M. & Wheeler, D. J. (1994). A block-sorting lossless data
  compression algorithm. SRC Research Report 124. (BWT.)
- Cover, T. M. & Thomas, J. A. (2006). *Elements of Information Theory*,
  2nd ed. Wiley. (Rényi/Tsallis entropy, KL divergence, conditional entropy.)

## Not this? Look next

- Need bias-corrected entropy *estimation* from samples (Miller–Madow, jackknife, refusal when undersampled)? Use [entropy-estimators](https://github.com/SuperInstance/entropy-estimators). This crate computes H of given data/probabilities and prices codecs against it; it does not correct sampling bias.
- Need a production container format (checksums, streaming, dictionary persistence)? Not here: no format carries a checksum, decoders refuse damaged input and cap output at 64 MiB. This core prices transforms (Store/Huffman/Rle/Lz77/BwtHuffman); hosts own containers.
- Need arithmetic/range coding or ANS? Not implemented; Huffman redundancy R=L−H ∈ [0,1) is the priced quantity.

## Goes with

Recipe: data → `report`/`rank` prices every codec in bits against H → pick by redundancy R, not by habit → store the budget reading in [conservation-core](https://github.com/SuperInstance/conservation-core) if bits are a conserved budget. Upstream: [entropy-estimators](https://github.com/SuperInstance/entropy-estimators) `shannon_honest` supplies an honest H when data is a sample, refusing n<5·support instead of letting R be computed against fiction. `huffman::budget(data)` returns (H, L, R) directly.

## Help improve / expand

- Arithmetic coding behind the same `Codec` trait: done when parity tests assert its L against H on shared datasets and damaged-input refusal matches existing decoders.
- Order-1/context model pricing: state context definition; conditional entropy already exists as a reading.
- Any dataset where Huffman violates H ≤ L < H+1 falsifies the central claim — submit the bytes.

## Related

- [conservation-core](https://github.com/SuperInstance/conservation-core) — the budget/ledger core; entropy is one of its readings
