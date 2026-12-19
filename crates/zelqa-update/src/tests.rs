// SPDX-License-Identifier: Apache-2.0
//! Host tests and deterministic fuzzing for ZELSYS1 images (M15 T1).

use super::*;
use alloc::vec;
use alloc::vec::Vec;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
}

fn sample_image() -> Vec<u8> {
    let mut b = SystemBuilder::new(
        Version {
            major: 1,
            minor: 2,
            patch: 3,
        },
        42,
    )
    .unwrap();
    b.add("etc/version", b"zelqa 1.2.3\n").unwrap();
    b.add("bin/hello", b"hello").unwrap();
    b.add("share/blåbær.txt", "æøå".as_bytes()).unwrap();
    b.build().unwrap()
}

fn repair_header_crc(image: &mut [u8]) {
    let crc = compute_header_crc(&image[..HEADER_LEN]);
    image[100..104].copy_from_slice(&crc.to_le_bytes());
}

fn repair_payload(image: &mut [u8]) {
    let payload = &image[HEADER_LEN..];
    let crc = crc32(payload);
    let digest = sha256(payload);
    image[96..100].copy_from_slice(&crc.to_le_bytes());
    image[64..96].copy_from_slice(&digest);
    let total = image.len() as u64;
    image[104..112].copy_from_slice(&total.to_le_bytes());
    repair_header_crc(image);
}

#[test]
fn crc32_and_sha256_known_vectors() {
    assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
    assert_eq!(crc32(b""), 0);
    assert_eq!(
        sha256(b"abc"),
        [
            0xba, 0x78, 0x16, 0xbf, 0x8f, 0x01, 0xcf, 0xea, 0x41, 0x41, 0x40, 0xde, 0x5d, 0xae,
            0x22, 0x23, 0xb0, 0x03, 0x61, 0xa3, 0x96, 0x17, 0x7a, 0x9c, 0xb4, 0x10, 0xff, 0x61,
            0xf2, 0x00, 0x15, 0xad,
        ]
    );
}

#[test]
fn versions_parse_and_format_canonically() {
    let v = Version::parse("1.2.3").unwrap();
    assert_eq!(
        v,
        Version {
            major: 1,
            minor: 2,
            patch: 3
        }
    );
    assert_eq!(v.to_text(), "1.2.3");
    assert_eq!(Version::parse("0.0.0").unwrap().to_text(), "0.0.0");
    assert_eq!(
        Version::parse("65535.65535.65535").unwrap().to_text(),
        "65535.65535.65535"
    );
    for bad in [
        "",
        "1",
        "1.2",
        "1.2.3.4",
        "01.2.3",
        "1.02.3",
        "1.2.03",
        "+1.2.3",
        "1.2.-3",
        "65536.0.0",
        "1.2.3 ",
        "a.b.c",
    ] {
        assert_eq!(Version::parse(bad), Err(Error::BadVersionText), "{bad:?}");
    }
}

#[test]
fn build_parse_and_read_files() {
    let bytes = sample_image();
    let image = SystemImage::parse(&bytes).unwrap();
    assert_eq!(image.version_text(), "1.2.3");
    assert_eq!(
        image.version(),
        Version {
            major: 1,
            minor: 2,
            patch: 3
        }
    );
    assert_eq!(image.build_id(), 42);
    assert_eq!(image.file_count(), 3);
    assert_eq!(image.payload_sha256(), sha256(&bytes[HEADER_LEN..]));
    assert_eq!(image.payload_crc32(), crc32(&bytes[HEADER_LEN..]));
    let paths: Vec<&str> = (0..3).map(|i| image.file(i).unwrap().path).collect();
    assert_eq!(paths, ["bin/hello", "etc/version", "share/blåbær.txt"]);
    assert_eq!(image.read("bin/hello"), Some(b"hello".as_slice()));
    assert_eq!(image.read("etc/version"), Some(b"zelqa 1.2.3\n".as_slice()));
    assert_eq!(image.read("share/blåbær.txt"), Some("æøå".as_bytes()));
    assert!(image.read("missing").is_none());
    assert!(image.file(3).is_none());
    let f = image.find("share/blåbær.txt").unwrap();
    assert_eq!(f.sha256, sha256("æøå".as_bytes()));
}

#[test]
fn empty_files_are_allowed_and_order_is_sorted() {
    let mut b = SystemBuilder::new(
        Version {
            major: 0,
            minor: 0,
            patch: 0,
        },
        1,
    )
    .unwrap();
    b.add("z", b"").unwrap();
    b.add("a", b"").unwrap();
    let bytes = b.build().unwrap();
    let image = SystemImage::parse(&bytes).unwrap();
    assert_eq!(image.file(0).unwrap().path, "a");
    assert_eq!(image.file(1).unwrap().path, "z");
    assert_eq!(image.read("a"), Some(&[][..]));
    assert_eq!(image.read("z"), Some(&[][..]));
}

#[test]
fn builder_rejects_bad_paths_duplicates_and_empty_images() {
    let v = Version {
        major: 1,
        minor: 0,
        patch: 0,
    };
    assert_eq!(SystemBuilder::new(v, 0).unwrap_err(), Error::BadBuildId);
    assert_eq!(
        SystemBuilder::new(v, 1).unwrap().build().unwrap_err(),
        Error::NoFiles
    );
    let mut b = SystemBuilder::new(v, 1).unwrap();
    for bad in [
        "", "/a", "a/", "a//b", ".", "..", "a/./b", "a/../b", "a\\b", "a\0b", "a\nb",
    ] {
        assert!(matches!(
            b.add(bad, b"x"),
            Err(Error::BadPath | Error::BadPathLength)
        ));
    }
    let long = "a".repeat(MAX_PATH + 1);
    assert_eq!(b.add(&long, b"x"), Err(Error::BadPathLength));
    b.add("a", b"1").unwrap();
    assert_eq!(b.add("a", b"2"), Err(Error::DuplicateAdded));
}

#[test]
fn header_field_corruption_is_rejected() {
    let original = sample_image();
    let cases: &[(usize, Error)] = &[
        (0, Error::BadMagic),
        (8, Error::BadVersion),
        (12, Error::BadFlags),
        (16, Error::BadHeaderCrc),
        (20, Error::BadHeaderCrc),
        (24, Error::BadHeaderCrc),
        (32, Error::BadHeaderCrc),
        (64, Error::BadHeaderCrc),
        (96, Error::BadHeaderCrc),
        (100, Error::BadHeaderCrc),
        (104, Error::BadHeaderCrc),
        (112, Error::BadReserved),
        (255, Error::BadReserved),
    ];
    for &(at, expected) in cases {
        let mut img = original.clone();
        img[at] ^= 1;
        assert_eq!(SystemImage::parse(&img).unwrap_err(), expected, "byte {at}");
    }
}

#[test]
fn header_semantic_errors_with_repaired_crc() {
    let v = Version {
        major: 1,
        minor: 0,
        patch: 0,
    };
    let mut b = SystemBuilder::new(v, 7).unwrap();
    b.add("a", b"x").unwrap();
    let base = b.build().unwrap();

    let mutate = |f: &dyn Fn(&mut Vec<u8>)| {
        let mut img = base.clone();
        f(&mut img);
        repair_header_crc(&mut img);
        img
    };

    let img = mutate(&|i| i[8..12].copy_from_slice(&2u32.to_le_bytes()));
    assert_eq!(SystemImage::parse(&img).unwrap_err(), Error::BadVersion);
    let img = mutate(&|i| i[12..16].copy_from_slice(&1u32.to_le_bytes()));
    assert_eq!(SystemImage::parse(&img).unwrap_err(), Error::BadFlags);
    let img = mutate(&|i| i[16..20].copy_from_slice(&0u32.to_le_bytes()));
    assert_eq!(SystemImage::parse(&img).unwrap_err(), Error::NoFiles);
    let img = mutate(&|i| i[16..20].copy_from_slice(&(MAX_FILES as u32 + 1).to_le_bytes()));
    assert_eq!(SystemImage::parse(&img).unwrap_err(), Error::TooManyFiles);
    let img = mutate(&|i| i[20..24].copy_from_slice(&161u32.to_le_bytes()));
    assert_eq!(SystemImage::parse(&img).unwrap_err(), Error::BadTableLength);
    let img = mutate(&|i| i[24..32].copy_from_slice(&0u64.to_le_bytes()));
    assert_eq!(SystemImage::parse(&img).unwrap_err(), Error::BadBuildId);
    let img = mutate(&|i| {
        i[32..64].fill(0);
        i[32] = b'9';
    });
    assert_eq!(SystemImage::parse(&img).unwrap_err(), Error::BadVersionText);
    let img = mutate(&|i| {
        i[32..64].fill(0);
    });
    assert_eq!(SystemImage::parse(&img).unwrap_err(), Error::BadVersionText);
    let img = mutate(&|i| i[96..100].copy_from_slice(&0u32.to_le_bytes()));
    assert_eq!(SystemImage::parse(&img).unwrap_err(), Error::BadPayloadCrc);
    let img = mutate(&|i| i[64] ^= 1);
    assert_eq!(SystemImage::parse(&img).unwrap_err(), Error::BadPayloadHash);
    let img = mutate(&|i| {
        let total = i.len() as u64 + 9;
        i[104..112].copy_from_slice(&total.to_le_bytes());
    });
    assert_eq!(SystemImage::parse(&img).unwrap_err(), Error::Truncated);
    let img = mutate(&|i| {
        let total = i.len() as u64 - 1;
        i[104..112].copy_from_slice(&total.to_le_bytes());
    });
    assert_eq!(SystemImage::parse(&img).unwrap_err(), Error::TrailingData);
}

#[test]
fn payload_and_entry_corruption_is_rejected() {
    let original = sample_image();
    let mut img = original.clone();
    *img.last_mut().unwrap() ^= 1;
    assert_eq!(SystemImage::parse(&img).unwrap_err(), Error::BadPayloadCrc);

    let mut img = original.clone();
    img.push(0);
    assert_eq!(SystemImage::parse(&img).unwrap_err(), Error::TrailingData);
    assert_eq!(
        SystemImage::parse(&original[..HEADER_LEN - 1]).unwrap_err(),
        Error::TooShort
    );
    assert_eq!(
        SystemImage::parse(&original[..original.len() - 1]).unwrap_err(),
        Error::Truncated
    );

    let entry_base = HEADER_LEN;
    let cases: &[(usize, u8, Error)] = &[
        (0, 0, Error::BadPathLength),
        (0, 97, Error::BadPathLength),
        (2, 1, Error::BadEntryFlags),
        (4, 1, Error::BadEntryReserved),
        (8, 1, Error::BadOffset),
        (56, 1, Error::BadEntryReserved),
    ];
    for &(offset, value, expected) in cases {
        let mut img = original.clone();
        let at = entry_base + offset;
        if offset == 0 || offset == 2 {
            img[at..at + 2].copy_from_slice(&u16::from(value).to_le_bytes());
        } else if offset == 8 {
            img[at] ^= value;
        } else {
            img[at] = value;
        }
        repair_payload(&mut img);
        assert_eq!(
            SystemImage::parse(&img).unwrap_err(),
            expected,
            "entry offset {offset}"
        );
    }

    let mut img = original.clone();
    let entry = entry_base;
    let path_len = read_u16(&img, entry) as usize;
    img[entry + 64 + path_len] = 1;
    repair_payload(&mut img);
    assert_eq!(SystemImage::parse(&img).unwrap_err(), Error::BadPathPadding);

    let mut img = original.clone();
    img[entry + 64] = b'/';
    repair_payload(&mut img);
    assert_eq!(SystemImage::parse(&img).unwrap_err(), Error::BadPath);

    let mut img = original.clone();
    img[entry + 64..entry + 64 + 9].fill(0);
    img[entry + 64..entry + 66].copy_from_slice(b"..");
    img[entry..entry + 2].copy_from_slice(&2u16.to_le_bytes());
    repair_payload(&mut img);
    assert_eq!(SystemImage::parse(&img).unwrap_err(), Error::BadPath);

    let mut img = original.clone();
    img[entry + 24] ^= 1;
    repair_payload(&mut img);
    assert_eq!(SystemImage::parse(&img).unwrap_err(), Error::BadFileHash);

    let mut img = original.clone();
    let second = entry_base + ENTRY_LEN;
    img[second + 64..second + 64 + 96].fill(0);
    img[second + 64..second + 64 + 9].copy_from_slice(b"bin/hello");
    img[second..second + 2].copy_from_slice(&9u16.to_le_bytes());
    repair_payload(&mut img);
    assert_eq!(SystemImage::parse(&img).unwrap_err(), Error::DuplicatePath);

    let mut img = original.clone();
    img[entry + 64..entry + 64 + 9].copy_from_slice(b"zzzzzzzzz");
    img[entry..entry + 2].copy_from_slice(&9u16.to_le_bytes());
    repair_payload(&mut img);
    assert_eq!(SystemImage::parse(&img).unwrap_err(), Error::PathsNotSorted);

    let mut img = original.clone();
    let size = read_u64(&img, entry + 16);
    img[entry + 16..entry + 24].copy_from_slice(&(size - 1).to_le_bytes());
    repair_payload(&mut img);
    assert!(matches!(
        SystemImage::parse(&img).unwrap_err(),
        Error::BadOffset | Error::BadFileHash | Error::ImageTooLarge | Error::Truncated
    ));
}

#[test]
fn oversized_declarations_are_rejected_without_allocating() {
    let mut b = SystemBuilder::new(
        Version {
            major: 1,
            minor: 0,
            patch: 0,
        },
        1,
    )
    .unwrap();
    b.add("a", b"x").unwrap();
    let base = b.build().unwrap();

    let mut img = base.clone();
    img[HEADER_LEN + 16..HEADER_LEN + 24].copy_from_slice(&(MAX_FILE_SIZE + 1).to_le_bytes());
    repair_payload(&mut img);
    assert_eq!(SystemImage::parse(&img).unwrap_err(), Error::BadFileSize);

    let mut img = base.clone();
    let entry = HEADER_LEN;
    img[entry + 8..entry + 16].copy_from_slice(&u64::MAX.to_le_bytes());
    repair_payload(&mut img);
    assert!(matches!(
        SystemImage::parse(&img).unwrap_err(),
        Error::BadOffset | Error::BadFileSize | Error::Truncated
    ));
}

#[test]
fn deterministic_mutation_fuzz_never_panics() {
    let base = sample_image();
    let mut rng = Rng(0x5eed_1234_abcd_9876);
    let mut accepted = 0usize;
    for round in 0..4000 {
        let mut img = base.clone();
        match round % 4 {
            0 => {
                let idx = (rng.next() as usize) % img.len();
                img[idx] ^= 1 << (rng.next() % 8);
            }
            1 => {
                let len = (rng.next() as usize) % img.len();
                img.truncate(len);
            }
            2 => {
                let n = (rng.next() as usize) % 8 + 1;
                for _ in 0..n {
                    img.push(rng.next() as u8);
                }
            }
            _ => {
                let n = (rng.next() as usize) % 64;
                img.clear();
                for _ in 0..n {
                    img.push(rng.next() as u8);
                }
            }
        }
        if SystemImage::parse(&img).is_ok() {
            accepted += 1;
        }
    }
    assert_eq!(accepted, 0, "mutated images were accepted");
}

#[test]
fn deterministic_random_buffers_never_panic() {
    let mut rng = Rng(0x0123_4567_89ab_cdef);
    for _ in 0..3000 {
        let len = (rng.next() as usize) % 512;
        let mut buf = vec![0u8; len];
        for b in &mut buf {
            *b = rng.next() as u8;
        }
        if buf.len() >= 8 && rng.next().is_multiple_of(2) {
            buf[..8].copy_from_slice(MAGIC);
        }
        assert!(SystemImage::parse(&buf).is_err());
    }
}

#[test]
fn deterministic_path_fuzz_never_panics() {
    let mut rng = Rng(0xfeed_face_cafe_beef);
    let mut valid = 0usize;
    for _ in 0..2000 {
        let len = (rng.next() as usize) % 120;
        let mut bytes = Vec::with_capacity(len);
        for _ in 0..len {
            let choices = b"abcXYZ0123/._- \xc3\xa5\x00\\";
            bytes.push(choices[(rng.next() as usize) % choices.len()]);
        }
        let Ok(text) = core::str::from_utf8(&bytes) else {
            continue;
        };
        match validate_path(text) {
            Ok(()) => valid += 1,
            Err(Error::BadPath | Error::BadPathLength) => {}
            Err(e) => panic!("unexpected path error {e:?}"),
        }
    }
    // Some generated strings are valid paths; the point is that none panics.
    let _ = valid;
}

#[test]
fn builder_handles_many_files_and_reports_invalid_limit() {
    let mut b = SystemBuilder::new(
        Version {
            major: 2,
            minor: 0,
            patch: 1,
        },
        99,
    )
    .unwrap();
    assert_eq!(b.add("a/b", b"x"), Ok(()));
    assert_eq!(b.add("a/a", b"y"), Ok(()));
    let bytes = b.build().unwrap();
    let image = SystemImage::parse(&bytes).unwrap();
    assert_eq!(image.file(0).unwrap().path, "a/a");
    assert_eq!(image.file(1).unwrap().path, "a/b");
    assert_eq!(image.read("a/b"), Some(b"x".as_slice()));

    // A header with more files than MAX_FILES is rejected before table access.
    let mut img = bytes.clone();
    img[16..20].copy_from_slice(&(MAX_FILES as u32 + 1).to_le_bytes());
    repair_header_crc(&mut img);
    assert_eq!(SystemImage::parse(&img).unwrap_err(), Error::TooManyFiles);

    let mut two = SystemBuilder::new(
        Version {
            major: 1,
            minor: 0,
            patch: 0,
        },
        1,
    )
    .unwrap();
    two.add("a", &vec![0u8; 1024]).unwrap();
    two.add("b", &vec![0u8; 1024]).unwrap();
    let small = two.build().unwrap();
    assert_eq!(SystemImage::parse(&small).unwrap().file_count(), 2);
}
