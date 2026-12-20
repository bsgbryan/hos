// SPDX-License-Identifier: MIT OR Apache-2.0
//
// Copyright (c) 2018-2023 Andre Richter <andre.o.richter@gmail.com>
// Copyright (c) 2025 Bryan Maynard <bsgbryan@gmail.com>
// Modified for HOS; based on Rust Raspberry Pi OS Tutorials.

#[unsafe(no_mangle)]
#[unsafe(link_section = ".text._start_arguments")]
pub static BOOT_CORE_ID: u64 = 0;

/// # Safety
/// Only core 0, with translation off and the Pi firmware spin table at 0xd8.
/// The image, BSS and final translation tables must already be visible.
pub(crate) unsafe fn release_workers() {
  unsafe extern "C" { fn _worker_start(); }
  let entry = _worker_start as *const () as u64;
  for core in 1..=3 {
    let slot = (0xd8 + 8 * core) as *mut u64;
    unsafe { slot.write_volatile(entry); }
  }
  unsafe { core::arch::asm!("dsb sy", "sev", options(nostack, preserves_flags)); }
}
