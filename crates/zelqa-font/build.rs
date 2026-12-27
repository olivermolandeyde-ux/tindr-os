// SPDX-License-Identifier: Apache-2.0
//! Compiles ZELQA Sans strokes and the text faces' CFF outlines into integer tables.

#[path = "src/glyphs_parser.rs"]
mod glyphs_parser;
#[path = "src/otf_parser.rs"]
mod otf_parser;

fn main() {
    let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let out_dir = std::env::var("OUT_DIR").unwrap();
    let out = std::path::Path::new(&out_dir);

    let glyphs = manifest.join("../../design/font/zelqa-sans.glyphs");
    println!("cargo:rerun-if-changed={}", glyphs.display());
    println!("cargo:rerun-if-changed=src/glyphs_parser.rs");
    let src = std::fs::read_to_string(&glyphs)
        .unwrap_or_else(|e| panic!("cannot read {}: {e}", glyphs.display()));
    let font =
        glyphs_parser::parse(&src).unwrap_or_else(|e| panic!("\n\nzelqa-sans.glyphs: {e}\n\n"));
    std::fs::write(out.join("glyphs.rs"), glyphs_parser::generate(&font)).unwrap();

    println!("cargo:rerun-if-changed=src/otf_parser.rs");
    let dir = manifest.join("../../assets/fonts/fjord-sans");
    let faces: &[(&str, &str)] = &[
        ("thin", "FjordSans-Thin.otf"),
        ("regular", "FjordSans-Regular.otf"),
        ("bold", "FjordSans-Bold.otf"),
    ];
    compile(&dir, faces, &out.join("fjord.rs"));
    let serif: &[(&str, &str)] = &[
        ("regular", "SourceSerif4-Regular.otf"),
        ("bold", "SourceSerif4-Bold.otf"),
        ("italic", "SourceSerif4-Italic.otf"),
    ];
    let folder = manifest.join("../../assets/fonts/source-serif");
    compile(&folder, serif, &out.join("serif.rs"));
    let mono: &[(&str, &str)] = &[
        ("regular", "JetBrainsMono-Regular.otf"),
        ("bold", "JetBrainsMono-Bold.otf"),
    ];
    let folder = manifest.join("../../assets/fonts/jetbrains-mono");
    compile(&folder, mono, &out.join("mono.rs"));
    let inter: &[(&str, &str)] = &[
        ("regular", "Inter-Regular.otf"),
        ("bold", "Inter-Bold.otf"),
        ("heavy", "Inter-Heavy.otf"),
    ];
    let folder = manifest.join("../../assets/fonts/inter");
    compile(&folder, inter, &out.join("inter.rs"));
}

/// Turns the faces in `dir` into one file of outline tables.
fn compile(dir: &std::path::Path, faces: &[(&str, &str)], out: &std::path::Path) {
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
    std::fs::write(out, otf_parser::generate(&refs)).unwrap();
}
