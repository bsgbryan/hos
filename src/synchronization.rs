// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2020-2023 Andre Richter <andre.o.richter@gmail.com>
// Modified for HOS; based on Rust Raspberry Pi OS Tutorials.

use core::{
  cell::UnsafeCell,
  sync::atomic::{AtomicBool, Ordering},
};

pub mod interface {
  pub trait Mutex {
    type Data;

    fn lock<R>(&self, f: impl FnOnce(&mut Self::Data) -> R) -> R;
  }
}

/// Single boot core. Mask local IRQs around access to any IRQ-shared instance.
/// The flag detects reentry; it cannot prevent an IRQ from interrupting a borrower.
pub struct BootLock<T> {
  borrowed: AtomicBool,
  data: UnsafeCell<T>,
}

// Only the successful borrower may access the cell; the callback cannot return its borrow.
unsafe impl<T: Send> Sync for BootLock<T> {}

impl<T> BootLock<T> {
  pub const fn new(data: T) -> Self {
    Self { borrowed: AtomicBool::new(false), data: UnsafeCell::new(data) }
  }
}

struct Release<'a>(&'a AtomicBool);

impl Drop for Release<'_> {
  fn drop(&mut self) { self.0.store(false, Ordering::Release); }
}

impl<T> interface::Mutex for BootLock<T> {
  type Data = T;

  fn lock<R>(&self, f: impl FnOnce(&mut T) -> R) -> R {
    assert!(!self.borrowed.swap(true, Ordering::Acquire), "BootLock reentry");
    let _release = Release(&self.borrowed);
    // SAFETY: the flag is held until after the callback returns or unwinds.
    f(unsafe { &mut *self.data.get() })
  }
}

/// Cross-core mutual exclusion for short sections. Mask local IRQs before
/// acquiring any lock that an interrupt handler on this core might also use.
pub struct SpinLock<T>(BootLock<T>);

impl<T> SpinLock<T> {
  pub const fn new(data: T) -> Self { Self(BootLock::new(data)) }

  /// Report whether another owner held the lock on the first attempt.
  pub(crate) fn lock_observed<R>(&self, f: impl FnOnce(&mut T, bool) -> R) -> R {
    let flag = &self.0.borrowed;
    let contended = flag.compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed).is_err();
    if contended {
      loop {
        while flag.load(Ordering::Relaxed) { core::hint::spin_loop(); }
        if flag.compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed).is_ok() { break; }
      }
    }
    let _release = Release(flag);
    // SAFETY: successful acquire owns the cell until the callback returns.
    f(unsafe { &mut *self.0.data.get() }, contended)
  }
}

impl<T> interface::Mutex for SpinLock<T> {
  type Data = T;

  fn lock<R>(&self, f: impl FnOnce(&mut T) -> R) -> R {
    self.lock_observed(|value, _| f(value))
  }
}
