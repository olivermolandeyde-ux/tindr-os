// SPDX-License-Identifier: Apache-2.0
//! Ed25519 signature verification and the versioned root key set (M14 T2).
//!
//! The cryptography comes from the reviewed `ed25519-dalek` crate; this module
//! only binds a package's key id to a root public key and checks the signature
//! over [`Package::signing_message`] with strict verification.

use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};

use crate::{Error, Package, SIGNATURE_LEN, assemble, signing_message};

/// The public half of the root key for `package-root.pub` in `xtask/testdata`.
/// These are test-only keys: the signing key is in the repository on purpose,
/// and real installation keys replace it through the key id, not a new format.
pub const TEST_ROOT_KEY: [u8; 32] = *include_bytes!("../../../xtask/testdata/package-root.pub");

/// The test root key set with its id ([`crate::TEST_KEY_ID`]).
pub const TEST_ROOTS: &[RootKey] = &[RootKey {
    id: crate::TEST_KEY_ID,
    public: TEST_ROOT_KEY,
}];

/// One trusted root public key and the key id that selects it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RootKey {
    pub id: u32,
    pub public: [u8; 32],
}

/// Finds the root key for `key_id`.
pub fn root_key(key_id: u32, roots: &[RootKey]) -> Option<&RootKey> {
    roots.iter().find(|k| k.id == key_id)
}

/// Verifies `pkg`'s Ed25519 signature against the root key that matches its
/// key id. Unknown key ids fail with [`Error::UnsupportedKey`]; every signature
/// failure (wrong key, altered manifest, altered signature) is
/// [`Error::SignatureInvalid`].
pub fn verify_signature(pkg: &Package<'_>, roots: &[RootKey]) -> Result<(), Error> {
    let root = root_key(pkg.key_id, roots).ok_or(Error::UnsupportedKey)?;
    let key = VerifyingKey::from_bytes(&root.public).map_err(|_| Error::UnsupportedKey)?;
    let signature = Signature::from_bytes(&pkg.signature);
    let message = pkg.signing_message()?;
    key.verify_strict(&message, &signature)
        .map_err(|_| Error::SignatureInvalid)
}

/// Parses and fully verifies a package: format, manifest, ELF hash and
/// signature. This is the entry point the kernel and host tools use.
pub fn verify<'a>(bytes: &'a [u8], roots: &[RootKey]) -> Result<Package<'a>, Error> {
    let pkg = Package::parse(bytes)?;
    verify_signature(&pkg, roots)?;
    Ok(pkg)
}

/// Signs and assembles a package with a raw 32-byte Ed25519 seed. Used by the
/// host build for the test packages and by tests; the kernel never signs.
pub fn sign_package(
    key_id: u32,
    manifest: &str,
    elf: &[u8],
    seed: &[u8; 32],
) -> Result<alloc::vec::Vec<u8>, Error> {
    let message = signing_message(
        key_id,
        manifest.len() as u32,
        elf.len() as u32,
        manifest.as_bytes(),
    )?;
    let signing = SigningKey::from_bytes(seed);
    let signature: [u8; SIGNATURE_LEN] = signing.sign(&message).to_bytes();
    assemble(key_id, manifest, elf, signature)
}
