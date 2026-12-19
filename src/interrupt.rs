// SPDX-License-Identifier: MIT OR Apache-2.0

//! Single-core interrupt dispatch and event waits.

pub trait InterruptController {
  /// Called once while local IRQs are still masked.
  fn enable_sources(&self);

  /// Spurious IRQs are harmless. Report unexpected sources rather than looping forever.
  fn dispatch(&self, uart: impl FnOnce(), timer: impl FnOnce()) -> Result<(), u32>;
}

/// Only the I bit of DAIF belongs to this interface. Never unmask a caller's IRQs.
pub trait LocalIrq {
  fn masked(&self) -> bool;
  fn mask(&self);
  fn unmask(&self);
  fn wait(&self);

  fn with_masked<T>(&self, f: impl FnOnce() -> T) -> T where Self: Sized {
    struct Restore<'a, C: LocalIrq>(&'a C);
    impl<C: LocalIrq> Drop for Restore<'_, C> {
      fn drop(&mut self) { self.0.unmask(); }
    }

    if self.masked() { return f(); }
    self.mask();
    let _restore = Restore(self);
    f()
  }

  /// The producer runs only in an IRQ on this core. An IRQ arriving between
  /// the empty check and WFI stays pending, wakes WFI, then runs on unmask.
  fn wait_for<T>(&self, mut take: impl FnMut() -> Option<T>) -> T where Self: Sized {
    assert!(!self.masked(), "Blocking wait requires enabled IRQs");
    loop {
      let item = self.with_masked(|| {
        let item = take();
        if item.is_none() { self.wait(); }
        item
      });
      if let Some(item) = item { return item; }
    }
  }
}
