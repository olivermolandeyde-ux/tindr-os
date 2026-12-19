// SPDX-License-Identifier: Apache-2.0
//! Host tests and deterministic fuzzing for the package parser (M14 T1).

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use crate::manifest::{
    MAX_MANIFEST, MAX_NAME, MAX_PATH, MAX_PERMISSION_ENTRIES, Permissions, Version, parse_device,
    valid_entry, valid_file_path, valid_identifier, valid_name,
};
use crate::{
    Error, HEADER_LEN, MAGIC, MAX_ELF, Manifest, Package, RootKey, SIGNATURE_LEN, TEST_KEY_ID,
    TEST_ROOT_KEY, TEST_ROOTS, assemble, header_bytes, hex_digest, parse_hex_digest,
    render_manifest, sha256, sign_package, signing_message, verify, verify_signature,
};

const ELF: &[u8] = b"\x7fELF-zelqa-test-program";

fn manifest_for(elf: &[u8], extra: &[&str]) -> String {
    let digest = sha256(elf);
    render_manifest("zelqa.notes", "1.4.2", "bin/notes.elf", &digest, extra)
}

fn good_package() -> Vec<u8> {
    let manifest = manifest_for(
        ELF,
        &[
            "perm.file.read = /home/oliver/notes",
            "perm.file.write = /home/oliver/notes/todo.txt",
            "perm.net = tcp",
            "perm.device = 1af4:1050",
            "perm.registry = files",
            "perm.gate = notes-editor",
        ],
    );
    assemble(TEST_KEY_ID, &manifest, ELF, [0x5a; SIGNATURE_LEN]).expect("valid package")
}

#[test]
fn sha256_matches_known_vectors_and_hex_round_trips() {
    assert_eq!(
        hex_digest(&sha256(b"")),
        *b"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        hex_digest(&sha256(b"abc")),
        *b"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    let d = sha256(ELF);
    let hex = hex_digest(&d);
    let text = core::str::from_utf8(&hex).unwrap();
    assert_eq!(parse_hex_digest(text), Some(d));
    assert_eq!(parse_hex_digest(&text.to_uppercase()), None);
    assert_eq!(parse_hex_digest(&text[..63]), None);
    assert_eq!(parse_hex_digest(""), None);
    assert!(parse_hex_digest(&"g".repeat(64)).is_none());
}

#[test]
fn parses_a_valid_package_and_all_manifest_fields() {
    let bytes = good_package();
    let pkg = Package::parse(&bytes).expect("valid package");
    assert_eq!(pkg.key_id, TEST_KEY_ID);
    assert_eq!(pkg.signature, [0x5a; SIGNATURE_LEN]);
    assert_eq!(pkg.elf, ELF);
    assert_eq!(pkg.elf_sha256, sha256(ELF));
    assert_eq!(pkg.manifest.name, "zelqa.notes");
    assert_eq!(
        pkg.manifest.version,
        Version {
            major: 1,
            minor: 4,
            patch: 2
        }
    );
    assert_eq!(pkg.manifest.entry, "bin/notes.elf");
    assert_eq!(pkg.manifest.elf_sha256, sha256(ELF));
    let perms = &pkg.manifest.permissions;
    assert_eq!(perms.file_read, vec!["/home/oliver/notes"]);
    assert_eq!(perms.file_write, vec!["/home/oliver/notes/todo.txt"]);
    assert!(perms.tcp);
    assert!(!perms.udp);
    assert_eq!(perms.devices, vec![(0x1af4, 0x1050)]);
    assert_eq!(perms.registry, vec!["files"]);
    assert_eq!(perms.gates, vec!["notes-editor"]);
    assert_eq!(perms.total(), 6);
    assert!(!perms.is_empty());
    // Reparse is deterministic and equal.
    assert_eq!(Package::parse(&bytes).unwrap(), pkg);
    // The signing message starts with the domain and embeds the exact header + manifest.
    let msg = pkg.signing_message().unwrap();
    let domain_len = crate::SIGNING_DOMAIN.len();
    assert_eq!(&msg[..domain_len], crate::SIGNING_DOMAIN);
    let hdr = &msg[domain_len..domain_len + HEADER_LEN];
    assert_eq!(
        hdr,
        &header_bytes(
            TEST_KEY_ID,
            pkg.manifest_bytes.len() as u32,
            ELF.len() as u32
        )
    );
    assert_eq!(&msg[domain_len + HEADER_LEN..], pkg.manifest_bytes);
}

#[test]
fn empty_permissions_parse_as_empty() {
    let manifest = manifest_for(ELF, &[]);
    let repo = assemble(TEST_KEY_ID, &manifest, ELF, [0; SIGNATURE_LEN]).unwrap();
    let pkg = Package::parse(&repo).unwrap();
    assert!(pkg.manifest.permissions.is_empty());
    assert_eq!(pkg.manifest.permissions, Permissions::default());
}

#[test]
fn manifest_allows_comments_blank_lines_and_any_field_order() {
    let digest = hex_digest(&sha256(ELF));
    let digest = core::str::from_utf8(&digest).unwrap();
    let text = format!(
        "# leading comment\n\nperm.net = udp\nentry = app.elf\nsha256 = {digest}\n\nname = app\nversion = 0.0.1\n# trailing\n"
    );
    let pkg = assemble(TEST_KEY_ID, &text, ELF, [1; SIGNATURE_LEN]).unwrap();
    let parsed = Package::parse(&pkg).unwrap();
    assert_eq!(parsed.manifest.name, "app");
    assert!(parsed.manifest.permissions.udp);
    assert!(!parsed.manifest.permissions.tcp);
}

#[test]
fn container_header_errors_are_distinct() {
    let good = good_package();
    assert_eq!(Package::parse(&[]), Err(Error::TooShort));
    assert_eq!(
        Package::parse(&good[..HEADER_LEN - 1]),
        Err(Error::TooShort)
    );

    let mut b = good.clone();
    b[0] = b'X';
    assert_eq!(Package::parse(&b), Err(Error::BadMagic));

    let mut b = good.clone();
    b[8..12].copy_from_slice(&2u32.to_le_bytes());
    assert_eq!(Package::parse(&b), Err(Error::BadVersion));

    let mut b = good.clone();
    b[12] = 1;
    assert_eq!(Package::parse(&b), Err(Error::BadFlags));

    let mut b = good.clone();
    b[16..20].copy_from_slice(&0u32.to_le_bytes());
    assert_eq!(Package::parse(&b), Err(Error::BadKeyId));

    let mut b = good.clone();
    b[20..24].copy_from_slice(&0u32.to_le_bytes());
    assert_eq!(Package::parse(&b), Err(Error::ManifestEmpty));

    let mut b = good.clone();
    b[20..24].copy_from_slice(&((MAX_MANIFEST + 1) as u32).to_le_bytes());
    assert_eq!(Package::parse(&b), Err(Error::ManifestTooLarge));

    let mut b = good.clone();
    b[24..28].copy_from_slice(&0u32.to_le_bytes());
    assert_eq!(Package::parse(&b), Err(Error::ElfEmpty));

    let mut b = good.clone();
    b[24..28].copy_from_slice(&((MAX_ELF + 1) as u32).to_le_bytes());
    assert_eq!(Package::parse(&b), Err(Error::ElfTooLarge));

    let mut b = good.clone();
    b[28..32].copy_from_slice(&63u32.to_le_bytes());
    assert_eq!(Package::parse(&b), Err(Error::BadSignatureLength));

    let mut b = good.clone();
    b[35] = 1;
    assert_eq!(Package::parse(&b), Err(Error::BadReserved));

    assert_eq!(
        Package::parse(&good[..good.len() - 1]),
        Err(Error::Truncated)
    );
    let mut b = good.clone();
    b.push(0);
    assert_eq!(Package::parse(&b), Err(Error::TrailingData));

    let mut b = good;
    let elf_pos = b.len() - ELF.len();
    b[elf_pos] ^= 0xff;
    assert_eq!(Package::parse(&b), Err(Error::ElfHashMismatch));
}

#[test]
fn manifest_syntax_errors_are_distinct() {
    assert_eq!(Manifest::parse_bytes(b""), Err(Error::ManifestEmpty));
    assert_eq!(
        Manifest::parse_bytes(&vec![b'#'; MAX_MANIFEST + 1]),
        Err(Error::ManifestTooLarge)
    );
    assert_eq!(
        Manifest::parse_bytes(b"name = a\r\n"),
        Err(Error::BadCharacter)
    );
    assert_eq!(
        Manifest::parse_bytes(b"name = a\0\n"),
        Err(Error::BadCharacter)
    );
    assert_eq!(Manifest::parse_bytes(b"name = \xff\n"), Err(Error::BadUtf8));
    assert_eq!(
        Manifest::parse_bytes(b"name = a\n"),
        Err(Error::MissingField)
    );
    assert_eq!(Manifest::parse_bytes(b"name=a\n"), Err(Error::BadLine));
    assert_eq!(
        Manifest::parse_bytes(b"name = a\nunknown = b\n"),
        Err(Error::UnknownKey)
    );
    assert_eq!(Manifest::parse_bytes(b"Name = a\n"), Err(Error::BadLine));
    assert_eq!(
        Manifest::parse_bytes(b"name = a\nname = b\n"),
        Err(Error::DuplicateKey)
    );
    assert_eq!(
        Manifest::parse_bytes(b"name =  a\n"),
        Err(Error::BadCharacter)
    );
}

trait ParseBytes {
    fn parse_bytes(bytes: &[u8]) -> Result<crate::Manifest<'static>, Error>;
}

impl ParseBytes for crate::Manifest<'static> {
    fn parse_bytes(bytes: &[u8]) -> Result<crate::Manifest<'static>, Error> {
        // Tests only pass short literals; leak the bytes so the lifetime fits.
        let leaked: &'static [u8] = Vec::leak(bytes.to_vec());
        crate::Manifest::parse(leaked)
    }
}

#[test]
fn field_value_validation() {
    assert!(valid_name("app"));
    assert!(valid_name("zelqa.notes-2"));
    assert!(valid_name("a"));
    assert!(!valid_name(""));
    assert!(!valid_name("App"));
    assert!(!valid_name("-app"));
    assert!(!valid_name("app-"));
    assert!(!valid_name("app..x"));
    assert!(!valid_name("app/x"));
    assert!(!valid_name(&"a".repeat(MAX_NAME + 1)));
    assert!(valid_name(&"a".repeat(MAX_NAME)));

    assert!(valid_identifier("hello"));
    assert!(!valid_identifier(&"a".repeat(49)));

    assert!(valid_entry("bin/app.elf"));
    assert!(valid_entry("app.elf"));
    assert!(!valid_entry(""));
    assert!(!valid_entry("/bin/app"));
    assert!(!valid_entry("bin/"));
    assert!(!valid_entry("bin//app"));
    assert!(!valid_entry("bin/./app"));
    assert!(!valid_entry("bin/../app"));
    assert!(!valid_entry("bin\\app"));
    assert!(!valid_entry(&"a".repeat(65)));
    assert!(valid_entry(&"a".repeat(64)));

    assert!(valid_file_path("/notes"));
    assert!(valid_file_path("/home/oliver/æøå.txt"));
    assert!(!valid_file_path("/"));
    assert!(!valid_file_path("notes"));
    assert!(!valid_file_path("/notes/"));
    assert!(!valid_file_path("/a//b"));
    assert!(!valid_file_path("/a/./b"));
    assert!(!valid_file_path("/a/../b"));
    assert!(!valid_file_path("/a\\b"));
    assert!(!valid_file_path("/a\x01b"));
    assert!(!valid_file_path(&format!("/{}", "a".repeat(MAX_PATH))));
    assert!(valid_file_path(&format!("/{}", "a".repeat(MAX_PATH - 1))));

    assert_eq!(
        Version::parse("0.0.0"),
        Some(Version {
            major: 0,
            minor: 0,
            patch: 0
        })
    );
    assert_eq!(
        Version::parse("65535.1.20"),
        Some(Version {
            major: 65535,
            minor: 1,
            patch: 20
        })
    );
    assert_eq!(Version::parse("1.2"), None);
    assert_eq!(Version::parse("1.2.3.4"), None);
    assert_eq!(Version::parse("1.02.3"), None);
    assert_eq!(Version::parse("01.2.3"), None);
    assert_eq!(Version::parse("1.2.x"), None);
    assert_eq!(Version::parse("65536.0.0"), None);
    assert_eq!(Version::parse("1..3"), None);

    assert_eq!(parse_device("1af4:1050"), Some((0x1af4, 0x1050)));
    assert_eq!(parse_device("0000:ffff"), Some((0, 0xffff)));
    assert_eq!(parse_device("1AF4:1050"), None);
    assert_eq!(parse_device("1af4-1050"), None);
    assert_eq!(parse_device("1af4:105"), None);
    assert_eq!(parse_device("1af4:10500"), None);
}

fn manifest_with(extra: &str) -> String {
    let digest = hex_digest(&sha256(ELF));
    let digest = core::str::from_utf8(&digest).unwrap();
    format!("name = app\nversion = 1.0.0\nentry = app.elf\nsha256 = {digest}\n{extra}")
}

fn parse_manifest(text: &str) -> Result<(), Error> {
    let bytes: &'static [u8] = Vec::leak(text.as_bytes().to_vec());
    crate::Manifest::parse(bytes).map(|_| ())
}

#[test]
fn manifest_rejects_bad_values_with_specific_errors() {
    let cases: &[(&str, Error)] = &[
        ("name = App\n", Error::BadName),
        ("version = 1.2\n", Error::BadVersionString),
        ("entry = /abs.elf\n", Error::BadEntry),
        ("sha256 = ABCD\n", Error::BadSha256),
        ("perm.file.read = relative\n", Error::BadPath),
        ("perm.file.write = /a/../b\n", Error::BadPath),
        ("perm.net = sctp\n", Error::BadNet),
        ("perm.device = 1af4-1050\n", Error::BadDevice),
        ("perm.registry = Bad\n", Error::BadIdentifier),
        ("perm.gate = Bad\n", Error::BadIdentifier),
        (
            "perm.file.read = /a\nperm.file.read = /a\n",
            Error::DuplicatePermission,
        ),
        (
            "perm.net = tcp\nperm.net = tcp\n",
            Error::DuplicatePermission,
        ),
        (
            "perm.device = 1af4:1050\nperm.device = 1af4:1050\n",
            Error::DuplicatePermission,
        ),
        (
            "perm.registry = files\nperm.registry = files\n",
            Error::DuplicatePermission,
        ),
        (
            "perm.gate = files\nperm.gate = files\n",
            Error::DuplicatePermission,
        ),
        ("unknown.key = 1\n", Error::UnknownKey),
    ];
    for (extra, want) in cases {
        // Duplicate checks need the base keys, so append the extra lines to a
        // valid manifest except when testing a base key itself.
        let text = if extra.contains("perm.") || extra.starts_with("unknown") {
            manifest_with(extra)
        } else {
            let digest = hex_digest(&sha256(ELF));
            let digest = core::str::from_utf8(&digest).unwrap();
            match *want {
                Error::BadName => {
                    format!("name = App\nversion = 1.0.0\nentry = app.elf\nsha256 = {digest}\n")
                }
                Error::BadVersionString => {
                    format!("name = app\nversion = 1.2\nentry = app.elf\nsha256 = {digest}\n")
                }
                Error::BadEntry => {
                    format!("name = app\nversion = 1.0.0\nentry = /abs.elf\nsha256 = {digest}\n")
                }
                _ => String::from("name = app\nversion = 1.0.0\nentry = app.elf\nsha256 = ABCD\n"),
            }
        };
        assert_eq!(parse_manifest(&text), Err(*want), "case {extra:?}");
    }
}

#[test]
fn permission_limits_are_enforced() {
    let mut extra = String::new();
    for i in 0..MAX_PERMISSION_ENTRIES {
        extra.push_str(&format!("perm.file.read = /f{i}\n"));
    }
    assert_eq!(parse_manifest(&manifest_with(&extra)), Ok(()));
    // One more distinct path is over the per-list limit.
    extra.push_str(&format!("perm.file.read = /f{MAX_PERMISSION_ENTRIES}\n"));
    assert_eq!(
        parse_manifest(&manifest_with(&extra)),
        Err(Error::TooManyPermissions)
    );

    // Total cap across kinds.
    let mut extra = String::new();
    for i in 0..16 {
        extra.push_str(&format!("perm.device = 1af4:{i:04x}\n"));
    }
    assert_eq!(parse_manifest(&manifest_with(&extra)), Ok(()));
    extra.push_str("perm.net = udp\nperm.net = tcp\n");
    assert_eq!(parse_manifest(&manifest_with(&extra)), Ok(()));
    // 32 permission lines is the maximum; the 33rd is refused.
    let mut many = String::new();
    for i in 0..16 {
        many.push_str(&format!("perm.file.read = /r{i}\n"));
    }
    for i in 0..16 {
        many.push_str(&format!("perm.gate = g{i}\n"));
    }
    assert_eq!(parse_manifest(&manifest_with(&many)), Ok(()));
    many.push_str("perm.net = udp\n");
    assert_eq!(
        parse_manifest(&manifest_with(&many)),
        Err(Error::TooManyPermissions)
    );
}

#[test]
fn boundary_sizes_are_accepted_at_the_limit_and_refused_over_it() {
    let max_name = "a".repeat(MAX_NAME);
    let digest = hex_digest(&sha256(ELF));
    let digest = core::str::from_utf8(&digest).unwrap();
    let text =
        format!("name = {max_name}\nversion = 65535.65535.65535\nentry = a\nsha256 = {digest}\n");
    let bytes: &'static [u8] = Vec::leak(text.as_bytes().to_vec());
    assert!(crate::Manifest::parse(bytes).is_ok());
    // A manifest padded with comments to exactly 4096 bytes still parses.
    let mut padded = text.clone();
    padded.push('#');
    while padded.len() < MAX_MANIFEST {
        padded.push('x');
    }
    assert_eq!(padded.len(), MAX_MANIFEST);
    let bytes: &'static [u8] = Vec::leak(padded.as_bytes().to_vec());
    assert!(crate::Manifest::parse(bytes).is_ok());
}

#[test]
fn signing_message_validates_its_arguments() {
    let ok = signing_message(TEST_KEY_ID, 4, 1, b"abc\n").unwrap();
    assert!(ok.starts_with(crate::SIGNING_DOMAIN));
    assert_eq!(signing_message(0, 4, 1, b"abc\n"), Err(Error::BadKeyId));
    assert_eq!(signing_message(1, 0, 1, b""), Err(Error::ManifestEmpty));
    assert_eq!(signing_message(1, 3, 1, b"abc\n"), Err(Error::BadLine));
    assert_eq!(signing_message(1, 1, 0, b"a"), Err(Error::ElfEmpty));
    assert_eq!(
        signing_message(1, 1, (MAX_ELF + 1) as u32, b"a"),
        Err(Error::ElfTooLarge)
    );
    assert_eq!(
        signing_message(
            1,
            (MAX_MANIFEST + 1) as u32,
            1,
            &vec![b'a'; MAX_MANIFEST + 1]
        ),
        Err(Error::ManifestTooLarge)
    );
}

#[test]
fn assemble_refuses_inconsistent_manifest_or_oversized_elf() {
    // Wrong hash inside the manifest.
    let text = "name = app\nversion = 1.0.0\nentry = app.elf\nsha256 = 0000000000000000000000000000000000000000000000000000000000000000\n";
    assert_eq!(
        assemble(1, text, ELF, [0; SIGNATURE_LEN]),
        Err(Error::ElfHashMismatch)
    );
    let manifest = manifest_for(ELF, &[]);
    assert_eq!(
        assemble(0, &manifest, ELF, [0; SIGNATURE_LEN]),
        Err(Error::BadKeyId)
    );
    assert_eq!(
        assemble(1, &manifest, &[], [0; SIGNATURE_LEN]),
        Err(Error::ElfEmpty)
    );
    assert_eq!(
        assemble(1, &manifest, &vec![0u8; MAX_ELF + 1], [0; SIGNATURE_LEN]),
        Err(Error::ElfTooLarge)
    );
}

/// Deterministic xorshift for reproducible fuzzing on the host.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn byte(&mut self) -> u8 {
        (self.next() >> 24) as u8
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() as usize) % n
    }
}

#[test]
fn fuzz_mutated_packages_never_panic_and_keep_invariants() {
    let good = good_package();
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let mut accepted = 0usize;
    for round in 0..4000 {
        let mut bytes = good.clone();
        let mut action = round % 6;
        if action == 0 && bytes.len() > 4 {
            action = 1 + rng.below(4);
            bytes.truncate(1 + rng.below(bytes.len()));
        }
        match action {
            1 => {
                for _ in 0..1 + rng.below(4) {
                    let i = rng.below(bytes.len());
                    bytes[i] = rng.byte();
                }
            }
            2 if bytes.len() >= HEADER_LEN => {
                // Corrupt header fields with huge lengths.
                let i = rng.below(HEADER_LEN - 4);
                let v = (rng.next() as u32).to_le_bytes();
                bytes[i..i + 4].copy_from_slice(&v);
            }
            2 => {
                bytes.truncate(HEADER_LEN - 1);
            }
            3 => {
                // Flip bits only in the manifest area.
                let mstart = HEADER_LEN + SIGNATURE_LEN;
                let mend = (mstart + 200).min(bytes.len());
                if mend > mstart {
                    let i = mstart + rng.below(mend - mstart);
                    bytes[i] ^= 1 << rng.below(8);
                }
            }
            4 => {
                // Replace the whole buffer with random noise, sometimes with a valid magic.
                let len = rng.below(300);
                bytes.clear();
                if rng.below(2) == 0 {
                    bytes.extend_from_slice(MAGIC);
                }
                for _ in 0..len {
                    bytes.push(rng.byte());
                }
            }
            _ => {
                // Change the ELF payload.
                let i = bytes.len() - 1 - rng.below(ELF.len());
                bytes[i] = rng.byte();
            }
        }
        match Package::parse(&bytes) {
            Ok(pkg) => {
                accepted += 1;
                // Any accepted package must satisfy the format invariants.
                assert_eq!(&bytes[..8], MAGIC);
                assert_ne!(pkg.key_id, 0);
                assert_eq!(pkg.elf_sha256, sha256(pkg.elf));
                assert_eq!(pkg.manifest.elf_sha256, pkg.elf_sha256);
                assert!(pkg.manifest_bytes.len() <= MAX_MANIFEST);
                assert!(!pkg.elf.is_empty() && pkg.elf.len() <= MAX_ELF);
                assert!(pkg.manifest.permissions.total() <= 32);
                // Reparsing is deterministic.
                let again = Package::parse(&bytes).expect("reparse");
                assert_eq!(again, pkg);
            }
            Err(e) => {
                // Every error must have a non-empty message.
                assert!(!e.message().is_empty());
            }
        }
    }
    // Signature-only mutations keep parsing, so at least those were accepted.
    assert!(accepted > 0);
    // Signature bytes do not affect package parsing (they are checked in T2).
    let mut sig_only = good_package();
    for b in &mut sig_only[HEADER_LEN..HEADER_LEN + SIGNATURE_LEN] {
        *b ^= 0xa5;
    }
    assert!(Package::parse(&sig_only).is_ok());
}

#[test]
fn fuzz_random_manifests_never_panic() {
    let mut rng = Rng(0x1234_5678_9abc_def1);
    let tokens = [
        "name",
        "version",
        "entry",
        "sha256",
        "perm.file.read",
        "perm.file.write",
        "perm.net",
        "perm.device",
        "perm.registry",
        "perm.gate",
        " = ",
        "\n",
        "#",
        "/",
        ".",
        "..",
        "app",
        "1.2.3",
        "udp",
        "tcp",
        "1af4:1050",
        "0000",
        "=",
        " ",
        "\t",
        "\r",
        "é",
    ];
    for _ in 0..3000 {
        let mut text = String::new();
        let n = rng.below(40);
        for _ in 0..n {
            text.push_str(tokens[rng.below(tokens.len())]);
        }
        let bytes: &'static [u8] = Vec::leak(text.as_bytes().to_vec());
        match crate::Manifest::parse(bytes) {
            Ok(m) => {
                assert!(valid_name(m.name));
                assert!(valid_entry(m.entry));
                assert!(m.permissions.total() <= 32);
            }
            Err(e) => assert!(!e.message().is_empty()),
        }
    }
    // Random bytes directly into the manifest parser.
    for _ in 0..1000 {
        let len = rng.below(128);
        let mut bytes = Vec::with_capacity(len);
        for _ in 0..len {
            bytes.push(rng.byte());
        }
        let leaked: &'static [u8] = Vec::leak(bytes);
        let _ = crate::Manifest::parse(leaked);
    }
}

const TEST_SEED: &[u8; 32] = include_bytes!("../../../xtask/testdata/package-signing.key");

fn signed_good() -> Vec<u8> {
    let manifest = manifest_for(ELF, &["perm.net = tcp", "perm.gate = notes-editor"]);
    sign_package(TEST_KEY_ID, &manifest, ELF, TEST_SEED).expect("signed package")
}

#[test]
fn test_key_fixture_pair_matches() {
    let signing = ed25519_dalek::SigningKey::from_bytes(TEST_SEED);
    assert_eq!(signing.verifying_key().to_bytes(), TEST_ROOT_KEY);
    assert_eq!(TEST_ROOTS.len(), 1);
    assert_eq!(TEST_ROOTS[0].id, TEST_KEY_ID);
    assert_eq!(TEST_ROOTS[0].public, TEST_ROOT_KEY);
}

#[test]
fn signed_package_verifies_and_modified_signatures_fail() {
    let bytes = signed_good();
    let pkg = verify(&bytes, TEST_ROOTS).expect("signed package must verify");
    assert_eq!(pkg.manifest.name, "zelqa.notes");
    assert_eq!(verify_signature(&pkg, TEST_ROOTS), Ok(()));
    // A valid signature with the wrong key id is unsupported, not accepted.
    let mut other_id = bytes.clone();
    other_id[16..20].copy_from_slice(&2u32.to_le_bytes());
    // The header is signed, so changing the key id must fail either parsing or verification.
    assert!(verify(&other_id, TEST_ROOTS).is_err());
    // Flip one bit in every signature byte position sampled across the signature.
    for pos in [0usize, 1, 15, 31, 32, 47, 62, 63] {
        let mut bad = bytes.clone();
        bad[HEADER_LEN + pos] ^= 0x01;
        let pkg = Package::parse(&bad).expect("signature bytes do not affect parsing");
        assert_eq!(
            verify_signature(&pkg, TEST_ROOTS),
            Err(Error::SignatureInvalid),
            "flipped signature byte {pos} was accepted"
        );
    }
    // A different key with the same id must not verify.
    let wrong_seed = [0x42u8; 32];
    let manifest = manifest_for(ELF, &[]);
    let wrong = sign_package(TEST_KEY_ID, &manifest, ELF, &wrong_seed).unwrap();
    assert_eq!(
        verify(&wrong, TEST_ROOTS).err(),
        Some(Error::SignatureInvalid)
    );
}

#[test]
fn signature_covers_the_manifest_and_the_elf_hash() {
    let bytes = signed_good();
    let pkg = Package::parse(&bytes).unwrap();
    let old_sig = pkg.signature;
    // Change the ELF and update the manifest hash to match it, keeping the old
    // signature: parsing and the ELF hash check pass, signature verification fails.
    let other_elf = b"\x7fELF-other-program";
    let manifest = manifest_for(other_elf, &["perm.net = tcp", "perm.gate = notes-editor"]);
    let forged = assemble(TEST_KEY_ID, &manifest, other_elf, old_sig).unwrap();
    let parsed = Package::parse(&forged).expect("hash matches the modified manifest");
    assert_eq!(
        verify_signature(&parsed, TEST_ROOTS),
        Err(Error::SignatureInvalid)
    );
    // A manifest comment changes the signed bytes without changing fields.
    let manifest2 = format!("{}# extra comment\n", manifest_for(ELF, &[]));
    let forged = assemble(TEST_KEY_ID, &manifest2, ELF, old_sig).unwrap();
    let parsed = Package::parse(&forged).unwrap();
    assert_eq!(
        verify_signature(&parsed, TEST_ROOTS),
        Err(Error::SignatureInvalid)
    );
}

#[test]
fn unknown_key_ids_and_root_key_selection() {
    let manifest = manifest_for(ELF, &[]);
    let bytes = sign_package(7, &manifest, ELF, TEST_SEED).unwrap();
    let pkg = Package::parse(&bytes).unwrap();
    assert_eq!(
        verify_signature(&pkg, TEST_ROOTS),
        Err(Error::UnsupportedKey)
    );
    let roots = [
        RootKey {
            id: 7,
            public: TEST_ROOT_KEY,
        },
        RootKey {
            id: 8,
            public: [0u8; 32],
        },
    ];
    assert_eq!(verify_signature(&pkg, &roots), Ok(()));
    assert_eq!(verify_signature(&pkg, &[]), Err(Error::UnsupportedKey));
    // Wrong public key under the right id fails.
    let wrong_roots = [RootKey {
        id: 7,
        public: ed25519_dalek::SigningKey::from_bytes(&[9u8; 32])
            .verifying_key()
            .to_bytes(),
    }];
    assert_eq!(
        verify_signature(&pkg, &wrong_roots),
        Err(Error::SignatureInvalid)
    );
}

#[test]
fn fuzz_invalid_signatures_never_verify_or_panic() {
    let signed = signed_good();
    let mut rng = Rng(0xdead_beef_cafe_f00d);
    for i in 0..2000 {
        let mut bytes = signed.clone();
        let sig = &mut bytes[HEADER_LEN..HEADER_LEN + SIGNATURE_LEN];
        if i % 3 == 0 {
            // One random bit flip.
            let bit = rng.below(SIGNATURE_LEN * 8);
            sig[bit / 8] ^= 1 << (bit % 8);
        } else if i % 3 == 1 {
            // Fully random signature.
            for b in sig.iter_mut() {
                *b = rng.byte();
            }
        } else {
            // Every byte changed by a nonzero value.
            for b in sig.iter_mut() {
                *b ^= 1u8 << rng.below(8);
            }
        }
        assert_ne!(
            &bytes[HEADER_LEN..HEADER_LEN + SIGNATURE_LEN],
            &signed[HEADER_LEN..HEADER_LEN + SIGNATURE_LEN]
        );
        assert_eq!(
            verify(&bytes, TEST_ROOTS).err(),
            Some(Error::SignatureInvalid),
            "fuzz iteration {i} accepted an invalid signature"
        );
    }
    // Fuzz whole signed packages: any accepted package must also verify.
    let mut accepted = 0usize;
    for _ in 0..1500 {
        let mut bytes = signed.clone();
        let n = 1 + rng.below(4);
        for _ in 0..n {
            let i = rng.below(bytes.len());
            bytes[i] = rng.byte();
        }
        if bytes != signed
            && let Ok(pkg) = Package::parse(&bytes)
            && verify_signature(&pkg, TEST_ROOTS).is_ok()
        {
            accepted += 1;
        }
    }
    assert_eq!(accepted, 0, "random mutation produced a verifiable package");
}

#[allow(dead_code)]
fn _assert_types(_: &Manifest<'_>, _: &Permissions<'_>) {}
