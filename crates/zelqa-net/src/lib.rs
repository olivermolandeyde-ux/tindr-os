// SPDX-License-Identifier: Apache-2.0
//! Defensive TCP/IP stack for ZELQA (M13).
//!
//! Pure `no_std` protocol code: every parser checks lengths and fields before
//! it reads them, hostile input returns a [`NetError`] and never panics, and
//! all arithmetic wraps or saturates explicitly where the protocols require
//! it. The modules are host-tested and fuzzed in the crate's test module.

#![no_std]

extern crate alloc;
#[cfg(test)]
extern crate std;

use core::fmt;

pub mod addr;
pub mod arp;
pub mod dhcp;
pub mod dns;
pub mod eth;
pub mod http;
pub mod icmp;
pub mod ipv4;
pub mod ipv6;
pub mod socket;
pub mod tcp;
pub mod tls;
pub mod udp;
mod x509;

#[cfg(test)]
mod http_tests;
#[cfg(test)]
mod socket_tests;
#[cfg(test)]
mod tcp_tests;
#[cfg(test)]
pub(crate) mod tests;
#[cfg(test)]
mod tls_tests;

/// Every error a protocol parser or builder can return.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetError {
    /// Input ended before the fixed header or declared payload.
    Short,
    /// A length field does not match the bytes that are present.
    BadLength,
    /// A header checksum or transport checksum did not verify.
    BadChecksum,
    /// An unsupported protocol version or IP version field.
    BadVersion,
    /// A header-length field is too small or too large.
    BadHeader,
    /// A fragmented packet arrived where reassembly is not supported.
    Fragmented,
    /// A field holds a value the protocol does not define.
    BadField,
    /// The output buffer cannot hold the built packet.
    TooLong,
    /// The packet has an unsupported next header.
    Unsupported,
    /// Text is not a valid address.
    BadAddress,
}

impl NetError {
    /// A short English description, also used by `Display`.
    pub fn message(self) -> &'static str {
        match self {
            NetError::Short => "packet is shorter than its header",
            NetError::BadLength => "packet length field does not match its bytes",
            NetError::BadChecksum => "checksum does not verify",
            NetError::BadVersion => "unsupported IP version",
            NetError::BadHeader => "header length field is invalid",
            NetError::Fragmented => "fragmented packets are not supported",
            NetError::BadField => "field holds an undefined value",
            NetError::TooLong => "packet is too long for the output buffer",
            NetError::Unsupported => "unsupported protocol or next header",
            NetError::BadAddress => "invalid address text",
        }
    }
}

impl fmt::Display for NetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}
