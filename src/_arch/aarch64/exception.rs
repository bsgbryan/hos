// SPDX-License-Identifier: MIT OR Apache-2.0
//
// Copyright (c) 2018-2023 Andre Richter <andre.o.richter@gmail.com>
// Copyright (c) 2025 Bryan Maynard <bsgbryan@gmail.com>
// Modified for HOS; based on Rust Raspberry Pi OS Tutorials.

//! HOS EL1 trap boundary. Slot numbering follows Arm DDI 0487;
//! the frame is shared with exception.s, not a compiler interrupt ABI.

use core::{arch::{asm, global_asm}, fmt, mem::{offset_of, size_of}};
use crate::exception::PrivilegeLevel;

#[path = "exception/status.rs"]
pub(super) mod status;
use status::{ExceptionContext, Route};

const _: () = {
  assert!(offset_of!(ExceptionContext, gpr) == 0);
  assert!(offset_of!(ExceptionContext, lr) == 30 * 8);
  assert!(offset_of!(ExceptionContext, elr_el1) == offset_of!(ExceptionContext, lr) + 8);
  assert!(size_of::<ExceptionContext>().is_multiple_of(16));
};

global_asm!(
  include_str!("exception.s"),
  bytes = const size_of::<ExceptionContext>(),
  link = const offset_of!(ExceptionContext, lr),
  status = const offset_of!(ExceptionContext, spsr_el1),
  dispatch = sym dispatch,
);

#[inline]
fn read_far() -> u64 {
  let address;
  unsafe { asm!("mrs {}, FAR_EL1", out(reg) address, options(nostack, preserves_flags)) };
  address
}

impl fmt::Display for ExceptionContext {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    self.write_to(f, read_far)
  }
}

extern "C" fn dispatch(frame: &mut ExceptionContext, slot: usize) {
  match status::route(slot) {
    Route::Irq => {
      if let Err(source) = crate::bsp::driver::handle_irq() {
        panic!("Unexpected IRQ source {source:#x}\n{frame}");
      }
      return;
    }
    Route::Synchronous => {
      #[cfg(feature = "exception_test")]
      if frame.elr_el1 == __test_read as *const () as u64
        && frame.esr_el1.current_data_abort() && read_far() == 8 << 30
      {
        frame.elr_el1 += 4;
        frame.gpr[0] = 0;
        return;
      }
    }
    Route::UnsupportedStack => panic!("Use of SP_EL0 at EL1 is not supported"),
    Route::Fatal => {}
  }
  panic!("CPU Exception:\n\n{frame}");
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

/// Install the linker-checked vector page on this core before unmasking IRQ.
pub fn handling_init() {
  unsafe extern "C" { static __exception_vector_table_start: u8; }
  unsafe {
    asm!("msr VBAR_EL1, {}", "isb", in(reg) &raw const __exception_vector_table_start,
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
  // A leaked frame per return would exhaust the seven-page primary stack.
  for _ in 0..2048 {
    assert_eq!(unsafe { __test_read(8 << 30) }, 0, "Expected recovery via exception vector");
  }
  crate::info!("Recovered from 8 GiB data abort");
  unsafe { __test_read(9 << 30) };
  panic!("Expected fatal data abort");
}
