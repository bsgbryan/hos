// SPDX-License-Identifier: MIT OR Apache-2.0
//
// Copyright (c) 2021-2023 Andre Richter <andre.o.richter@gmail.com>
// Copyright (c) 2025 Bryan Maynard <bsgbryan@gmail.com>
// Modified for HOS; based on Rust Raspberry Pi OS Tutorials.

//! HOS boot policy. No offsets or arbitrary permission combinations: the same
//! four outcomes drive page encoding and the independent live AT probes.

use core::ops::Range;
use crate::{common::BootMapping, memory::FRAME_SIZE};

pub(crate) const VA_BITS: usize = 32;

pub(crate) struct BootLayout {
  pub code: Range<usize>,
  pub devices: Range<usize>,
  pub framebuffer: Range<usize>,
  pub workers: usize,
  pub kernel_end: usize,
}

impl BootLayout {
  pub fn validate(&self) -> Result<(), &'static str> {
    let boundaries = self.code.start | self.code.end | self.devices.start | self.devices.end
      | self.workers | self.kernel_end | self.framebuffer.start | self.framebuffer.end;
    if !boundaries.is_multiple_of(FRAME_SIZE) { return Err("Boot layout is not frame aligned"); }
    if self.devices.end > 1 << VA_BITS { return Err("Address out of range"); }
    if self.code.start < FRAME_SIZE || self.code.is_empty() || self.code.end > self.workers
      || self.workers >= self.kernel_end || self.kernel_end > self.devices.start || self.devices.is_empty() {
      return Err("Invalid boot region order");
    }
    if self.framebuffer != (0..0) && (self.framebuffer.is_empty()
      || self.framebuffer.start < self.kernel_end || self.framebuffer.end > self.devices.start) {
      return Err("Invalid framebuffer region");
    }
    Ok(())
  }

  /// Called only for frame bases within the TTBR0 window. Guards must win
  /// over the allocator's blanket ownership of the kernel image.
  pub fn classify(&self, address: usize, ram: impl FnOnce() -> bool) -> BootMapping {
    if address == 0 || crate::smp::is_guard(self.workers, address) { BootMapping::Unmapped }
    else if self.code.contains(&address) { BootMapping::Code }
    else if self.devices.contains(&address) || self.framebuffer.contains(&address) { BootMapping::Device }
    else if ram() { BootMapping::Ram }
    else { BootMapping::Unmapped }
  }
}
