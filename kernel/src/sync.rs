// SPDX-License-Identifier: Apache-2.0
//! A minimal spin lock. Correct on any number of CPUs.
//!
//! [`SpinLock`] leaves interrupts alone and is for state no interrupt handler touches.
//! State that a handler also takes (the scheduler) lives in an [`IrqSpinLock`], whose
//! only way in masks local interrupts for as long as the guard lives: otherwise a
//! handler that interrupts the holder on the same CPU spins forever. The type makes
//! the unmasked lock unreachable for such state, so the rule cannot be forgotten at
//! one call site.

use core::cell::UnsafeCell;
use core::ops::{Deref, DerefMut};
use core::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug)]
pub struct SpinLock<T> {
    locked: AtomicBool,
    value: UnsafeCell<T>,
}

// SAFETY: access to `value` is serialised by `locked` (acquire on lock, release on unlock).
unsafe impl<T: Send> Sync for SpinLock<T> {}

impl<T> SpinLock<T> {
    pub const fn new(value: T) -> Self {
        Self {
            locked: AtomicBool::new(false),
            value: UnsafeCell::new(value),
        }
    }

    pub fn lock(&self) -> Guard<'_, T> {
        while self
            .locked
            .compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            // A CPU waiting for a lock may have interrupts masked (D43). If the
            // holder is waiting for this CPU to acknowledge a TLB shootdown, the
            // IPI cannot arrive; answer the shootdown from the spin instead (D80).
            crate::paging::service_pending_tlb();
            core::hint::spin_loop();
        }
        Guard {
            lock: self,
            irq: None,
        }
    }

    /// Masks local interrupts, then takes the lock. The guard restores the previous
    /// interrupt state after it releases the lock, so nested guards unwind correctly.
    fn lock_irq(&self) -> Guard<'_, T> {
        let was_enabled = crate::arch::irq_save();
        let mut g = self.lock();
        g.irq = Some(was_enabled);
        g
    }

    /// Takes the lock only if it is free (used by the panic path, which must never deadlock).
    pub fn try_lock(&self) -> Option<Guard<'_, T>> {
        self.locked
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .ok()
            .map(|_| Guard {
                lock: self,
                irq: None,
            })
    }
}

#[derive(Debug)]
pub struct Guard<'a, T> {
    lock: &'a SpinLock<T>,
    /// `Some(state)` when `lock_irq` masked interrupts; restored on drop.
    irq: Option<bool>,
}

impl<T> Deref for Guard<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        // SAFETY: the guard proves exclusive access.
        unsafe { &*self.lock.value.get() }
    }
}

impl<T> DerefMut for Guard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        // SAFETY: the guard proves exclusive access.
        unsafe { &mut *self.lock.value.get() }
    }
}

impl<T> Drop for Guard<'_, T> {
    fn drop(&mut self) {
        self.lock.locked.store(false, Ordering::Release);
        if let Some(was_enabled) = self.irq {
            crate::arch::irq_restore(was_enabled);
        }
    }
}

/// A spin lock for state that interrupt handlers also use. It can only be taken with
/// local interrupts masked; the guard restores the previous interrupt state.
#[derive(Debug)]
pub struct IrqSpinLock<T>(SpinLock<T>);

impl<T> IrqSpinLock<T> {
    pub const fn new(value: T) -> Self {
        Self(SpinLock::new(value))
    }

    pub fn lock(&self) -> Guard<'_, T> {
        self.0.lock_irq()
    }
}
