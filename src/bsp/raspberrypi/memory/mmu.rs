// SPDX-License-Identifier: MIT OR Apache-2.0
//
// Copyright (c) 2018-2023 Andre Richter <andre.o.richter@gmail.com>
// Copyright (c) 2025 Bryan Maynard <bsgbryan@gmail.com>
// Modified for HOS; based on Rust Raspberry Pi OS Tutorials.

//! Snapshot linker boundaries once per build, not once per candidate page.

use super::map::mmio;
use crate::memory::mmu::BootLayout;

pub(crate) fn virt_mem_layout() -> BootLayout {
  BootLayout {
    code: super::code_start()..super::code_end_exclusive(),
    devices: mmio::START..mmio::END_INCLUSIVE + 1,
    framebuffer: 0..0,
    workers: super::worker_base(),
    kernel_end: super::kernel_end(),
  }
}

impl BootLayout {
  pub(crate) fn print_layout(&self) {
    for (range, mode, name) in [
      (&self.code, "  C RO  PX", "Kernel code and RO data"),
      (&self.devices, "Dev RW PXN", "Primary Device MMIO"),
    ] {
      let (size, unit) = crate::common::size_human_readable_ceil(range.len());
      crate::info!("\t{:#010x} - {:#010x} | {: >3} {} | {} | {}",
        range.start, range.end - 1, size, unit, mode, name);
    }
  }
}
