// SPDX-License-Identifier: MIT OR Apache-2.0
//
// Copyright (c) 2018-2023 Andre Richter <andre.o.richter@gmail.com>
// Copyright (c) 2025 Bryan Maynard <bsgbryan@gmail.com>
// Modified for HOS; based on Rust Raspberry Pi OS Tutorials.

use core::arch::asm;

#[inline(always)]
pub fn nop() {
  unsafe { asm!("nop", options(nomem, nostack, preserves_flags)) }
}

/// Wait for a possible change, not a guarantee that a condition is true.
/// Keep the memory clobber so the next acquire load follows the wait.
#[inline(always)]
pub fn wait_for_event() {
  unsafe { asm!("wfe", options(nostack, preserves_flags)) }
}

/// Complete pending device accesses before signalling or ending an interrupt.
#[inline(always)]
pub fn complete_accesses() {
  unsafe { asm!("dsb sy", options(nostack, preserves_flags)) }
}

pub fn wait_forever() -> ! {
  loop { wait_for_event() }
}
