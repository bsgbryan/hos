// SPDX-License-Identifier: MIT OR Apache-2.0

//! Statically composed, boot-core cooperative runtime.

mod scheduler;
pub(crate) mod completion;
#[cfg(feature = "channel_test")]
mod channel_test;
mod echo;
#[cfg(feature = "scheduler_test")]
mod self_test;

use crate::{
  console::interface::All,
  exception::asynchronous::Local,
  time::{Alarm, TimeManager, TimerError, time_manager},
};
use scheduler::{Clock, ReadySet, Scheduler, Task};

static READY: ReadySet = ReadySet::new();
const CONSOLE: u64 = 1 << 0;

pub fn wake_console() { READY.publish(CONSOLE); }
pub fn wake_tasks(bits: u64) { READY.publish(bits); }

impl Clock for TimeManager {
  type Alarm = Alarm;
  type Error = TimerError;

  fn now(&self) -> u64 { TimeManager::now(self) }
  fn arm(&self, bit: u64, at: u64) -> Result<Alarm, TimerError> {
    self.schedule_wake(at, bit)
  }
}

fn dispatch<const N: usize>(scheduler: &mut Scheduler<'_, TimeManager, N>) {
  if let Err((id, error)) = scheduler.round(&Local) {
    panic!("Task {id} could not arm its wakeup: {error:?}");
  }
}

pub fn run(uart: &'static dyn All) -> ! {
  let clock = time_manager();
  let mut state = echo::Echo::default();
  let mut echo = || state.step(
    || uart.try_read_char(),
    |c| uart.try_write_char(c),
    // 8N1: one 10-bit frame at 921600 baud, rounded up to microseconds.
    || clock.deadline_after(core::time::Duration::from_micros(11)).expect("TX retry deadline"),
  );
  let budget = u64::from(clock.frequency().get()).div_ceil(1000); // 1 ms

  let mut completions = completion::task();
  #[cfg(feature = "channel_test")]
  channel_test::start();

  #[cfg(feature = "scheduler_test")]
  self_test::run(&mut echo, &mut completions, budget);

  #[cfg(not(feature = "scheduler_test"))]
  {
    let mut scheduler = Scheduler::new(&READY, clock, [
      Task::new(budget, &mut echo),
      Task::new(budget, &mut completions),
    ]);
    crate::info!("HOS ready: UART echo");
    loop { dispatch(&mut scheduler); }
  }
}
