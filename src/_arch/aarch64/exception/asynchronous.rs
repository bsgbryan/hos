// SPDX-License-Identifier: MIT OR Apache-2.0
//
// Copyright (c) 2018-2023 Andre Richter <andre.o.richter@gmail.com>
// Copyright (c) 2025 Bryan Maynard <bsgbryan@gmail.com>
// Modified for HOS; based on Rust Raspberry Pi OS Tutorials.

//! Architectural asynchronous exception handling
//! 
//! # Overview
//! 
//! Since modules are imported into generic modules using the path attribute,
//! the path of this file is: `crate::exception::asynchronous::arch_asynchronous`

use crate::exception::arch_exception::status::{DEBUG, SERROR, IRQ, FIQ, masked, mask_str};

#[inline]
fn is_masked(mask: u64) -> bool {
  let daif;
  unsafe { core::arch::asm!("mrs {}, DAIF", out(reg) daif, options(nostack, preserves_flags)) };
  masked(daif, mask)
}

pub struct Local;

impl crate::interrupt::LocalIrq for Local {
  fn masked(&self) -> bool { is_masked(IRQ) }

  fn mask(&self) {
    // No `nomem`: queue accesses must not move across the critical section.
    unsafe { core::arch::asm!("msr daifset, #2", options(nostack, preserves_flags)) }
  }

  fn unmask(&self) {
    unsafe { core::arch::asm!("msr daifclr, #2", "isb", options(nostack, preserves_flags)) }
  }

  fn wait(&self) {
    unsafe { core::arch::asm!("dsb sy", "wfi", options(nostack, preserves_flags)) }
  }
}

/// Print the AArch64 exception status
pub fn print_state() {
  use crate::info;

  info!("\tDebug:  {}", mask_str(is_masked(DEBUG)));
  info!("\tSError: {}", mask_str(is_masked(SERROR)));
  info!("\tIRQ:    {}", mask_str(is_masked(IRQ)));
  info!("\tFIQ:    {}", mask_str(is_masked(FIQ)));
}
