// SPDX-License-Identifier: Apache-2.0
//! Answers that were packed for the way here (`Content-Encoding`): gzip (RFC 1952),
//! deflate (RFC 1950 and 1951) and Brotli (RFC 7932).

use alloc::vec::Vec;

use zelqa_net::http::{Response, header};

/// The most an answer may be when it is unpacked: a few bytes can say very much.
const MOST: usize = 48 << 20;

/// Unpacks the body. `None` when it is not what it says it is.
pub(crate) fn unpack(response: &mut Response) -> Option<()> {
    let Some(how) = header(response, "content-encoding") else {
        return Some(());
    };
    // The last one was done last.
    let how: Vec<_> = how
        .rsplit(',')
        .map(|h| h.trim().to_ascii_lowercase())
        .collect();
    if response.body.is_empty() {
        return Some(());
    }
    for how in how {
        response.body = match how.as_str() {
            "gzip" | "x-gzip" => gunzip(&response.body)?,
            "deflate" => zlib(&response.body)?,
            "br" => zelqa_woff::brotli::unpack(&response.body, MOST).ok()?,
            "identity" | "" => continue,
            _ => return None,
        };
    }
    // The body is no longer as those say.
    let about = |name: &str| {
        name.eq_ignore_ascii_case("content-encoding") || name.eq_ignore_ascii_case("content-length")
    };
    response.headers.retain(|h| !about(&h.0));
    Some(())
}

fn gunzip(data: &[u8]) -> Option<Vec<u8>> {
    // Some servers say so of what is not packed.
    if !data.starts_with(&[0x1f, 0x8b, 8]) {
        return Some(data.to_vec());
    }
    let flags = *data.get(3)?;
    let mut at = 10;
    if flags & 4 != 0 {
        let more = u16::from_le_bytes([*data.get(at)?, *data.get(at + 1)?]);
        at += 2 + usize::from(more);
    }
    // A name and a remark, each to a zero.
    for flag in [8, 16] {
        if flags & flag != 0 {
            at += data.get(at..)?.iter().position(|&b| b == 0)? + 1;
        }
    }
    if flags & 2 != 0 {
        at += 2;
    }
    zelqa_png::inflate(data.get(at..)?, MOST).ok()
}

/// With the two bytes before it, or without, as some servers send it.
fn zlib(data: &[u8]) -> Option<Vec<u8>> {
    let head = u16::from_be_bytes([*data.first()?, *data.get(1)?]);
    let from = if data[0] & 15 == 8 && head % 31 == 0 {
        2
    } else {
        0
    };
    zelqa_png::inflate(&data[from..], MOST).ok()
}
