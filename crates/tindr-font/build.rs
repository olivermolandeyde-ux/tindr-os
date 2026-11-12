// SPDX-License-Identifier: Apache-2.0
//! Compiles Tindr Sans strokes and Fjord Sans CFF outlines into integer tables.

#[path = "src/glyphs_parser.rs"]
mod glyphs_parser;
#[path = "src/otf_parser.rs"]
mod otf_parser;

fn main() {
    let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let out_dir = std::env::var("OUT_DIR").unwrap();
    let out = std::path::Path::new(&out_dir);

    let glyphs = manifest.join("../../design/font/tindr-sans.glyphs");
    println!("cargo:rerun-if-changed={}", glyphs.display());
    println!("cargo:rerun-if-changed=src/glyphs_parser.rs");
    let src = std::fs::read_to_string(&glyphs)
        .unwrap_or_else(|e| panic!("cannot read {}: {e}", glyphs.display()));
    let font =
        glyphs_parser::parse(&src).unwrap_or_else(|e| panic!("\n\ntindr-sans.glyphs: {e}\n\n"));
    std::fs::write(out.join("glyphs.rs"), glyphs_parser::generate(&font)).unwrap();

    println!("cargo:rerun-if-changed=src/otf_parser.rs");
    let dir = manifest.join("../../assets/fonts/fjord-sans");
    let faces: &[(&str, &str)] = &[
        ("thin", "FjordSans-Thin.otf"),
        ("regular", "FjordSans-Regular.otf"),
        ("bold", "FjordSans-Bold.otf"),
    ];
    let mut parsed = Vec::new();
    for &(name, file) in faces {
        let path = dir.join(file);
        println!("cargo:rerun-if-changed={}", path.display());
        let bytes =
            std::fs::read(&path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()));
        let font = otf_parser::parse(&bytes).unwrap_or_else(|e| panic!("\n\n{file}: {e}\n\n"));
        parsed.push((name, font));
    }
    let refs: Vec<(&str, &otf_parser::Font)> = parsed.iter().map(|(n, f)| (*n, f)).collect();
    std::fs::write(out.join("fjord.rs"), otf_parser::generate(&refs)).unwrap();
}
