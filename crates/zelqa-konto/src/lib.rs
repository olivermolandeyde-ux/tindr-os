// SPDX-License-Identifier: Apache-2.0
//! What ZELQA says to its account service (`deploy/konto`), and what it believes of the
//! answer. A code is mailed to the user; with it the service signs a challenge of this
//! machine's own drawing, and only that signature lets anybody in. Whatever carries the
//! request to the service and back is not trusted: the signature is checked here.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

#[cfg(test)]
extern crate std;

#[cfg(test)]
mod tests;

use alloc::format;
use alloc::string::String;
use ed25519_dalek::{Signature, VerifyingKey};

/// Where the service is.
pub const ADDRESS: &str = "https://konto.konfidensiell.no";
/// The public half of the key the service signs with. It is no secret.
pub const SERVICE_KEY: [u8; 32] = [
    0x2c, 0x21, 0xcd, 0xaf, 0xa2, 0x6f, 0x21, 0xd4, 0x7c, 0xe2, 0xe5, 0x1f, 0xd2, 0xa6, 0x58, 0x77,
    0x48, 0x22, 0x30, 0x32, 0xc4, 0xcf, 0x5a, 0xbe, 0x11, 0x10, 0x34, 0x70, 0x32, 0xa3, 0x55, 0x91,
];
/// The longest answer that is read.
const MOST_ANSWER: usize = 2048;

/// What can be asked of the service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask<'a> {
    /// Mail a code that shows the address is the user's.
    Register { email: &'a str },
    /// Bind this machine to the address the code was mailed to.
    Confirm {
        email: &'a str,
        code: &'a str,
        machine: &'a str,
    },
    /// Mail a code to the address this machine is bound to.
    Forgot { machine: &'a str },
    /// Trade the code for a signature over the challenge.
    SignIn {
        machine: &'a str,
        code: &'a str,
        challenge: &'a str,
    },
}

/// An address as the service takes it: what it would refuse is not sent.
pub fn email(written: &str) -> Option<String> {
    let email = written.trim().to_ascii_lowercase();
    let (name, domain) = email.split_once('@')?;
    let name_ok = (1..=64).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".!#$%&'*+/=?^_`{|}~-".contains(&b));
    let mut labels = domain.split('.');
    let last = labels.next_back()?;
    let label_ok = |l: &str| {
        (1..=63).contains(&l.len())
            && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            && !l.starts_with('-')
            && !l.ends_with('-')
    };
    let domain_ok = domain.contains('.')
        && (2..=63).contains(&last.len())
        && last.bytes().all(|b| b.is_ascii_lowercase())
        && labels.all(label_ok);
    (email.len() <= 254 && name_ok && domain_ok).then_some(email)
}

/// A mailed code: eight digits.
pub fn is_code(code: &str) -> bool {
    code.len() == 8 && code.bytes().all(|b| b.is_ascii_digit())
}

/// A machine's name for itself, or a challenge: 32 hex characters.
pub fn is_hex32(text: &str) -> bool {
    text.len() == 32 && text.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Sixteen random bytes as the service takes them.
pub fn hex32(random: [u8; 16]) -> String {
    random.iter().map(|b| format!("{b:02x}")).collect()
}

impl Ask<'_> {
    /// The path and the body to send, or `None` when something in it is not as it must
    /// be. Nothing that passes the checks needs escaping in JSON.
    pub fn request(&self) -> Option<(&'static str, String)> {
        // The one character an address may have that a JSON string may not hold bare
        // is none: `"` and `\` are not among those `email` lets through.
        let address = |a: &str| email(a).filter(|tidy| tidy == a);
        match *self {
            Ask::Register { email } => {
                let email = address(email)?;
                Some(("/v1/registrer", format!("{{\"epost\":\"{email}\"}}")))
            }
            Ask::Confirm {
                email,
                code,
                machine,
            } => {
                let email = address(email)?;
                (is_code(code) && is_hex32(machine)).then(|| {
                    let body = format!(
                        "{{\"epost\":\"{email}\",\"kode\":\"{code}\",\"maskin\":\"{machine}\"}}"
                    );
                    ("/v1/bekreft", body)
                })
            }
            Ask::Forgot { machine } => is_hex32(machine)
                .then(|| ("/v1/glemt", format!("{{\"maskin\":\"{machine}\"}}"))),
            Ask::SignIn {
                machine,
                code,
                challenge,
            } => (is_hex32(machine) && is_code(code) && is_hex32(challenge)).then(|| {
                let body = format!(
                    "{{\"maskin\":\"{machine}\",\"kode\":\"{code}\",\"utfordring\":\"{challenge}\"}}"
                );
                ("/v1/logginn", body)
            }),
        }
    }
}

/// Whether `answer` to a [`Ask::SignIn`] was signed with `key` for this machine and this
/// challenge. Nothing else in it counts.
pub fn signed_in(answer: &[u8], key: &[u8; 32], machine: &str, challenge: &str) -> bool {
    let check = || {
        let signature = signature_in(answer)?;
        let key = VerifyingKey::from_bytes(key).ok()?;
        let message = format!("zelqa-logginn-1\n{machine}\n{challenge}\n");
        key.verify_strict(message.as_bytes(), &Signature::from_bytes(&signature))
            .ok()
    };
    is_hex32(machine) && is_hex32(challenge) && check().is_some()
}

/// The 64 bytes written in hex after `"signatur"`.
fn signature_in(answer: &[u8]) -> Option<[u8; 64]> {
    if answer.len() > MOST_ANSWER {
        return None;
    }
    let text = core::str::from_utf8(answer).ok()?;
    let after = text.split_once("\"signatur\"")?.1.trim_start();
    let after = after.strip_prefix(':')?.trim_start();
    let hex = after.strip_prefix('"')?.split_once('"')?.0;
    if hex.len() != 128 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut out = [0; 64];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}
