// SPDX-License-Identifier: Apache-2.0
//! Power-off through UEFI runtime services (still identity mapped in M1).

use zelqa_efi::Status;
use zelqa_efi::raw::{RUNTIME_SERVICES_SIGNATURE, ResetType, RuntimeServices};

/// Powers the machine off; halts if that is impossible. `ok` becomes the reset status.
pub fn off(runtime_services: u64, ok: bool) -> ! {
    let rt = runtime_services as *const RuntimeServices;
    if !rt.is_null() && rt.is_aligned() {
        // SAFETY: the loader recorded the firmware's runtime services table; runtime services
        // stay valid after ExitBootServices and we never called SetVirtualAddressMap, so the
        // identity-mapped pointers in it are still right. The signature is checked first.
        let rt = unsafe { &*rt };
        if rt.hdr.signature == RUNTIME_SERVICES_SIGNATURE {
            let status = if ok { Status::SUCCESS } else { Status::ABORTED };
            (rt.reset_system)(ResetType::Shutdown, status, 0, core::ptr::null())
        }
    }
    crate::arch::halt_forever()
}
