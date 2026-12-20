// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2018-2023 Andre Richter <andre.o.richter@gmail.com>
// Copyright (c) 2025 Bryan Maynard <bsgbryan@gmail.com>
// Modified for HOS; based on Rust Raspberry Pi OS Tutorials.

//! EL1 non-secure physical timer. EL2 grants counter and comparator access at boot.

use core::num::NonZeroU32;
use aarch64_cpu::{asm::barrier, registers::*};
use tock_registers::interfaces::{Readable, Writeable};

pub fn frequency() -> NonZeroU32 {
  NonZeroU32::new(CNTFRQ_EL0.get() as u32).expect("Missing counter frequency")
}

#[inline(always)]
pub fn now() -> u64 {
  barrier::isb(barrier::SY);
  CNTPCT_EL0.get()
}

/// Replacing an expired compare with a future value deasserts the level IRQ.
/// With no work, disable the comparator, not the free-running counter.
pub fn program(next: Option<u64>) {
  if let Some(at) = next {
    CNTP_CVAL_EL0.set(at);
    CNTP_CTL_EL0.write(CNTP_CTL_EL0::ENABLE::SET + CNTP_CTL_EL0::IMASK::CLEAR);
  } else {
    CNTP_CTL_EL0.set(0);
  }
  barrier::isb(barrier::SY);
}

#[cfg(feature = "bsp_rpi3")]
pub fn spin_ticks(ticks: u64) {
  let start = now();
  while CNTPCT_EL0.get().wrapping_sub(start) < ticks { core::hint::spin_loop(); }
}

#[cfg(feature = "timer_test")]
pub fn armed() -> Option<u64> {
  CNTP_CTL_EL0.is_set(CNTP_CTL_EL0::ENABLE).then(|| CNTP_CVAL_EL0.get())
}
