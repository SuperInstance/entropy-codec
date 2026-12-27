# Proving ground — entropy-codec 0.1.0

Measured 2026-12-26 (AKST), `CARGO_BUILD_JOBS=2`, sequential:
ProArt (WSL, x86_64, cargo 1.93.1) and Jetson AGX Thor (aarch64,
cargo 1.100.1). Reproduce: `cargo run --release --example proving_ground`
(deterministic fixed datasets; FNV-1a over every encoded byte).

| check | ProArt | Thor |
|---|---|---|
| tests (8 unit + 3 parity + 1 doctest) | 12 passed | 12 passed |
| clippy --all-targets -D warnings | clean | clean |
| fmt --check | clean | clean (after ProArt fmt) |
| proving checksum | `ede5e1aa77c4a2bb` | `ede5e1aa77c4a2bb` |

Parity (dev-dependencies on the originals, `tests/parity.rs`): Shannon
entropy identical to `compression-algorithms` 0.2.0,
`compress-huffman-rs` 0.2.1 and `huffman-entropy` 0.2.0 within 1e-12 on
six shared inputs; Rényi/Tsallis identical to `huffman-entropy`; Huffman
expected length `L` identical to `compress-huffman-rs` and
`compression-algorithms`; our code lengths pass `huffman-entropy`'s Kraft
verifier. Length multisets differ under ties (`abracadabra`: ours
`[1,2,3,4,4]`, compress-huffman-rs `[1,3,3,3,3]`, both 23 bits total) —
`L` is the priced quantity and it matches.

## Measured ranking (cheapest first; L/R in bits/symbol, header included)

```text
DATA text n=9000 H0=4.396648 H1=0.917288 huffman L=4.466667 R=0.070018
  bwt+mtf+huffman out=   151 L=0.1342 R0=-4.2624 R1=-0.7831 ratio=0.0168
  lz77            out=   202 L=0.1796 R0=-4.2171 R1=-0.7377 ratio=0.0224
  huffman         out=  5087 L=4.5218 R0=+0.1251 R1=+3.6045 ratio=0.5652
  store           out=  9000 L=8.0000 R0=+3.6034 R1=+7.0827 ratio=1.0000
  rle             out=  9071 L=8.0631 R0=+3.6665 R1=+7.1458 ratio=1.0079
DATA runs n=8192 H0=1.750000 H1=0.003160 huffman L=1.750000 R=0.000000
  bwt+mtf+huffman out=    60 L=0.0586 R0=-1.6914 R1=+0.0554 ratio=0.0073
  lz77            out=   141 L=0.1377 R0=-1.6123 R1=+0.1345 ratio=0.0172
  huffman         out=  1806 L=1.7637 R0=+0.0137 R1=+1.7605 ratio=0.2205
  rle             out=  2160 L=2.1094 R0=+0.3594 R1=+2.1062 ratio=1.0078
DATA uniform-cycle n=8192 H0=8.000000 H1=0.000000 huffman L=8.000000 R=0.000000
  lz77            out=   420 L=0.4102 R0=-7.5898 R1=+0.4102
  bwt+mtf+huffman out=   973 L=0.9502 R0=-7.0498
  store           out=  8192 L=8.0000 R0=+0.0000
DATA random n=8192 H0=7.972960 huffman L=7.994995 R=0.022036
  store           out=  8192 L=8.0000 R0=+0.0270   <- store wins; every
  rle             out=  8256 L=8.0625 R0=+0.0895      transform overspends
  huffman         out=  8705 L=8.5010 R0=+0.5280
  bwt+mtf+huffman out=  8773 L=8.5674 R0=+0.5944
  lz77            out=  9221 L=9.0049 R0=+1.0319
DATA mississippi n=7200 H0=2.747167 H1=1.089437 huffman L=2.777778 R=0.030611
  bwt+mtf+huffman out=    88 L=0.0978 R0=-2.6494 R1=-0.9917
  lz77            out=   140 L=0.1556 R0=-2.5916 R1=-0.9339
  huffman         out=  2522 L=2.8022 R0=+0.0551
```

Full six-dataset output (incl. skewed) is printed by the example.

## What the numbers say

- Huffman alone spends `R = L − H0` of 0.02–0.07 bits/symbol in theory,
  0.06–0.13 measured with its table header — inside the `H ≤ L < H+1`
  bound, far from its edge.
- Order-exploiting transforms spend *below* `H0` by 1.6–7.6 bits/symbol.
  Negative `R0` is the budget telling you it was conditioned on too
  little; `R1` (against order-1 conditional entropy) is the honest price,
  and even that goes negative on repetitive text because LZ77/BWT
  condition on more than one previous symbol.
- On random data every transform loses to `store`. The ranking says so
  instead of hiding it — that is the point of pricing in one currency.

## Deficits, named

- `H1` is a plug-in estimator: on sparse pair counts (random data,
  8192 pairs over 65536 cells) it reads 4.90 bits where the truth is
  ~8. `R1` on small/high-entropy inputs is biased; `R0` is not.
- RLE never wins a dataset here; it earns its place inside the BWT chain
  (zero-run collapsing), not standalone.
- No arithmetic/adaptive/ternary codec in 0.1.0 — the originals have them
  (`compression-algorithms` arithmetic, `huffman-entropy` adaptive,
  `ternary-compression`); they slot in as further `Codec` transforms
  priced by the same `Report` when wanted.
- No checksum in any format: damaged input can decode to wrong bytes.
  The narrow originals' `pack` formats detect damage; this core prices
  transforms and is not a container format.
- Huffman header (2 bytes/distinct symbol) makes short inputs grow;
  measured `L` includes it, theoretical `R` does not.
