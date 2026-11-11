// SPDX-License-Identifier: Apache-2.0
//! Validation of the ACPI Root System Description Pointer (ACPI 6.5, section 5.2.5).

/// Length of the ACPI 1.0 part of the RSDP covered by the first checksum.
pub const V1_LEN: usize = 20;
/// Length of the ACPI 2.0+ RSDP structure.
pub const V2_LEN: usize = 36;

/// Decoded, checksum-verified RSDP.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Rsdp {
    pub oem_id: [u8; 6],
    pub revision: u8,
    pub rsdt_address: u32,
    /// Present only for revision >= 2.
    pub xsdt_address: Option<u64>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RsdpError {
    TooShort,
    BadSignature,
    BadChecksum,
    BadExtendedChecksum,
    BadLength,
}

/// Largest RSDP length Tindr accepts. The structure is 36 bytes today; the `Length` field lets
/// future revisions grow, but anything beyond a page is treated as corrupt.
pub const MAX_LEN: usize = 4096;

/// How many bytes the RSDP occupies, read from the first 20 bytes (plus the `Length` field at
/// offset 20..24 for revision 2+, which callers may read only after this returns).
///
/// `head` must contain at least the 24 first bytes for revision 2+, or 20 for revision 0/1.
/// Returns `None` for a bad signature or a declared length outside `[36, MAX_LEN]`.
pub fn declared_len(head: &[u8]) -> Option<usize> {
    if head.len() < V1_LEN || &head[0..8] != b"RSD PTR " {
        return None;
    }
    if head[15] < 2 {
        return Some(V1_LEN);
    }
    let len_bytes = head.get(20..24)?;
    let len = u32::from_le_bytes([len_bytes[0], len_bytes[1], len_bytes[2], len_bytes[3]]) as usize;
    (V2_LEN..=MAX_LEN).contains(&len).then_some(len)
}

fn sum(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0u8, |a, &b| a.wrapping_add(b))
}

/// Parses and validates an RSDP from `bytes` (which may be longer than the structure).
pub fn parse(bytes: &[u8]) -> Result<Rsdp, RsdpError> {
    if bytes.len() < V1_LEN {
        return Err(RsdpError::TooShort);
    }
    if &bytes[0..8] != b"RSD PTR " {
        return Err(RsdpError::BadSignature);
    }
    if sum(&bytes[..V1_LEN]) != 0 {
        return Err(RsdpError::BadChecksum);
    }
    let mut oem_id = [0u8; 6];
    oem_id.copy_from_slice(&bytes[9..15]);
    let revision = bytes[15];
    let rsdt_address = u32::from_le_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let xsdt_address = if revision >= 2 {
        if bytes.len() < V2_LEN {
            return Err(RsdpError::TooShort);
        }
        let length = u32::from_le_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]) as usize;
        if length < V2_LEN || length > bytes.len() {
            return Err(RsdpError::BadLength);
        }
        if sum(&bytes[..length]) != 0 {
            return Err(RsdpError::BadExtendedChecksum);
        }
        let mut x = [0u8; 8];
        x.copy_from_slice(&bytes[24..32]);
        Some(u64::from_le_bytes(x))
    } else {
        None
    };
    Ok(Rsdp {
        oem_id,
        revision,
        rsdt_address,
        xsdt_address,
    })
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::vec::Vec;

    fn build(revision: u8, rsdt: u32, xsdt: u64) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(b"RSD PTR ");
        b.push(0); // checksum placeholder
        b.extend_from_slice(b"TINDR ");
        b.push(revision);
        b.extend_from_slice(&rsdt.to_le_bytes());
        b[8] = 0u8.wrapping_sub(sum(&b[..V1_LEN]));
        if revision >= 2 {
            b.extend_from_slice(&(V2_LEN as u32).to_le_bytes());
            b.extend_from_slice(&xsdt.to_le_bytes());
            b.push(0); // extended checksum placeholder (offset 32)
            b.extend_from_slice(&[0; 3]);
            b[32] = 0u8.wrapping_sub(sum(&b));
        }
        b
    }

    #[test]
    fn valid_v1_and_v2() {
        let v1 = parse(&build(0, 0x1234, 0)).unwrap();
        assert_eq!(v1.revision, 0);
        assert_eq!(v1.rsdt_address, 0x1234);
        assert_eq!(v1.xsdt_address, None);
        let v2 = parse(&build(2, 0x1000, 0x7FE1_4000)).unwrap();
        assert_eq!(&v2.oem_id, b"TINDR ");
        assert_eq!(v2.xsdt_address, Some(0x7FE1_4000));
    }

    #[test]
    fn declared_length() {
        assert_eq!(declared_len(&build(0, 1, 0)), Some(V1_LEN));
        let v2 = build(2, 1, 2);
        assert_eq!(declared_len(&v2), Some(V2_LEN));
        assert_eq!(declared_len(&v2[..V1_LEN]), None); // Length field not available
        // A longer (future) RSDP: Length = 40 with 4 extra bytes, checksums fixed up.
        let mut long = v2.clone();
        long[20..24].copy_from_slice(&40u32.to_le_bytes());
        long.extend_from_slice(&[0xAA; 4]);
        long[32] = 0;
        long[32] = 0u8.wrapping_sub(sum(&long));
        assert_eq!(declared_len(&long), Some(40));
        assert_eq!(parse(&long).unwrap().xsdt_address, Some(2));
        let mut huge = v2.clone();
        huge[20..24].copy_from_slice(&5000u32.to_le_bytes());
        assert_eq!(declared_len(&huge), None);
        let mut bad = v2;
        bad[0] = b'x';
        assert_eq!(declared_len(&bad), None);
    }

    #[test]
    fn rejects_corruption() {
        let good = build(2, 1, 2);
        let mut bad_sig = good.clone();
        bad_sig[0] = b'X';
        assert_eq!(parse(&bad_sig), Err(RsdpError::BadSignature));
        let mut bad_sum = good.clone();
        bad_sum[10] ^= 1;
        assert_eq!(parse(&bad_sum), Err(RsdpError::BadChecksum));
        let mut bad_ext = good.clone();
        bad_ext[30] ^= 1;
        assert_eq!(parse(&bad_ext), Err(RsdpError::BadExtendedChecksum));
        assert_eq!(parse(&good[..19]), Err(RsdpError::TooShort));
        assert_eq!(parse(&good[..30]), Err(RsdpError::TooShort));
    }

    /// Random mutations of a valid RSDP must never panic.
    #[test]
    fn fuzz_never_panics() {
        let mut rng = crate::memmap::tests::XorShift(0x0bad_5eed_1234_4321);
        let base = build(2, 0xABCD, 0x1_0000_0000);
        for _ in 0..5000 {
            let mut b = base.clone();
            let len = (rng.next() % 48) as usize;
            b.resize(len, rng.next() as u8);
            for _ in 0..(rng.next() % 4) {
                if !b.is_empty() {
                    let i = (rng.next() as usize) % b.len();
                    b[i] = rng.next() as u8;
                }
            }
            if let Ok(r) = parse(&b) {
                assert!(r.revision < 2 || r.xsdt_address.is_some());
            }
        }
    }
}
