// SPDX-License-Identifier: MIT OR Apache-2.0
//
// Copyright (c) 2020-2023 Andre Richter <andre.o.richter@gmail.com>
// Copyright (c) 2025 Bryan Maynard <bsgbryan@gmail.com>
// Modified for HOS; based on Rust Raspberry Pi OS Tutorials.

//! Word-wide device I/O. Volatile accesses are neither locks nor CPU barriers.

pub(crate) struct Mmio<const BYTES: usize> {
  base: usize,
}

impl<const BYTES: usize> Mmio<BYTES> {
  /// # Safety
  /// Keep the entire device window mapped and owned for this handle's lifetime.
  /// The device must tolerate the driver's aligned 32-bit accesses without
  /// trapping. The driver supplies the register permissions and synchronization.
  pub(crate) const unsafe fn new(base: usize) -> Self {
    assert!(base.is_multiple_of(4), "unaligned MMIO base");
    assert!(BYTES >= 4 && base.checked_add(BYTES - 1).is_some(), "invalid MMIO window");
    Self { base }
  }

  #[inline]
  fn address<const OFFSET: usize>(&self) -> *mut u32 {
    const {
      assert!(OFFSET.is_multiple_of(4), "unaligned MMIO offset");
      assert!(BYTES >= 4 && OFFSET <= BYTES - 4, "register outside MMIO window");
    }
    (self.base + OFFSET) as *mut u32
  }

  #[inline]
  pub(crate) fn read<const OFFSET: usize>(&self) -> u32 {
    // SAFETY: the constructor guarantees the mapping; address checks the word.
    unsafe { self.address::<OFFSET>().read_volatile() }
  }

  #[inline]
  pub(crate) fn write<const OFFSET: usize>(&self, value: u32) {
    // SAFETY: same window and alignment guarantees as read.
    unsafe { self.address::<OFFSET>().write_volatile(value) }
  }
}
