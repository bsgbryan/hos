// SPDX-License-Identifier: MIT OR Apache-2.0

use crate::deadline::{Deadlines, TimerError::*, after, ticks};
use std::{num::NonZeroU32, time::Duration};

#[test]
fn only_the_boot_core_can_manage_alarms() {
  assert_eq!(crate::deadline::check_owner(0), Ok(()));
  for core in [1, 2, 3, usize::MAX] { assert_eq!(crate::deadline::check_owner(core), Err(WrongCore)); }
}

fn hz(value: u32) -> NonZeroU32 { NonZeroU32::new(value).unwrap() }

fn unchanged(next: Option<u64>) { panic!("Unexpected comparator write: {next:?}"); }

#[test]
#[should_panic(expected = "Cannot subscribe to a free alarm")]
fn released_slots_cannot_receive_new_subscribers() {
  let mut queue = Deadlines::<1>::new();
  let id = queue.schedule(0, 1, |_| {}).unwrap();
  queue.release(id, |_| {});
  queue.subscribe(id, 1);
}

#[test]
fn tied_deadlines_publish_task_bits_once_and_ignore_ordinary_alarms() {
  let mut queue = Deadlines::<4>::new();
  let [a, b, later, _ordinary] = [10, 10, 20, 10].map(|at| queue.schedule(0, at, |_| {}).unwrap());
  assert_eq!(queue.subscribe(a, 1), 0);
  assert_eq!(queue.subscribe(b, 1 << 63), 0);
  assert_eq!(queue.subscribe(later, 2), 0);
  assert_eq!(queue.expire(9, unchanged), 0);
  assert_eq!(queue.expire(10, |_| {}), (1 << 63) | 1);
  assert_eq!(queue.expire(11, unchanged), 0);
  assert_eq!(queue.expire(20, |_| {}), 2);
  assert_eq!(queue.expire(30, unchanged), 0);
}

#[test]
fn immediate_subscriptions_wake_without_irq_and_cancelled_slots_forget_their_owner() {
  let mut queue = Deadlines::<1>::new();
  let id = queue.schedule(10, 10, unchanged).unwrap();
  assert_eq!(queue.subscribe(id, 4), 4);
  queue.release(id, unchanged);
  let id = queue.schedule(10, 20, |_| {}).unwrap();
  assert_eq!(queue.subscribe(id, 8), 0);
  queue.release(id, |_| {});
  assert_eq!(queue.schedule(10, 30, |_| {}), Ok(id));
  assert_eq!(queue.expire(20, unchanged), 0);
  assert_eq!(queue.expire(30, |_| {}), 0);
}

#[test]
fn relative_delays_round_up_even_below_one_tick() {
  assert_eq!(ticks(Duration::ZERO, hz(3)), Ok(0));
  assert_eq!(ticks(Duration::from_nanos(1), hz(3)), Ok(1));
  assert_eq!(ticks(Duration::from_micros(1), hz(19_200_000)), Ok(20));
  assert_eq!(ticks(Duration::from_nanos(16), hz(62_500_000)), Ok(1));
  assert_eq!(ticks(Duration::from_nanos(17), hz(62_500_000)), Ok(2));
  assert_eq!(after(42, Duration::new(2, 999_999_999), hz(3)), Ok(51));
}

#[test]
fn conversion_matches_wide_integer_reference_at_boundaries() {
  for freq in [1, 3, 19_200_000, 62_500_000, u32::MAX] {
    for seconds in [0, 1, u64::MAX / u64::from(freq), u64::MAX] {
      for nanos in [0, 1, 500_000_000, 999_999_999] {
        let duration = Duration::new(seconds, nanos);
        let wide = (duration.as_nanos() * u128::from(freq)).div_ceil(1_000_000_000);
        assert_eq!(ticks(duration, hz(freq)), u64::try_from(wide).map_err(|_| OutOfRange));
      }
    }
  }
}

#[test]
fn relative_and_absolute_deadlines_reject_wrap_without_mutating_queue() {
  let end = (1u64 << 56) - 1;
  assert_eq!(after(end - 1, Duration::from_secs(1), hz(1)), Ok(end));
  assert_eq!(after(end, Duration::from_nanos(1), hz(1)), Err(OutOfRange));
  assert_eq!(after(u64::MAX, Duration::from_secs(1), hz(1)), Err(OutOfRange));
  let mut queue = Deadlines::<1>::new();
  assert_eq!(queue.schedule(end - 1, end + 1, unchanged), Err(OutOfRange));
  assert_eq!(queue.schedule(end - 1, end, |at| assert_eq!(at, Some(end))), Ok(0));
}

#[test]
fn past_and_present_deadlines_are_ready_without_arming() {
  let mut queue = Deadlines::<2>::new();
  for at in [0, 100] {
    let id = queue.schedule(100, at, unchanged).unwrap();
    assert!(queue.ready(id));
    assert!(queue.ready(id));
    queue.release(id, unchanged);
  }
  queue.expire(200, unchanged);
}

#[test]
fn only_changes_to_the_earliest_deadline_program_the_counter() {
  let mut writes = vec![];
  let mut queue = Deadlines::<4>::new();
  let middle = queue.schedule(0, 20, |next| writes.push(next)).unwrap();
  let last = queue.schedule(0, 30, unchanged).unwrap();
  let first = queue.schedule(0, 10, |next| writes.push(next)).unwrap();
  queue.expire(9, unchanged);
  assert!(!queue.ready(first));
  queue.expire(10, |next| writes.push(next));
  assert!(queue.ready(first));
  assert!(!queue.ready(middle));
  queue.release(first, unchanged);
  queue.expire(20, |next| writes.push(next));
  assert!(queue.ready(middle));
  assert!(!queue.ready(last));
  queue.expire(30, |next| writes.push(next));
  assert!(queue.ready(last));
  queue.expire(31, unchanged);
  assert_eq!(writes, [Some(20), Some(10), Some(20), Some(30), None]);
}

#[test]
fn a_late_irq_delivers_all_due_slots_including_ties() {
  let mut queue = Deadlines::<4>::new();
  let ids = [5, 10, 5, 15].map(|at| queue.schedule(0, at, |_| {}).unwrap());
  let mut writes = vec![];
  queue.expire(12, |at| writes.push(at));
  assert_eq!(writes, [Some(15)]);
  assert_eq!(ids.map(|id| queue.ready(id)), [true, true, true, false]);
  queue.expire(12, unchanged);
}

#[test]
fn cancellation_of_tied_first_later_and_last_alarms() {
  let mut queue = Deadlines::<4>::new();
  let mut writes = vec![];
  let [first, tied, later, last] = [10, 10, 20, 30].map(|at| {
    queue.schedule(0, at, |next| writes.push(next)).unwrap()
  });
  queue.release(first, unchanged);
  queue.release(later, unchanged);
  queue.release(tied, |at| writes.push(at));
  queue.expire(20, unchanged); // stale IRQ from a cancelled compare
  assert!(!queue.ready(last));
  queue.release(last, |at| writes.push(at));
  queue.expire(30, unchanged);
  assert_eq!(writes, [Some(10), Some(30), None]);
}

#[test]
fn full_queue_preserves_owners_and_reuses_only_released_slots() {
  let mut queue = Deadlines::<2>::new();
  let a = queue.schedule(0, 10, |_| {}).unwrap();
  let b = queue.schedule(0, 20, unchanged).unwrap();
  assert_eq!(queue.schedule(0, 1, unchanged), Err(Full));
  queue.expire(10, |_| {});
  assert_eq!(queue.schedule(10, 11, unchanged), Err(Full));
  assert!(queue.ready(a));
  queue.release(a, unchanged);
  let c = queue.schedule(10, 30, unchanged).unwrap();
  assert_eq!(a, c);
  assert!(!queue.ready(c));
  queue.expire(20, |_| {});
  assert!(queue.ready(b));
  assert!(!queue.ready(c));
}
