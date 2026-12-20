// SPDX-License-Identifier: MIT OR Apache-2.0
//
// Copyright (c) 2021-2023 Andre Richter <andre.o.richter@gmail.com>
// Copyright (c) 2025 Bryan Maynard <bsgbryan@gmail.com>
// Modified for HOS; based on Rust Raspberry Pi OS Tutorials.

//! Architectural boot code.
//!
//! # Overview
//!
//! Since arch modules are imported into generic modules using the path attribute, the path of this
//! file is:
//!
//! crate::cpu::boot::arch_boot

use core::arch::global_asm;

#[path = "boot_controls.rs"]
mod controls;

// Assembly counterpart to this file.
global_asm!(
  include_str!("boot.s"),
  CONST_CURRENTEL_EL2 = const 0x8,
  CONST_CORE_ID_MASK = const 0b11,
);

/// The Rust entry point for the `kernal` binary
/// 
/// This is called from the assembly `_start` function
/// 
/// # Safety
/// 
/// - Exception return from EL2 must continue excution in EL1 with `kernel_init`
#[unsafe(no_mangle)]
pub unsafe extern "C" fn _start_rust(phys_boot_core_stack_end_exclusive_addr: u64, firmware: usize) -> ! {
  unsafe { prepare_el2_to_el1_transition(phys_boot_core_stack_end_exclusive_addr, crate::kernel_init); }

  // Use `eret` to "return" to EL1
  // This results in execution of `kernel_init` in EL1
  unsafe { core::arch::asm!("eret", in("x0") firmware, options(noreturn)) }
}

// The assembly entry selects a private stack and passes its core ID in x1.
#[unsafe(no_mangle)]
unsafe extern "C" fn _worker_rust(stack: u64, core: usize) -> ! {
  unsafe {
    prepare_el2_to_el1_transition(stack, crate::smp::worker_entry);
    core::arch::asm!("eret", in("x0") core, options(noreturn))
  }
}

/// Prepares the transition EL2 -> EL1
/// 
/// # Safety
/// 
/// - The boot core has zeroed `.bss` and this core owns its stack
/// - The hardware state of EL1 must be prepared in a sound way
#[inline(always)]
unsafe fn prepare_el2_to_el1_transition(stack: u64, entry: extern "C" fn(usize) -> !) {
  // Each core returns to its own EL1 entry, reusing its private EL2 stack.
  unsafe {
    core::arch::asm!(
      "msr cnthctl_el2, {timer}",
      "msr cntvoff_el2, xzr",
      "msr hcr_el2, {execution}",
      "msr spsr_el2, {status}",
      "msr elr_el2, {entry}",
      "msr sp_el1, {stack}",
      timer = in(reg) controls::CNTHCTL_EL2,
      execution = in(reg) controls::HCR_EL2,
      status = in(reg) controls::SPSR_EL2,
      entry = in(reg) entry as *const () as u64,
      stack = in(reg) stack,
      options(nostack, preserves_flags),
    );
  }
}