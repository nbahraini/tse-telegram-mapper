//! The Vazirmatn font files are stored in this repository as base64 text
//! (`assets/*.ttf.b64`) so the repo stays text-only. On a fresh clone this
//! build script decodes them back to `assets/*.ttf` before compilation;
//! if the real `.ttf` files are already present it does nothing.

use std::path::Path;

fn decode_b64(input: &str) -> Vec<u8> {
    let mut vals: Vec<u8> = Vec::with_capacity(input.len());
    for c in input.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue, // whitespace and '=' padding
        };
        vals.push(v);
    }
    let mut out = Vec::with_capacity(vals.len() * 3 / 4);
    for chunk in vals.chunks(4) {
        if chunk.len() >= 2 {
            out.push((chunk[0] << 2) | (chunk[1] >> 4));
        }
        if chunk.len() >= 3 {
            out.push(((chunk[1] & 0xF) << 4) | (chunk[2] >> 2));
        }
        if chunk.len() == 4 {
            out.push(((chunk[2] & 0x3) << 6) | chunk[3]);
        }
    }
    out
}

fn ensure_font(b64_path: &str, ttf_path: &str) {
    println!("cargo:rerun-if-changed={}", b64_path);
    if Path::new(ttf_path).exists() {
        return;
    }
    let encoded = std::fs::read_to_string(b64_path)
        .unwrap_or_else(|e| panic!("cannot read {}: {}", b64_path, e));
    let bytes = decode_b64(&encoded);
    assert!(bytes.len() > 100_000, "decoded font is suspiciously small");
    std::fs::write(ttf_path, bytes)
        .unwrap_or_else(|e| panic!("cannot write {}: {}", ttf_path, e));
}

fn main() {
    ensure_font(
        "assets/Vazirmatn-Regular.ttf.b64",
        "assets/Vazirmatn-Regular.ttf",
    );
    ensure_font("assets/Vazirmatn-Bold.ttf.b64", "assets/Vazirmatn-Bold.ttf");
}
