// SPDX-License-Identifier: MIT OR Apache-2.0

//! On-target checks, compiled only into the timer test image.

use super::{arch_time::armed, time_manager};
use crate::{console::console, info};
use core::time::Duration;

pub(crate) fn test_timers() {
  let clock = time_manager();
  let ms = Duration::from_millis;
  assert_eq!(armed(), None);
  clock.sleep_for(Duration::ZERO).unwrap();
  clock.sleep_until(0).unwrap();
  assert!(clock.schedule_at(0).unwrap().is_ready());
  assert_eq!(armed(), None);

  let held: [_; 16] = core::array::from_fn(|_| clock.schedule_at(0).unwrap());
  assert!(matches!(clock.schedule_at(0), Err(super::TimerError::Full)));
  drop(held);

  let later = clock.deadline_after(ms(100)).unwrap();
  let last = clock.schedule_at(later).unwrap();
  let early = clock.deadline_after(ms(20)).unwrap();
  let first = clock.schedule_at(early).unwrap();
  let tied = clock.schedule_at(early).unwrap();
  assert_eq!(armed(), Some(early));
  first.wait();
  assert!(clock.now() >= early && tied.is_ready());
  tied.wait();
  assert_eq!(armed(), Some(later));
  last.wait();
  assert!(clock.now() >= later);
  assert_eq!(armed(), None);
  info!("Timer: ordered and tied deadlines delivered");

  let long = clock.deadline_after(ms(5000)).unwrap();
  let pending = clock.schedule_at(long).unwrap();
  let cancel = clock.schedule_at(long - 1).unwrap();
  assert_eq!(armed(), Some(long - 1));
  drop(cancel);
  assert_eq!(armed(), Some(long));
  drop(pending);
  assert_eq!(armed(), None);
  info!("Timer: cancelled and disarmed");

  // Serial input must be queued by its IRQ but cannot complete a timed sleep.
  info!("Timer: send byte during sleep");
  let intermediate = clock.schedule_at(clock.deadline_after(ms(75)).unwrap()).unwrap();
  let start = clock.now();
  clock.sleep_for(ms(150)).unwrap();
  let elapsed = clock.now() - start;
  assert!(intermediate.is_ready());
  assert_eq!(armed(), None);
  assert_eq!(console().try_read_char(), Some('T'));
  info!("Timer: elapsed {} ticks at {} Hz", elapsed, clock.frequency());
}
