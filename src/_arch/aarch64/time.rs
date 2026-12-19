// SPDX-License-Identifier: MIT OR Apache-2.0
//
// Copyright (c) 2025 Bryan Maynard <bsgbryan@gmail.com>

//! Architectural timer primitives
//! 
//! # Overview
//! 
//! Since arch modules are imported into generic modules using the path attribute,
//! the path of this file is: `crate::time::arch_time`

use core::{
  num:: {
    NonZeroU128,
    NonZeroU32,
    NonZeroU64,
  },
  ops::{
    Add,
    Div,
  },
  time::Duration,
};

use aarch64_cpu::{
  asm::barrier,
  registers::*,
};
use tock_registers::interfaces::Readable;

#[cfg(feature = "bsp_rpi3")]
use crate::warn;

const NANOSEC_PER_SEC: NonZeroU64 = NonZeroU64::new(1_000_000_000).unwrap();

#[derive(Copy, Clone, PartialOrd, PartialEq)]
struct GenericTimerCounterValue(u64);

fn arch_timer_counter_frequency() -> NonZeroU32 {
  NonZeroU32::new(CNTFRQ_EL0.get() as u32).expect("Missing counter frequency")
}

impl GenericTimerCounterValue {
  pub const MAX: Self = GenericTimerCounterValue(u64::MAX);
}

impl Add for GenericTimerCounterValue {
  type Output = Self;

  fn add(self, other: Self) -> Self {
    GenericTimerCounterValue(self.0.wrapping_add(other.0))
  }
}

impl From<GenericTimerCounterValue> for Duration {
  fn from(counter_value: GenericTimerCounterValue) -> Self {
    crate::common::counter_duration(counter_value.0, arch_timer_counter_frequency())
  }
}

fn max_duration() -> Duration {
  Duration::from(GenericTimerCounterValue::MAX)
}

impl TryFrom<Duration> for GenericTimerCounterValue {
  type Error = &'static str;

  fn try_from(duration: Duration) -> Result<Self, Self::Error> {
    if duration < resolution() { return Ok(GenericTimerCounterValue(0)); }

    if duration > max_duration() { return Err("Conversion error; Duration too big"); }

    let frequency: u128 = u32::from(arch_timer_counter_frequency()) as u128;
    let duration: u128 = duration.as_nanos();

    // This is safe because frequency can never be greater than `u32::MAX` and `(Duration::MAX.as_nanos() * u32::MAX) < u128::MAX`
    let counter_value = unsafe { duration.unchecked_mul(frequency) }.div(NonZeroU128::from(NANOSEC_PER_SEC));

    // Since we checked above that we are <= max_duration() just cast to u64
    Ok(GenericTimerCounterValue(counter_value as u64))
  }
}

#[inline(always)]
fn read_cntpct() -> GenericTimerCounterValue {
  // Don't let the counter be read ahead of time due to out-of-order execution
  barrier::isb(barrier::SY);
  let cnt = CNTPCT_EL0.get();

  GenericTimerCounterValue(cnt)
}

/// The timer's resolution
pub fn resolution() -> Duration {
  Duration::from(GenericTimerCounterValue(1))
}

/// The uptime since device power-on
/// This includes time consumed by firmware and bootloaders
pub fn uptime() -> Duration {
  read_cntpct().into()
}

/// Spin for a given duration
#[cfg(feature = "bsp_rpi3")]
pub fn spin_for(duration: Duration) {
  let curr_counter_value = read_cntpct();

  let counter_value_delta: GenericTimerCounterValue = match duration.try_into() {
    Err(msg) => {
      warn!("spin_for: {} - skipping", msg);
      return;
    }
    Ok(val) => val,
  };

  let counter_value_target = curr_counter_value + counter_value_delta;

  // Busy wait
  // Read CNTPCT_EL0 directly to avoid the ISB that is part of [`read_cntpct`]
  while GenericTimerCounterValue(CNTPCT_EL0.get()) < counter_value_target {}
}
