// SPDX-License-Identifier: MIT OR Apache-2.0

use super::*;
use crate::synchronization::{SpinLock, interface::Mutex};

fn callback(_: Report) {}

fn finish(progress: Progress) -> Report {
  let Progress::Finished { report, callback, .. } = progress else { panic!("Expected terminal request") };
  callback.unwrap()(report);
  report
}

#[test]
fn diagnostics_reject_bad_lengths_deadlines_and_exhausted_ids_without_consuming_slots() {
  let mut q = Queue::new();
  for payload in [&[][..], &[0; MAX_WRITE + 1]] {
    assert_eq!(q.submit(payload, None, Some(callback), 0), Err(Error::Length));
  }
  assert_eq!(q.submit(b"x", Some(1 << 56), Some(callback), 0), Err(Error::Deadline));
  q.sequence = u64::MAX - 1;
  let id = q.submit(b"a", Some((1 << 56) - 1), Some(callback), 1).unwrap();
  assert_eq!(q.submit(b"b", None, Some(callback), 1), Err(Error::IdExhausted));
  assert_eq!(q.stats.rejected, 4);
  assert_eq!(q.stats.current, 1);
  assert_eq!(finish(q.step(|| 2, |_| true)).id, id);
  assert!(matches!(q.step(|| 3, |_| unreachable!()), Progress::Idle));
}

#[test]
fn cancellation_and_expiration_do_not_reorder_live_writes_or_reuse_ids() {
  let mut q = Queue::new();
  let ids: Vec<_> = (0..CAPACITY).map(|n| q.submit(&[n as u8], (n == 4).then_some(3), Some(callback), 0).unwrap()).collect();
  assert_eq!(q.submit(b"echo", None, None, 1), Err(Error::Full));
  assert!(q.stop(ids[2], Status::Cancelled));
  assert!(!q.stop(ids[2], Status::Cancelled));
  let Progress::Finished { report, wake_echo, more, .. } = q.step(|| 2, |_| unreachable!()) else { panic!() };
  assert_eq!(report, Report { id: ids[2], status: Status::Cancelled, bytes: 0, ticks: 2 });
  assert!(wake_echo && more);
  let new = q.submit(&[8], None, Some(callback), 3).unwrap();
  assert_ne!(new, ids[2]);
  assert!(!q.stop(ids[2], Status::Cancelled));
  let report = finish(q.step(|| 3, |_| unreachable!()));
  assert_eq!((report.id, report.status), (ids[4], Status::TimedOut));
  let mut out = vec![];
  while q.stats.current != 0 {
    let Progress::Finished { wake_echo, .. } = q.step(|| 4, |b| { out.push(b); true }) else { panic!() };
    assert!(!wake_echo);
  }
  assert_eq!(out, [0, 1, 3, 5, 6, 7, 8]);
  assert_eq!(q.stats, Stats { current: 0, peak: 8, submitted: 9, rejected: 1, completed: 7, bytes: 7,
    cancelled: 1, timed_out: 1, timer_failures: 0, stalls: 0, total_ticks: 30, max_ticks: 4 });
}

#[test]
fn expired_follower_wakes_before_blocked_head_and_timer_failure_is_local() {
  let mut q = Queue::new();
  let head = q.submit(b"head", Some(50), Some(callback), 0).unwrap();
  let behind = q.submit(b"tail", Some(10), Some(callback), 0).unwrap();
  assert!(matches!(q.step(|| 1, |_| false), Progress::Blocked(Some(10))));
  let report = finish(q.step(|| 10, |_| unreachable!()));
  assert_eq!((report.id, report.status), (behind, Status::TimedOut));
  assert!(matches!(q.step(|| 10, |_| false), Progress::Blocked(Some(50))));
  q.alarm_failed();
  assert!(!q.stop(head, Status::Cancelled));
  assert_eq!(finish(q.step(|| 11, |_| unreachable!())).status, Status::TimerUnavailable);
  assert_eq!((q.stats.timer_failures, q.stats.stalls), (1, 2));
  q.submit(b"new", None, Some(callback), 12).unwrap();
  assert_eq!(finish(q.step(|| 12, |_| true)).status, Status::Accepted);
}

#[test]
fn partial_progress_stops_at_deadline_or_cancellation_and_is_never_replayed() {
  let mut q = Queue::new();
  let mut out = vec![];
  let id = q.submit(b"abcdef", None, Some(callback), 1).unwrap();
  assert!(matches!(q.step(|| 2, |byte| {
    if byte == b'c' { return false; }
    out.push(byte); true
  }), Progress::Blocked(None)));
  assert!(q.stop(id, Status::Cancelled));
  let report = finish(q.step(|| 8, |_| unreachable!()));
  assert_eq!(report, Report { id, status: Status::Cancelled, bytes: 2, ticks: 7 });
  q.submit(b"1234", Some(12), Some(callback), 9).unwrap();
  let mut tick = 8;
  let report = finish(q.step(|| { tick += 1; tick }, |byte| { out.push(byte); true }));
  assert_eq!((report.status, report.bytes), (Status::TimedOut, 2));
  assert_eq!(out, b"ab12");
  assert_eq!(q.stats.bytes, 4);
}

#[test]
fn full_length_transfers_take_four_bounded_turns_and_copy_the_input() {
  let mut q = Queue::new();
  let mut payload = [42; MAX_WRITE];
  q.submit(&payload, None, Some(callback), 2).unwrap();
  payload.fill(0);
  let mut out = vec![];
  for turn in 1..=4 {
    let step = q.step(|| 5, |byte| { out.push(byte); true });
    assert_eq!(out.len(), 16 * turn);
    if turn == 4 { assert_eq!(finish(step).bytes, MAX_WRITE); }
    else { assert!(matches!(step, Progress::Blocked(None))); }
  }
  assert_eq!(out, [42; MAX_WRITE]);
  assert_eq!(q.stats.stalls, 0);
  assert!(core::mem::size_of::<Queue>() <= 1536, "static queue exceeded 1.5 KiB budget");
}

#[test]
fn saturation_preserves_current_counts_and_counter_wrap_latency() {
  let mut q = Queue::new();
  q.stats.completed = u64::MAX;
  q.stats.bytes = u64::MAX;
  q.stats.total_ticks = u64::MAX;
  q.submit(b"x", None, Some(callback), u64::MAX - 1).unwrap();
  assert_eq!(finish(q.step(|| 2, |_| true)).ticks, 4);
  assert_eq!((q.stats.completed, q.stats.bytes, q.stats.total_ticks), (u64::MAX, u64::MAX, u64::MAX));
  assert_eq!(q.stats.current, 0);
}

#[test]
fn sustained_concurrent_producers_preserve_fifo_and_recover_from_full() {
  const TOTAL: usize = 4000;
  let queue = SpinLock::new(Queue::new());
  let start = std::time::Instant::now();
  std::thread::scope(|scope| {
    for producer in 0..4u8 {
      let q = &queue;
      scope.spawn(move || {
        for seq in 0..TOTAL as u16 {
          let [hi, lo] = seq.to_be_bytes();
          loop {
            match q.lock(|q| q.submit(&[producer, hi, lo], None, Some(callback), 0)) {
              Ok(_) => break,
              Err(Error::Full) => std::thread::yield_now(),
              other => panic!("Unexpected submission {other:?}"),
            }
            assert!(start.elapsed().as_secs() < 10);
          }
        }
      });
    }
    let mut next = [0; 4];
    let mut accepted = 0;
    while accepted < 4 * TOTAL {
      assert!(start.elapsed().as_secs() < 10);
      let mut data = vec![];
      let step = queue.lock(|q| q.step(|| 1, |b| { data.push(b); true }));
      if matches!(step, Progress::Idle) { std::thread::yield_now(); continue; }
      let result = finish(step);
      accepted += 1;
      assert_eq!(result.id, Id(accepted as u64));
      let id = data[0] as usize;
      assert_eq!(u16::from_be_bytes([data[1], data[2]]), next[id]);
      next[id] += 1;
    }
    assert_eq!(next, [TOTAL as u16; 4]);
  });
  queue.lock(|q| {
    assert_eq!(q.stats.completed, 4 * TOTAL as u64);
    assert_eq!(q.stats.current, 0);
    assert!(q.submit(b"recovered", None, Some(callback), 0).is_ok());
  });
}
