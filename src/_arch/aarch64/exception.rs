// SPDX-License-Identifier: MIT OR Apache-2.0
//
// Copyright (c) 2018-2023 Andre Richter <andre.o.richter@gmail.com>
// Copyright (c) 2025 Bryan Maynard <bsgbryan@gmail.com>
// Modified for HOS; based on Rust Raspberry Pi OS Tutorials.

//! Architectural synchronous and asynchronous exception handling
//! 
//! # Overview
//! 
//! Since modules are imported into generic modules using the path attribute,
//! the path of this file is: `crate::exception::arch_asynchronous`

use core::{
  arch::{asm, global_asm},
  cell::UnsafeCell,
  fmt::{
    Display,
    Formatter,
    Result,
  },
};

#[path = "exception/status.rs"]
pub(super) mod status;

use status::ExceptionContext;
use crate::exception::PrivilegeLevel;

global_asm!(include_str!("exception.s"));

#[inline]
fn read_far() -> u64 {
  let address;
  unsafe { asm!("mrs {}, FAR_EL1", out(reg) address, options(nostack, preserves_flags)) };
  address
}

impl Display for ExceptionContext {
  fn fmt(&self, f: &mut Formatter<'_>) -> Result {
    self.write_to(f, read_far)
  }
}

/// Prints verbose infomration about the exception and then panics
fn default_exception_handler(exc: &ExceptionContext) {
  panic!("CPU Exception:\n\n{}", exc);
}

#[unsafe(no_mangle)]
extern "C" fn current_el0_synchronous(_e: &mut ExceptionContext) {
  panic!("Should not be here: Use of SP_EL0 is EL1 is not supported")
}

#[unsafe(no_mangle)]
extern "C" fn current_el0_irq(_e: &mut ExceptionContext) {
  panic!("Should not be here: Use of SP_EL0 is EL1 is not supported")
}
#[unsafe(no_mangle)]
extern "C" fn current_el0_serror(_e: &mut ExceptionContext) {
  panic!("Should not be here: Use of SP_EL0 is EL1 is not supported")
}

#[unsafe(no_mangle)]
extern "C" fn current_elx_synchronous(e: &mut ExceptionContext) {
  #[cfg(feature = "exception_test")]
  if e.elr_el1 == __test_read as *const () as u64
    && e.esr_el1.current_data_abort()
    && read_far() == 8 << 30
  {
    e.elr_el1 += 4;
    e.gpr[0] = 0; // Return a sentinel instead of the original address.
    return;
  }

  default_exception_handler(e);
}

#[unsafe(no_mangle)]
extern "C" fn current_elx_irq(e: &mut ExceptionContext) {
  if let Err(source) = crate::bsp::driver::handle_irq() {
    panic!("Unexpected IRQ source {source:#x}\n{e}");
  }
}

#[unsafe(no_mangle)]
extern "C" fn current_elx_serror(e: &mut ExceptionContext) {
  default_exception_handler(e);
}

#[unsafe(no_mangle)]
extern "C" fn lower_aarch64_synchronous(e: &mut ExceptionContext) {
  default_exception_handler(e);
}

#[unsafe(no_mangle)]
extern "C" fn lower_aarch64_irq(e: &mut ExceptionContext) {
  default_exception_handler(e);
}

#[unsafe(no_mangle)]
extern "C" fn lower_aarch64_serror(e: &mut ExceptionContext) {
  default_exception_handler(e);
}

#[unsafe(no_mangle)]
extern "C" fn lower_aarch32_synchronous(e: &mut ExceptionContext) {
  default_exception_handler(e);
}

#[unsafe(no_mangle)]
extern "C" fn lower_aarch32_irq(e: &mut ExceptionContext) {
  default_exception_handler(e);
}

#[unsafe(no_mangle)]
extern "C" fn lower_aarch32_serror(e: &mut ExceptionContext) {
  default_exception_handler(e);
}

/// The Processing Element's current privilege level
pub fn current_privilege_level() -> (PrivilegeLevel, &'static str) {
  let raw;
  unsafe { asm!("mrs {}, CurrentEL", out(reg) raw, options(nostack, preserves_flags)) };

  match status::current_el(raw) {
    2 => (PrivilegeLevel::Hypervisor, "EL2"),
    1 => (PrivilegeLevel::Kernel, "EL1"),
    0 => (PrivilegeLevel::User, "EL0"),
    _ => (PrivilegeLevel::Unknown, "Unknown"),
  }
}

/// Initialize exception handling by setting the Exception Vector Base Address Register
/// 
/// # Safety
/// 
/// - Changes the hardware state of the executing core
/// - The vector table and the symbol `__exception_vector_table_start` from the assembly script must adhere to the alignment and size constraints demanded by the ARMv8-A Architecture Rerence Manual
pub fn handling_init() {
  // Provided by exception.s
  unsafe extern "Rust" {
    unsafe static __exception_vector_table_start: UnsafeCell<()>;
  }

  // Synchronize the new vector base before executing subsequent instructions.
  unsafe {
    asm!("msr VBAR_EL1, {}", "isb", in(reg) __exception_vector_table_start.get(),
         options(nostack, preserves_flags));
  }
}

// Faulting loads belong in assembly, not Rust pointer dereferences. Only the
// first probe at this precise instruction may resume in the test image.
#[cfg(feature = "exception_test")]
global_asm!(".pushsection .text.test_read, \"ax\"", "__test_read:", "ldr xzr, [x0]", "ret", ".popsection");

#[cfg(feature = "exception_test")]
unsafe extern "C" {
  fn __test_read(address: u64) -> u64;
}

#[cfg(feature = "exception_test")]
pub fn test_faults() {
  assert_eq!(unsafe { __test_read(8 << 30) }, 0, "Expected recovery via exception vector");
  crate::info!("Recovered from 8 GiB data abort");
  unsafe { __test_read(9 << 30) };
  panic!("Expected fatal data abort");
}
