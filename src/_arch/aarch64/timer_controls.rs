// SPDX-License-Identifier: MIT OR Apache-2.0

use core::num::NonZeroU32;

pub fn frequency(cntfrq: u64) -> NonZeroU32 {
  NonZeroU32::new(cntfrq as u32).expect("Missing counter frequency")
}

// CNTP_CTL_EL0: ENABLE[0], IMASK[1] clear, ISTATUS[2] read-only.
pub const ENABLE: u64 = 1;

pub const fn control(next: Option<u64>) -> u64 {
  if next.is_some() { ENABLE } else { 0 }
}
