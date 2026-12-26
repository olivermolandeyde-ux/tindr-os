// SPDX-License-Identifier: Apache-2.0
use super::*;
use alloc::string::ToString;
use alloc::vec::Vec;
use ed25519_dalek::{Signer, SigningKey};

const MACHINE: &str = "00112233445566778899aabbccddeeff";
const CHALLENGE: &str = "ffeeddccbbaa99887766554433221100";

fn answer(key: &SigningKey, machine: &str, challenge: &str) -> String {
    let message = format!("zelqa-logginn-1\n{machine}\n{challenge}\n");
    let signature = key.sign(message.as_bytes()).to_bytes();
    let hex: String = signature.iter().map(|b| format!("{b:02x}")).collect();
    format!("{{\"ok\": true, \"signatur\": \"{hex}\"}}")
}

#[test]
fn the_service_key_is_a_key() {
    assert!(VerifyingKey::from_bytes(&SERVICE_KEY).is_ok());
}

#[test]
fn only_the_services_signature_of_this_machine_and_challenge_lets_in() {
    let key = SigningKey::from_bytes(&[7; 32]);
    let public = key.verifying_key().to_bytes();
    let good = answer(&key, MACHINE, CHALLENGE);
    assert!(signed_in(good.as_bytes(), &public, MACHINE, CHALLENGE));
    // Another machine, another challenge (an old answer played again), another signer,
    // and the real service's key.
    let other = SigningKey::from_bytes(&[8; 32]);
    let refused = [
        answer(&key, CHALLENGE, CHALLENGE),
        answer(&key, MACHINE, MACHINE),
        answer(&other, MACHINE, CHALLENGE),
    ];
    for wrong in &refused {
        assert!(
            !signed_in(wrong.as_bytes(), &public, MACHINE, CHALLENGE),
            "{wrong}"
        );
    }
    assert!(!signed_in(
        good.as_bytes(),
        &SERVICE_KEY,
        MACHINE,
        CHALLENGE
    ));
    // Saying yes is nothing without the signature.
    for junk in ["{\"ok\": true}", "{\"signatur\": \"00\"}", "signatur", ""] {
        assert!(
            !signed_in(junk.as_bytes(), &public, MACHINE, CHALLENGE),
            "{junk}"
        );
    }
}

#[test]
fn a_changed_answer_is_refused_and_none_of_them_crashes() {
    let key = SigningKey::from_bytes(&[9; 32]);
    let public = key.verifying_key().to_bytes();
    let good = answer(&key, MACHINE, CHALLENGE).into_bytes();
    let hex_at = good
        .windows(12)
        .position(|w| w == b"\"signatur\": ")
        .unwrap()
        + 13;
    let mut seed = 5u32;
    for round in 0..4000 {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        let mut bad = good.clone();
        let at = (seed >> 8) as usize % bad.len();
        match round % 3 {
            0 => bad[at] ^= 1 << (seed % 8),
            1 => bad.truncate(at),
            _ => bad.insert(at, (seed >> 3) as u8),
        }
        let same = signature_in(&bad) == signature_in(&good);
        let let_in = signed_in(&bad, &public, MACHINE, CHALLENGE);
        assert!(
            !let_in || same,
            "a changed signature at {at} (hex from {hex_at}) was taken"
        );
    }
    let long: Vec<u8> = [good.as_slice(), &[b' '; MOST_ANSWER]].concat();
    assert!(!signed_in(&long, &public, MACHINE, CHALLENGE));
}

#[test]
fn only_what_the_service_takes_is_sent() {
    assert_eq!(
        email(" Ola@Konfidensiell.NO "),
        Some("ola@konfidensiell.no".to_string())
    );
    for bad in [
        "",
        "ola",
        "ola@",
        "@x.no",
        "ola@no",
        "ola@x.n",
        "ola@x.123",
        "ola@-x.no",
        "o\"la@x.no",
        "o\\la@x.no",
        "ola@x.no\n",
        "a b@x.no",
        "ola@x..no",
        "blå@x.no",
    ] {
        let tidy = email(bad);
        assert!(
            tidy.is_none() || bad == "ola@x.no\n",
            "{bad:?} gave {tidy:?}"
        );
    }
    let (path, body) = Ask::Confirm {
        email: "ola@x.no",
        code: "01234567",
        machine: MACHINE,
    }
    .request()
    .unwrap();
    assert_eq!(path, "/v1/bekreft");
    assert_eq!(
        body,
        format!("{{\"epost\":\"ola@x.no\",\"kode\":\"01234567\",\"maskin\":\"{MACHINE}\"}}")
    );
    assert_eq!(Ask::Forgot { machine: "kort" }.request(), None);
    assert_eq!(Ask::Register { email: "Ola@x.no" }.request(), None);
    let sign_in = |code| {
        Ask::SignIn {
            machine: MACHINE,
            code,
            challenge: CHALLENGE,
        }
        .request()
    };
    assert!(sign_in("12345678").is_some());
    for bad in ["1234567", "123456789", "1234567a", "1234567\""] {
        assert_eq!(sign_in(bad), None, "{bad}");
    }
    assert_eq!(hex32([0xab; 16]), "ab".repeat(16));
}
