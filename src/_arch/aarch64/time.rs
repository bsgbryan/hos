// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2018-2023 Andre Richter <andre.o.richter@gmail.com>
// Copyright (c) 2025 Bryan Maynard <bsgbryan@gmail.com>
// Modified for HOS; based on Rust Raspberry Pi OS Tutorials.

//! EL1 non-secure physical timer. EL2 grants counter and comparator access at boot.

use core::{arch::asm, num::NonZeroU32};

#[path = "timer_controls.rs"]
mod controls;

pub fn frequency() -> NonZeroU32 {
  let hz: u64;
  unsafe { asm!("mrs {}, cntfrq_el0", out(reg) hz, options(nostack, preserves_flags)) };
  controls::frequency(hz)
}

#[inline(always)]
fn counter() -> u64 {
  let ticks: u64;
  unsafe { asm!("mrs {}, cntpct_el0", out(reg) ticks, options(nostack, preserves_flags)) };
  ticks
}

#[inline(always)]
pub fn now() -> u64 {
  unsafe { asm!("isb", options(nostack, preserves_flags)) };
  counter()
}

/// Replacing an expired compare with a future value deasserts the level IRQ.
/// With no work, disable the comparator, not the free-running counter.
pub fn program(next: Option<u64>) {
  unsafe {
    if let Some(at) = next {
      asm!("msr cntp_cval_el0, {}", in(reg) at, options(nostack, preserves_flags));
    }
    asm!("msr cntp_ctl_el0, {}", "isb", in(reg) controls::control(next), options(nostack, preserves_flags));
  }
}

#[cfg(feature = "bsp_rpi3")]
pub fn spin_ticks(ticks: u64) {
  let start = now();
  while counter().wrapping_sub(start) < ticks { core::hint::spin_loop(); }
}

#[cfg(feature = "timer_test")]
pub fn armed() -> Option<u64> {
  let ctl: u64;
  unsafe { asm!("mrs {}, cntp_ctl_el0", out(reg) ctl, options(nostack, preserves_flags)) };
  (ctl & controls::ENABLE != 0).then(|| {
    let at: u64;
    unsafe { asm!("mrs {}, cntp_cval_el0", out(reg) at, options(nostack, preserves_flags)) };
    at
  })
}
