// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2020-2023 Andre Richter <andre.o.richter@gmail.com>
// Copyright (c) 2025 Bryan Maynard <bsgbryan@gmail.com>
// Modified for HOS; based on Rust Raspberry Pi OS Tutorials.

//! Tickless boot-core timers. Absolute times are physical counter ticks, not CPU cycles.

#[path = "_arch/aarch64/time.rs"]
mod arch_time;
mod deadline;

#[cfg(feature = "timer_test")]
mod self_test;
#[cfg(feature = "timer_test")]
pub(crate) use self_test::test_timers;

use core::{num::NonZeroU32, time::Duration};
use crate::{
  exception::asynchronous::Local,
  interrupt::LocalIrq,
  synchronization::{BootLock, interface::Mutex},
};
use deadline::Deadlines;
pub use deadline::TimerError;

/// System clock and one-shot alarm service.
pub struct TimeManager;

static TIME_MANAGER: TimeManager = TimeManager;
static DEADLINES: BootLock<Deadlines<16>> = BootLock::new(Deadlines::new());

/// Access the system time service.
pub fn time_manager() -> &'static TimeManager { &TIME_MANAGER }

/// Called once before the controller is enabled, with local IRQs masked.
pub(crate) fn init() { arch_time::program(None); }

/// IRQ entry masks local interrupts. Never run user code or convert durations here.
pub(crate) fn handle_irq() {
  let ready = DEADLINES.lock(|queue| queue.expire(arch_time::now(), arch_time::program));
  crate::runtime::wake_tasks(ready);
}

/// A boot-core-only slot. The marker prevents sending or sharing it with workers.
/// Dropping an alarm cancels it and frees the slot.
#[must_use = "dropping the alarm cancels it"]
pub struct Alarm { id: usize, local: core::marker::PhantomData<*mut ()> }

impl Alarm {
  /// True after the deadline has been delivered; this does not consume the alarm.
  pub fn is_ready(&self) -> bool {
    Local.with_masked(|| DEADLINES.lock(|queue| queue.ready(self.id)))
  }

  /// Sleep until this alarm fires, then release its slot. Requires IRQs enabled.
  pub fn wait(self) {
    Local.wait_for(|| DEADLINES.lock(|queue| queue.ready(self.id).then_some(())));
  }
}

impl Drop for Alarm {
  fn drop(&mut self) {
    Local.with_masked(|| DEADLINES.lock(|queue| queue.release(self.id, arch_time::program)));
  }
}

impl TimeManager {
  /// Counter ticks per second, independent of CPU clock scaling.
  pub fn frequency(&self) -> NonZeroU32 { arch_time::frequency() }

  /// Physical counter value sampled after an instruction barrier.
  pub fn now(&self) -> u64 { arch_time::now() }

  /// The timer's resolution, truncated to nanoseconds.
  pub fn resolution(&self) -> Duration { crate::common::counter_duration(1, self.frequency()) }

  /// Time since device power-on, including firmware and bootloaders.
  pub fn uptime(&self) -> Duration { crate::common::counter_duration(self.now(), self.frequency()) }

  /// Compute an absolute counter value, rounding fractional ticks up.
  /// Reject overflow and intervals spanning a possible 56-bit counter wrap.
  pub fn deadline_after(&self, duration: Duration) -> Result<u64, TimerError> {
    deadline::after(self.now(), duration, self.frequency())
  }

  /// Reserve one of 16 slots. Deadlines already reached are immediately ready.
  /// Future deadlines may not cross a 56-bit physical counter boundary.
  pub fn schedule_at(&self, at: u64) -> Result<Alarm, TimerError> {
    self.schedule_wake(at, 0)
  }

  pub(crate) fn schedule_wake(&self, at: u64, bit: u64) -> Result<Alarm, TimerError> {
    deadline::check_owner(crate::smp::current_core())?;
    Local.with_masked(|| DEADLINES.lock(|queue| {
      let id = queue.schedule(self.now(), at, arch_time::program)?;
      if bit != 0 { crate::runtime::wake_tasks(queue.subscribe(id, bit)); }
      Ok(Alarm { id, local: core::marker::PhantomData })
    }))
  }

  /// Wait for an absolute deadline without polling. Requires IRQs enabled.
  pub fn sleep_until(&self, at: u64) -> Result<(), TimerError> {
    if at > self.now() { self.schedule_at(at)?.wait(); }
    Ok(())
  }

  /// Wait for a relative delay without polling. Other IRQs remain serviceable.
  pub fn sleep_for(&self, duration: Duration) -> Result<(), TimerError> {
    self.sleep_until(self.deadline_after(duration)?)
  }

  /// Pi 3 GPIO pull setup needs microsecond delays before IRQ routing exists.
  #[cfg(feature = "bsp_rpi3")]
  pub(crate) fn spin_for(&self, duration: Duration) {
    let ticks = deadline::ticks(duration, self.frequency()).expect("GPIO delay out of range");
    arch_time::spin_ticks(ticks);
  }
}
