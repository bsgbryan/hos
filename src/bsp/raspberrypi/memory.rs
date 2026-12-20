// SPDX-License-Identifier: MIT OR Apache-2.0
//
// Copyright (c) 2018-2023 Andre Richter <andre.o.richter@gmail.com>
// Copyright (c) 2025 Bryan Maynard <bsgbryan@gmail.com>
// Modified for HOS; based on Rust Raspberry Pi OS Tutorials.

//! Pi firmware loads HOS at 0x80000. The stack below it stops at the
//! page-zero guard; kernel.ld also reserves guard/stack pairs after BSS.
//! Linker symbols denote boundaries, never objects to read.

pub mod mmu;

// Adjacent sections can share a boundary (stack end == code start).
// Nonzero-sized statics would let the compiler assume distinct addresses.
unsafe extern "Rust" {
  static __boot_core_stack_start: ();
  static __boot_core_stack_end_exclusive: ();
  static __worker_base: ();
  static __kernel_end: ();
  static __bss_start: ();
  static __code_start: ();
  static __code_end_exclusive: ();
}

// The board's physical memory map
pub(super) mod map {
  /// The inclusive end address of the memory map
  /// End address + 1 must be a power of 2
  /// 
  /// The window includes peripherals; only discovered frames are mapped as free RAM.
  pub const END_INCLUSIVE: usize = 0xFFFF_FFFF;
  pub const GPIO_OFFSET:   usize = 0x0020_0000;
  pub const UART_OFFSET:   usize = 0x0020_1000;

  /// Physical devices
  #[cfg(feature = "bsp_rpi3")]
  pub mod mmio {
    use super::*;

    pub const START:            usize = 0x3F00_0000;
    pub const GPIO_START:       usize = START + GPIO_OFFSET;
    pub const PL011_UART_START: usize = START + UART_OFFSET;
    pub const END_INCLUSIVE:    usize = 0x4000_FFFF;
  }

  /// Physical devices
  #[cfg(feature = "bsp_rpi4")]
  pub mod mmio {
    use super::*;

    pub const START:            usize = 0xFE00_0000;
    pub const GPIO_START:       usize = START + GPIO_OFFSET;
    pub const PL011_UART_START: usize = START + UART_OFFSET;
    pub const END_INCLUSIVE:    usize = 0xFF84_FFFF;
  }
}

#[cfg(any(feature = "graphics", feature = "explorer"))]
pub(crate) const MAILBOX: usize = map::mmio::START + 0xb880;

// Primary SDHCI, where QEMU routes the SD slot on both machines.
pub(crate) const SDHCI: usize = map::mmio::START + 0x0030_0000;

pub(crate) fn worker_base() -> usize { &raw const __worker_base as usize }

pub(crate) fn kernel_end() -> usize { &raw const __kernel_end as usize }

pub(crate) const RAM_LIMIT: usize = map::mmio::START;

fn code_start() -> usize { &raw const __code_start as usize }
fn code_end_exclusive() -> usize { &raw const __code_end_exclusive as usize }

/// Check the live stack and representative EL1 translations, not just the layout description.
pub fn verify_boot_layout() -> Result<(), &'static str> {
  let bottom = &raw const __boot_core_stack_start as usize;
  let top = &raw const __boot_core_stack_end_exclusive as usize;
  let sp: usize;
  unsafe { core::arch::asm!("mov {}, sp", out(reg) sp, options(nomem, nostack, preserves_flags)) };
  crate::common::check_stack(bottom, top, sp, code_start())?;

  use crate::common::BootMapping::*;
  for (addr, mapping) in [
    (0, Unmapped), (bottom - 1, Unmapped), (map::END_INCLUSIVE, Unmapped),
    (bottom, Ram), (top - 1, Ram), (code_start(), Code),
    (code_end_exclusive() - 1, Code), (&raw const __bss_start as usize, Ram),
    (map::mmio::GPIO_START, Device), (map::mmio::PL011_UART_START, Device),
    #[cfg(feature = "bsp_rpi3")]
    (super::interrupt::bcm::BASE, Device),
    #[cfg(feature = "bsp_rpi3")]
    (super::interrupt::bcm::GPU_ROUTING, Device),
    #[cfg(feature = "bsp_rpi4")]
    (super::interrupt::gic::DIST, Device),
    #[cfg(feature = "bsp_rpi4")]
    (super::interrupt::gic::CPU, Device),
  ] {
    crate::memory::mmu::verify_translation(addr, mapping)?;
  }
  Ok(())
}
