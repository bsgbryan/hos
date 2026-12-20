// SPDX-License-Identifier: MIT OR Apache-2.0

//! Foreground task state is never borrowed by an IRQ. Only the ready bits are shared.

use core::sync::atomic::{AtomicU64, Ordering};
use crate::interrupt::LocalIrq;

pub struct ReadySet(AtomicU64);

impl ReadySet {
  pub const fn new() -> Self { Self(AtomicU64::new(0)) }

  /// Bits coalesce notifications, not data. Producers retain data in their own queues.
  pub fn publish(&self, bits: u64) {
    if bits != 0 { self.0.fetch_or(bits, Ordering::Release); }
  }

  /// Publish before the doorbell. A still-pending bit already guarantees a
  /// turn or an outstanding notification, even across a concurrent snapshot.
  pub fn publish_and_notify(&self, bit: u64, notify: impl FnOnce()) {
    debug_assert!(bit.is_power_of_two());
    if self.0.fetch_or(bit, Ordering::Release) & bit == 0 { notify(); }
  }

  fn take(&self) -> Option<u64> {
    let bits = self.0.swap(0, Ordering::Acquire);
    (bits != 0).then_some(bits)
  }
}

pub trait Clock {
  /// Dropping the handle cancels a pending notification and releases its slot.
  type Alarm;
  type Error;
  fn now(&self) -> u64;
  fn arm(&self, bit: u64, at: u64) -> Result<Self::Alarm, Self::Error>;
}

#[derive(Debug, Eq, PartialEq)]
pub enum Step {
  Wait,
  Yield,
  SleepUntil(u64),
}

#[derive(Default)]
pub struct Stats {
  pub runs: u64,
  pub total_ticks: u64,
  pub max_ticks: u64,
  pub overruns: u64,
}

pub struct Task<'a> {
  run: &'a mut dyn FnMut() -> Step,
  budget: u64,
  pub stats: Stats,
}

impl<'a> Task<'a> {
  pub fn new(budget: u64, run: &'a mut dyn FnMut() -> Step) -> Self {
    assert!(budget > 0, "Task budget must be positive");
    Self { run, budget, stats: Stats::default() }
  }
}

/// The array index is the permanent task ID. Only the foreground owns callbacks
/// and alarm handles, so no scheduler lock is held while application code runs.
pub struct Scheduler<'a, C: Clock, const N: usize> {
  pub tasks: [Task<'a>; N],
  alarms: [Option<C::Alarm>; N],
  ready: &'a ReadySet,
  clock: &'a C,
}

impl<'a, C: Clock, const N: usize> Scheduler<'a, C, N> {
  pub fn new(ready: &'a ReadySet, clock: &'a C, tasks: [Task<'a>; N]) -> Self {
    assert!((1..=64).contains(&N), "Expected 1 to 64 tasks");
    Self { tasks, alarms: [const { None }; N], ready, clock }
  }

  /// Process one snapshot, once per set bit. A yield or concurrent IRQ always
  /// lands in the next snapshot, even if its task has not run yet in this one.
  pub fn round(&mut self, irq: &impl LocalIrq) -> Result<(), (usize, C::Error)> {
    let mut pending = irq.wait_for(|| self.ready.take());
    while pending != 0 {
      let id = pending.trailing_zeros() as usize;
      assert!(id < N, "Wake for unregistered task {id}");
      pending &= pending - 1;
      let bit = 1u64 << id;
      let task = &mut self.tasks[id];
      // An external notification can wake a sleeper before its timeout.
      self.alarms[id] = None;
      let start = self.clock.now();
      let step = (task.run)();
      let elapsed = self.clock.now().wrapping_sub(start);
      let stats = &mut task.stats;
      stats.runs = stats.runs.saturating_add(1);
      stats.total_ticks = stats.total_ticks.saturating_add(elapsed);
      stats.max_ticks = stats.max_ticks.max(elapsed);
      if elapsed > task.budget { stats.overruns = stats.overruns.saturating_add(1); }

      match step {
        Step::Wait => {}
        Step::Yield => self.ready.publish(bit),
        Step::SleepUntil(at) => match self.clock.arm(bit, at) {
          Ok(alarm) => self.alarms[id] = Some(alarm),
          Err(error) => {
            // Do not lose work belonging to other tasks or retry indefinitely.
            self.ready.publish(pending);
            return Err((id, error));
          }
        },
      }
    }
    Ok(())
  }
}
