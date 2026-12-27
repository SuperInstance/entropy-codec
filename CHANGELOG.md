# Changelog

## 0.1.0 — 2026-12-26

Initial release. Reinvention #2 from synergy-brainstorming COMBINATIONS.md:
entropy as budget, codecs as transforms ranked by measured redundancy
`R = L − H(X)`. One canonical Huffman (the estate had three), PackBits RLE,
LZ77, BWT→MTF→RLE→Huffman, store baseline; Shannon/Rényi/Tsallis/
cross-entropy/KL/order-1 conditional entropy; `Report`/`rank` accounting
against `H0` and `H1`. Parity tests against compress-huffman-rs,
compression-algorithms and huffman-entropy. Zero dependencies, MIT.
