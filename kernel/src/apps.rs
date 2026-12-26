// SPDX-License-Identifier: Apache-2.0
//! M14 T3: signed application packages and the permission sandbox.
//!
//! A package under `apps/` in the initrd is only listed or started after the
//! full `zelqa-package` verification (format, manifest, ELF hash, Ed25519
//! signature against the versioned root key set). Starting it gives its Task
//! an [`AppSandbox`] built from the manifest permissions; every privileged
//! syscall checks that sandbox before it touches kernel state (D108, D109).

use alloc::vec::Vec;
use zelqa_initrd::Archive;
use zelqa_package::{Error as PackageError, Package, TEST_ROOTS, verify};
use zelqa_sched::{ERR_DENIED, ERR_FAULT, ERR_NOT_FOUND};

/// Initrd directory that holds signed application packages.
pub(crate) const APPS_PREFIX: &str = "apps/";
/// File suffix of an application package.
pub(crate) const PACKAGE_SUFFIX: &str = ".zelqapk";

/// The permissions a running app holds, copied from its verified manifest.
#[derive(Clone, Debug)]
pub(crate) struct AppSandbox {
    pub file_read: Vec<&'static str>,
    pub file_write: Vec<&'static str>,
    pub udp: bool,
    pub tcp: bool,
    pub devices: Vec<(u16, u16)>,
    pub registry: Vec<&'static str>,
    pub gates: Vec<&'static str>,
}

/// Files under `/home` that no sandboxed program reads, writes, renames or removes: the
/// user's record, with the hash of the password, and what binds the machine to an
/// account. A path under `/home` has one spelling only, so these are compared as they are.
const PRIVATE: [&str; 2] = ["/home/.bruker", "/home/.konto"];

impl AppSandbox {
    /// Copies the manifest permission lists into an owned sandbox.
    pub(crate) fn from_package(pkg: &Package<'static>) -> Self {
        let perms = &pkg.manifest.permissions;
        Self {
            file_read: perms.file_read.clone(),
            file_write: perms.file_write.clone(),
            udp: perms.udp,
            tcp: perms.tcp,
            devices: perms.devices.clone(),
            registry: perms.registry.clone(),
            gates: perms.gates.clone(),
        }
    }

    /// True when `path` equals a rule or lies under a directory rule. A rule
    /// `/notes` covers `/notes/a` but not `/notes-other`; a file rule matches
    /// only that exact path.
    pub(crate) fn allows_path(&self, path: &str, write: bool) -> bool {
        // Who may sign in is the desktop's alone, whatever folder a program has.
        if PRIVATE.contains(&path) {
            return false;
        }
        let rules = if write {
            &self.file_write
        } else {
            &self.file_read
        };
        rules.iter().any(|rule| {
            path == *rule
                || (path.starts_with(*rule) && path.as_bytes().get(rule.len()) == Some(&b'/'))
        })
    }

    /// True when the manifest asks for socket kind 0 (UDP) or 1 (TCP).
    pub(crate) fn allows_socket(&self, kind: u64) -> bool {
        match kind {
            0 => self.udp,
            1 => self.tcp,
            _ => false,
        }
    }

    /// True when the manifest names this `vendor:device` pair.
    pub(crate) fn allows_device(&self, vendor: u16, device: u16) -> bool {
        self.devices.contains(&(vendor, device))
    }

    /// True when the manifest allows looking up this Registry name through
    /// `perm.registry` or `perm.gate`.
    pub(crate) fn allows_lookup(&self, name: &str) -> bool {
        self.registry.contains(&name) || self.gates.contains(&name)
    }
}

/// True for an initrd entry under `apps/` with the package suffix.
pub(crate) fn is_package_path(name: &str) -> bool {
    name.starts_with(APPS_PREFIX) && name.ends_with(PACKAGE_SUFFIX)
}

/// Parses and verifies a package. Any signature, key or ELF-hash failure is a
/// policy refusal (`ERR_DENIED`); malformed containers are `ERR_FAULT`.
pub(crate) fn verify_package(bytes: &'static [u8]) -> Result<Package<'static>, u64> {
    match verify(bytes, TEST_ROOTS) {
        Ok(pkg) => Ok(pkg),
        Err(
            PackageError::SignatureInvalid
            | PackageError::UnsupportedKey
            | PackageError::ElfHashMismatch,
        ) => Err(ERR_DENIED),
        Err(_) => Err(ERR_FAULT),
    }
}

/// Manifest names of every valid package under `apps/`, in initrd order.
/// Invalid packages are skipped; `SYS_APP_LIST` therefore never advertises
/// an unsigned, tampered or wrongly signed package.
pub(crate) fn app_names(archive: &Archive<'static>) -> Vec<&'static str> {
    let mut names = Vec::new();
    for entry in archive.entries().iter().filter(|e| is_package_path(e.name)) {
        if let Ok(pkg) = verify_package(entry.data) {
            names.push(pkg.manifest.name);
        }
    }
    names
}

/// Finds and verifies an app by initrd path (`apps/x.zelqapk`, so tests can
/// name an invalid package) or by the manifest name of a valid package.
pub(crate) fn find_app(
    archive: &Archive<'static>,
    query: &str,
) -> Result<(&'static str, Package<'static>), u64> {
    if is_package_path(query) {
        let Some(entry) = archive.entries().iter().find(|e| e.name == query) else {
            return Err(ERR_NOT_FOUND);
        };
        let pkg = verify_package(entry.data)?;
        return Ok((entry.name, pkg));
    }
    for entry in archive.entries().iter().filter(|e| is_package_path(e.name)) {
        match verify(entry.data, TEST_ROOTS) {
            Ok(pkg) if pkg.manifest.name == query => return Ok((entry.name, pkg)),
            _ => {}
        }
    }
    Err(ERR_NOT_FOUND)
}
