// SPDX-License-Identifier: MIT OR Apache-2.0

//! Core 0 PL011 transmit readiness. Mask local IRQs across foreground mask changes.

use super::uart_rx::RX_INTERRUPTS;

const TX: u32 = 1 << 5;

/// IFLS[5:3] = 000 (RX 1/8), IFLS[2:0] = 010 (TX 1/2).
pub fn thresholds(old: u32) -> u32 { (old & !0x3f) | 0b010 }

/// The dispatcher owns TX for the lifetime of the kernel. Never hand the
/// register interface to a worker or construct a second foreground pump.
pub(crate) struct Owner(core::sync::atomic::AtomicBool);

impl Owner {
  pub(crate) const fn new() -> Self { Self(core::sync::atomic::AtomicBool::new(false)) }

  pub(crate) fn claim(&self, core: usize) -> Result<(), &'static str> {
    use core::sync::atomic::Ordering;
    if core != 0 { return Err("PL011 TX requires core 0"); }
    self.0.compare_exchange(false, true, Ordering::Relaxed, Ordering::Relaxed)
      .map(|_| ()).map_err(|_| "PL011 TX already claimed")
  }
}

pub trait Registers {
  fn full(&self) -> bool;
  fn write_byte(&self, byte: u8);
  fn mask(&self) -> u32;
  fn set_mask(&self, mask: u32);
  fn status(&self) -> u32;
  fn clear(&self, bits: u32);
}

pub fn try_tx(regs: &impl Registers, byte: u8) -> bool {
  if regs.full() { return false; }
  regs.write_byte(byte);
  true
}

pub fn arm(regs: &impl Registers) -> bool {
  regs.set_mask(regs.mask() | TX);
  // A full FIFO must cross the TX threshold as it drains. If it drained
  // before the recheck, only a pending masked interrupt guarantees a wake.
  if regs.full() || regs.status() & TX != 0 { return true; }
  disarm(regs);
  false
}

pub fn disarm(regs: &impl Registers) {
  regs.set_mask(regs.mask() & !TX);
}

/// One MIS snapshot for both sources. Only the IRQ acknowledges TX.
pub fn service(regs: &impl Registers, receive: impl FnOnce(u32) -> bool) -> (bool, bool) {
  let status = regs.status();
  #[cfg(feature = "uart_trial")]
  crate::runtime::trial::COUNTERS.interrupt(status);
  let tx = status & TX != 0;
  if tx {
    disarm(regs);
    regs.clear(TX);
  }
  let rx = status & RX_INTERRUPTS != 0 && receive(status);
  (rx, tx)
}

#[cfg(test)]
mod tests {
  use super::*;
  use super::super::uart_rx::{RX_TIMEOUT, RxQueue};
  use core::cell::Cell;

  const OTHER: u32 = 1 << 9;

  #[derive(Default)]
  struct Mock {
    full: Cell<bool>,
    mask: Cell<u32>,
    raw: Cell<u32>,
    drain_on_enable: Cell<Option<bool>>,
    last_byte: Cell<Option<u8>>,
    accesses: Cell<usize>,
    snapshots: Cell<usize>,
    clears: Cell<u32>,
  }

  impl Mock {
    fn access(&self) { self.accesses.set(self.accesses.get() + 1); }
  }

  impl Registers for Mock {
    fn full(&self) -> bool { self.access(); self.full.get() }
    fn write_byte(&self, byte: u8) {
      self.access();
      assert!(!self.full.get());
      self.last_byte.set(Some(byte));
    }
    fn mask(&self) -> u32 { self.access(); self.mask.get() }
    fn set_mask(&self, mask: u32) {
      self.access();
      self.mask.set(mask);
      if mask & TX != 0 && let Some(pending) = self.drain_on_enable.take() {
        self.full.set(false);
        if pending { self.raw.set(self.raw.get() | TX); }
      }
    }
    fn status(&self) -> u32 {
      self.access();
      self.snapshots.set(self.snapshots.get() + 1);
      self.raw.get() & self.mask.get()
    }
    fn clear(&self, bits: u32) {
      self.access();
      if bits & TX != 0 { assert_eq!(self.mask.get() & TX, 0); }
      self.clears.set(self.clears.get() | bits);
      self.raw.set(self.raw.get() & !bits);
    }
  }

  #[test]
  fn thresholds_override_inherited_levels_and_preserve_unrelated_fields() {
    for bits in 0..64 { assert_eq!(thresholds(0xabc0 | bits), 0xabc2); }
  }

  #[test]
  fn worker_claims_are_rejected_and_only_one_boot_dispatcher_can_succeed() {
    let owner = Owner::new();
    for id in [1, 2, 3, usize::MAX] { assert_eq!(owner.claim(id), Err("PL011 TX requires core 0")); }
    assert_eq!(owner.claim(0), Ok(()));
    assert_eq!(owner.claim(0), Err("PL011 TX already claimed"));
  }

  #[test]
  fn full_rejects_without_writing_then_retries_every_byte_with_bounded_cost() {
    let regs = Mock::default();
    for byte in 0..=u8::MAX {
      regs.full.set(true);
      regs.accesses.set(0);
      assert!(!try_tx(&regs, byte));
      assert_eq!(regs.last_byte.get(), None);
      assert_eq!(regs.accesses.get(), 1);
      regs.full.set(false);
      assert!(try_tx(&regs, byte));
      assert_eq!(regs.last_byte.take(), Some(byte));
      assert_eq!(regs.accesses.get(), 3);
    }
  }

  #[test]
  fn drain_during_enable_waits_only_for_pending_tx() {
    for pending in [false, true] {
      let regs = Mock::default();
      regs.full.set(true);
      regs.mask.set(RX_INTERRUPTS | OTHER);
      regs.raw.set(RX_TIMEOUT | OTHER);
      regs.drain_on_enable.set(Some(pending));
      assert_eq!(arm(&regs), pending);
      assert_eq!(regs.mask.get(), RX_INTERRUPTS | OTHER | if pending { TX } else { 0 });
      assert_eq!(regs.clears.get(), 0);
      assert!(regs.accesses.get() <= 6);
    }
  }

  #[test]
  fn budget_expired_with_space_yields_unless_tx_already_latched() {
    let regs = Mock::default();
    assert!(!arm(&regs));
    assert_eq!(regs.mask.get(), 0);
    regs.raw.set(TX);
    assert!(arm(&regs));
    disarm(&regs);
    disarm(&regs);
    assert_eq!(regs.raw.get(), TX);
    assert_eq!(service(&regs, |_| panic!("masked source")), (false, false));
    assert_eq!(regs.clears.get(), 0);
  }

  #[test]
  fn every_mask_and_pending_combination_routes_only_enabled_sources() {
    let regs = Mock::default();
    for mask in 0..=7 {
      for raw in 0..=7 {
        regs.mask.set((mask << 4) | OTHER);
        regs.raw.set((raw << 4) | OTHER);
        regs.snapshots.set(0);
        regs.clears.set(0);
        let pending = regs.mask.get() & regs.raw.get();
        let ready = service(&regs, |status| {
          assert_eq!(status, pending);
          assert_ne!(status & RX_INTERRUPTS, 0);
          true
        });
        assert_eq!(ready, (pending & RX_INTERRUPTS != 0, pending & (1 << 5) != 0));
        assert_eq!(regs.snapshots.get(), 1);
        assert_eq!(regs.mask.get(), ((mask << 4) | OTHER) & !(pending & TX));
        assert_eq!(regs.clears.get(), pending & TX);
      }
    }
  }

  #[test]
  fn combined_timeout_and_tx_drains_rx_and_acknowledges_each_once() {
    let regs = Mock::default();
    let mut queue = RxQueue::<4>::new();
    regs.mask.set(RX_INTERRUPTS | TX);
    regs.raw.set(RX_TIMEOUT | TX);
    let mut bytes = b"ab".iter().copied();
    let ready = service(&regs, |status| {
      queue.service(status, |bits| regs.clear(bits), || bytes.next());
      !queue.is_empty()
    });
    assert_eq!(ready, (true, true));
    assert_eq!(regs.clears.get(), RX_TIMEOUT | TX);
    assert_eq!(regs.mask.get(), RX_INTERRUPTS);
    assert_eq!(service(&regs, |_| !queue.is_empty()), (false, false));
    assert_eq!(queue.pop(), Some('a'));
    assert_eq!(queue.pop(), Some('b'));
    regs.raw.set(RX_TIMEOUT);
    assert_eq!(service(&regs, |_| !queue.is_empty()), (false, false));
  }

  #[test]
  fn repeated_full_drain_and_rearm_delivers_one_wake_per_cycle() {
    let regs = Mock::default();
    regs.mask.set(RX_INTERRUPTS);
    for _ in 0..10_000 {
      regs.full.set(true);
      assert!(arm(&regs));
      regs.full.set(false);
      regs.raw.set(TX);
      regs.accesses.set(0);
      assert_eq!(service(&regs, |_| panic!("TX only")), (false, true));
      assert_eq!(regs.accesses.get(), 4);
      assert_eq!(regs.mask.get(), RX_INTERRUPTS);
      assert_eq!(regs.raw.get(), 0);
      assert_eq!(service(&regs, |_| panic!("spurious IRQ")), (false, false));
    }
  }
}
