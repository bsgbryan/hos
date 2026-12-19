// SPDX-License-Identifier: MIT OR Apache-2.0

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
