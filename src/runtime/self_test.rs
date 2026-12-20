// SPDX-License-Identifier: MIT OR Apache-2.0

//! Exercise the same dispatcher, alarm table and UART task as normal boot.

use super::{READY, Scheduler, Task, dispatch, scheduler::Step};
use crate::{info, time::time_manager};
use core::time::Duration;

pub(super) fn run(
  echo: &mut dyn FnMut() -> Step, completions: &mut dyn FnMut() -> Step,
  io: &mut dyn FnMut() -> Step, block: &mut dyn FnMut() -> Step,
  fs: &mut dyn FnMut() -> Step, ecs: &mut dyn FnMut() -> Step, budget: u64,
) -> ! {
  let clock = time_manager();
  let at = clock.deadline_after(Duration::from_millis(250)).unwrap();
  let mut count = 0;
  let mut first = || {
    count += 1;
    match count {
      1 => { info!("Scheduler: first yields"); Step::Yield }
      2 => { info!("Scheduler: send byte while sleeping"); Step::SleepUntil(at) }
      3 => { assert!(clock.now() >= at); Step::Wait }
      _ => panic!("Unexpected first task wake"),
    }
  };
  let mut started = false;
  let mut second = || {
    if started {
      assert!(clock.now() >= at);
      Step::Wait
    } else {
      started = true;
      info!("Scheduler: second runs");
      Step::SleepUntil(at)
    }
  };
  #[cfg(feature = "graphics")]
  let mut draw = super::render;
  let mut scheduler = Scheduler::new(&READY, clock, [
    Task::new(budget, echo),
    Task::new(budget, completions),
    Task::new(budget, io),
    Task::new(budget, block),
    Task::new(budget, fs),
    Task::new(budget, ecs),
    Task::new(1, &mut first), // Deliberately exceed this budget with a log message.
    Task::new(budget, &mut second),
    #[cfg(feature = "graphics")]
    Task::new(budget, &mut draw),
  ]);
  READY.publish(0b11000000);
  while scheduler.tasks[6].stats.runs < 3 { dispatch(&mut scheduler); }
  let stats = &scheduler.tasks[6].stats;
  assert!(stats.overruns > 0 && stats.total_ticks >= stats.max_ticks);
  assert_eq!(scheduler.tasks[7].stats.runs, 2);
  assert!(scheduler.tasks[0].stats.runs > 0);
  info!("Scheduler: tied wakeups, UART and overrun accounting verified");
  info!("HOS ready: UART echo");
  loop { dispatch(&mut scheduler); }
}
