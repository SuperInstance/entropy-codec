// Compile-verified copy of the CONTRACT.md example.
fn main() {
    use entropy_codec::huffman::{decode, encode};
    let data = b"aaaabbbcc";
    let packed = encode(data);
    assert_eq!(decode(&packed).unwrap(), data);
}
