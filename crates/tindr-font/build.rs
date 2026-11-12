// SPDX-License-Identifier: Apache-2.0
//! Compiles `design/font/tindr-sans.glyphs` into flattened stroke segments. The parser lives in
//! `src/glyphs_parser.rs` (unit tested on the host).

#[path = "src/glyphs_parser.rs"]
mod glyphs_parser;

fn main() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../design/font/tindr-sans.glyphs");
    println!("cargo:rerun-if-changed={}", path.display());
    println!("cargo:rerun-if-changed=src/glyphs_parser.rs");
    let src = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()));
    let font =
        glyphs_parser::parse(&src).unwrap_or_else(|e| panic!("\n\ntindr-sans.glyphs: {e}\n\n"));
    let out = std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("glyphs.rs");
    std::fs::write(out, glyphs_parser::generate(&font)).unwrap();
}
