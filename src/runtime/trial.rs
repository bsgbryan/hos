// SPDX-License-Identifier: MIT OR Apache-2.0

//! One fixed echo trial. No control character, second UART writer or periodic wake.

use core::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use crate::interrupt::LocalIrq;

pub(super) const LENGTH: usize = 128;
#[cfg(not(test))]
pub(crate) static COUNTERS: Counters = Counters::new();

// Each counter has a single core-zero writer (IRQ or foreground, never both).
// Reset and sample with IRQs masked. No lock or retry loop on a register read.
fn increment(value: &AtomicU32) {
  value.store(value.load(Relaxed).saturating_add(1), Relaxed);
}

pub(crate) struct Counters {
  irq: [AtomicU32; 4],
  rx: [AtomicU32; 5],
  waits: [AtomicU32; 2],
  stalled: AtomicBool,
  recovered: AtomicU32,
}

impl Counters {
  pub const fn new() -> Self {
    Self {
      irq: [const { AtomicU32::new(0) }; 4], rx: [const { AtomicU32::new(0) }; 5],
      waits: [const { AtomicU32::new(0) }; 2], stalled: AtomicBool::new(false),
      recovered: AtomicU32::new(0),
    }
  }

  pub fn reset(&self) {
    for value in self.irq.iter().chain(&self.rx).chain(&self.waits) { value.store(0, Relaxed); }
    self.stalled.store(false, Relaxed);
    self.recovered.store(0, Relaxed);
  }

  pub fn interrupt(&self, status: u32) {
    increment(&self.irq[0]);
    for (value, bit) in self.irq[1..].iter().zip([4, 6, 5]) {
      if status & (1 << bit) != 0 { increment(value); }
    }
  }

  pub fn received(&self, word: u32) {
    increment(&self.rx[0]);
    for (value, bit) in self.rx[1..].iter().zip(8..12) {
      if word & (1 << bit) != 0 { increment(value); }
    }
  }

  pub fn transmit(&self, accepted: bool) {
    if accepted && self.stalled.load(Relaxed) { increment(&self.recovered); }
    self.stalled.store(!accepted, Relaxed);
  }

  pub fn snapshot(&self, drops: usize, turns: [u64; 2], tx: crate::io::Stats) -> [u32; 18] {
    let load = |v: &AtomicU32| v.load(Relaxed);
    let cap = |n: u64| u32::try_from(n).unwrap_or(u32::MAX);
    let [irq, rx, timeout, ready] = self.irq.each_ref().map(load);
    let [bytes, framing, parity, breaks, overrun] = self.rx.each_ref().map(load);
    [irq, rx, timeout, ready, bytes, framing, parity, breaks, overrun, cap(drops as u64),
      load(&self.waits[0]), load(&self.waits[1]), cap(turns[0]), cap(turns[1]),
      cap(tx.bytes), cap(tx.stalls), cap(tx.current as u64), load(&self.recovered)]
  }
}

/// Only wrap the foreground scheduler, not worker cores or startup delays.
pub(super) struct Measured<'a, I>(pub I, pub &'a Counters);

impl<I: LocalIrq> LocalIrq for Measured<'_, I> {
  fn masked(&self) -> bool { self.0.masked() }
  fn mask(&self) { self.0.mask() }
  fn unmask(&self) { self.0.unmask() }
  fn wait(&self) {
    increment(&self.1.waits[0]);
    self.0.wait();
    increment(&self.1.waits[1]);
  }
}

// Fixed-width ASCII makes a partial record detectable without allocating or
// interpreting the preceding binary payload. One queue submission per round.
pub(super) struct Summary {
  bytes: [u8; 165],
  offset: usize,
}

impl Summary {
  pub fn new(values: [u32; 18]) -> Self {
    let mut bytes = [b' '; 165];
    bytes[..2].copy_from_slice(b"U1");
    for (field, value) in bytes[2..164].chunks_exact_mut(9).zip(values) {
      for (index, digit) in field[1..].iter_mut().rev().enumerate() {
        *digit = b"0123456789abcdef"[((value >> (index * 4)) & 15) as usize];
      }
    }
    bytes[164] = b'\n';
    Self { bytes, offset: 0 }
  }

  pub fn step(&mut self, send: impl FnOnce(&[u8]) -> bool) {
    let end = (self.offset + crate::io::MAX_WRITE).min(self.bytes.len());
    if end > self.offset && send(&self.bytes[self.offset..end]) { self.offset = end; }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  struct Idle;
  impl LocalIrq for Idle {
    fn masked(&self) -> bool { true }
    fn mask(&self) {}
    fn unmask(&self) {}
    fn wait(&self) {}
  }

  #[test]
  fn observed_flags_saturation_and_recovery() {
    let counters = Counters::new();
    counters.interrupt(0x70);
    counters.interrupt(0x10);
    counters.received(0xf41);
    counters.received(0x100);
    for accepted in [false, false, true, true, false, true] { counters.transmit(accepted); }
    Measured(Idle, &counters).wait();
    let tx = crate::io::Stats { bytes: LENGTH as u64, stalls: 3, ..Default::default() };
    assert_eq!(counters.snapshot(7, [8, 9], tx), [2, 2, 1, 1, 2, 2, 1, 1, 1, 7, 1, 1, 8, 9, 128, 3, 0, 2]);
    counters.rx[0].store(u32::MAX, Relaxed);
    counters.received(0);
    assert_eq!(counters.snapshot(0, [0; 2], tx)[4], u32::MAX);
    counters.reset();
    assert_eq!(counters.snapshot(0, [0; 2], Default::default()), [0; 18]);
  }

  #[test]
  fn full_queue_retains_frozen_report_and_never_replays_accepted_bytes() {
    let mut report = Summary::new([u32::MAX; 18]);
    let mut out = Vec::new();
    for _ in 0..3 {
      for _ in 0..1024 { report.step(|_| false); }
      report.step(|chunk| { assert!(chunk.len() <= 64); out.extend_from_slice(chunk); true });
    }
    report.step(|_| panic!("duplicate report"));
    assert_eq!(out, format!("U1{}\n", " ffffffff".repeat(18)).as_bytes());
    assert!(core::mem::size_of::<Summary>() + core::mem::size_of::<Counters>() <= 256);
  }
}
