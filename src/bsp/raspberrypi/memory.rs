// SPDX-License-Identifier: MIT OR Apache-2.0
//
// Copyright (c) 2018-2023 Andre Richter <andre.o.richter@gmail.com>
// Copyright (c) 2025 Bryan Maynard <bsgbryan@gmail.com>
// Modified for HOS; based on Rust Raspberry Pi OS Tutorials.

//! RPi memory management
//!
//! The physical memory layout.
//!
//! The Raspberry's firmware copies the kernel binary to 0x8_0000. The preceding region will be used
//! as the boot core's stack.
//!
//! +---------------------------------------+
//! | Unmapped stack guard                  | 0x0
//! +---------------------------------------+ 0x1_0000
//! |                                       |                                ^
//! | Boot-core Stack                       |                                | stack
//! |                                       |                                | growth
//! |                                       |                                | direction
//! +---------------------------------------+
//! |                                       | code_start @ 0x8_0000
//! | .text                                 |
//! | .rodata                               |
//! | .got                                  |
//! |                                       |
//! +---------------------------------------+
//! |                                       | code_end_exclusive
//! | .data                                 |
//! | .bss                                  |
//! |                                       |
//! +---------------------------------------+
//! |                                       |
//! |                                       |

pub mod mmu;

use core::cell::UnsafeCell;

// Symbols for the linker script
unsafe extern "Rust" {
  static __boot_core_stack_start: u8;
  static __boot_core_stack_end_exclusive: u8;
  static __worker_base: u8;
  static __kernel_end: u8;
  static __bss_start: u8;
  static __code_start:         UnsafeCell<()>;
  static __code_end_exclusive: UnsafeCell<()>;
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

pub(crate) fn worker_base() -> usize { &raw const __worker_base as usize }

pub(crate) fn kernel_end() -> usize { &raw const __kernel_end as usize }

pub(crate) const RAM_LIMIT: usize = map::mmio::START;

/// Start page address of the code segment
/// 
/// # Safety
/// 
/// Value is provided by the linker script and must be trusted as-is
#[inline(always)]
fn code_start() -> usize { unsafe { __code_start.get() as usize } }

/// Exclusive end page address of the code segment
/// 
/// # Safety
/// 
/// Value is provided by the linker script and must be trusted as-is
#[inline(always)]
fn code_end_exclusive() -> usize { unsafe { __code_end_exclusive.get() as usize } }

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
