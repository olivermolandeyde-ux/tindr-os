// SPDX-License-Identifier: Apache-2.0
//! Turns `design/tokens.toml` into Rust constants. The parser and all checks live in
//! `src/tokens_parser.rs`, which is also unit tested on the host.

#[path = "src/tokens_parser.rs"]
mod tokens_parser;

fn main() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../design/tokens.toml");
    println!("cargo:rerun-if-changed={}", path.display());
    println!("cargo:rerun-if-changed=src/tokens_parser.rs");
    let src = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()));
    let code = tokens_parser::parse(&src)
        .and_then(|doc| tokens_parser::generate(&doc))
        .unwrap_or_else(|e| panic!("\n\ndesign/tokens.toml: {e}\n\n"));
    let out = std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("tokens.rs");
    std::fs::write(out, code).unwrap();
}
