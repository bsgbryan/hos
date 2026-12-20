// SPDX-License-Identifier: MIT OR Apache-2.0

//! Cooperative work pinned to Raspberry Pi secondary cores.

use crate::synchronization::{SpinLock, interface::Mutex};

#[cfg(not(test))]
mod platform;
#[cfg(not(test))]
pub use platform::{current_core, online_mask, submit};
#[cfg(not(test))]
pub(crate) use platform::{start, worker_entry};
#[cfg(feature = "smp_test")]
mod self_test;
#[cfg(feature = "smp_test")]
pub(crate) use self_test::test_workers;

const PAGE: usize = 64 * 1024;
const WORKERS: usize = 3;
pub(crate) const ALL_ONLINE: usize = (1 << (WORKERS + 1)) - 1;

fn wait_for_workers(online: impl Fn() -> usize, now: impl Fn() -> u64, timeout: u64) -> usize {
  let start = now();
  loop {
    let mask = online();
    if mask == ALL_ONLINE || now().wrapping_sub(start) >= timeout { return mask; }
    core::hint::spin_loop();
  }
}

pub(crate) fn is_guard(base: usize, address: usize) -> bool {
  let offset = address.wrapping_sub(base);
  offset < WORKERS * 2 * PAGE && (offset / PAGE).is_multiple_of(2)
}

/// A bounded turn receives its core ID and a word of state. Return `None` to
/// complete or `Some(next_state)` to yield to the back of the same queue.
pub type Turn = fn(usize, usize) -> Option<usize>;

/// Submission never blocks waiting for space or an offline core.
#[derive(Debug, Eq, PartialEq)]
pub enum SubmitError {
  /// Core zero is reserved for the console and timer scheduler.
  InvalidCore,
  /// Worker has not completed startup.
  Offline,
  /// All slots, including any currently executing turn, are occupied.
  Full,
}

fn worker_index(core: usize, online: usize) -> Result<usize, SubmitError> {
  if !(1..=WORKERS).contains(&core) { return Err(SubmitError::InvalidCore); }
  if online & (1 << core) == 0 { return Err(SubmitError::Offline); }
  Ok(core - 1)
}

#[derive(Clone, Copy)]
struct Job { turn: Turn, state: usize }

struct Queue<const N: usize> {
  jobs: [Option<Job>; N],
  head: usize,
  len: usize,
  running: bool,
}

impl<const N: usize> Queue<N> {
  fn push(&mut self, job: Job) {
    self.jobs[(self.head + self.len) % N] = Some(job);
    self.len += 1;
  }
}

// Do not share a cache line between the independent worker locks.
#[repr(align(64))]
struct Worker<const N: usize>(SpinLock<Queue<N>>);

impl<const N: usize> Worker<N> {
  const fn new() -> Self {
    assert!(N > 0);
    Self(SpinLock::new(Queue { jobs: [None; N], head: 0, len: 0, running: false }))
  }

  // Reserve one slot across a callback so a yield cannot be lost to a producer.
  // Only idle -> runnable needs a doorbell; the consumer rechecks under this lock.
  fn enqueue(&self, job: Job) -> Result<bool, SubmitError> {
    self.0.lock(|q| {
      let used = q.len + usize::from(q.running);
      if used == N { return Err(SubmitError::Full); }
      q.push(job);
      Ok(used == 0)
    })
  }

  fn take(&self) -> Option<Job> {
    self.0.lock(|q| {
      if q.len == 0 || q.running { return None; }
      let job = q.jobs[q.head].take().unwrap();
      q.head = (q.head + 1) % N;
      q.len -= 1;
      q.running = true;
      Some(job)
    })
  }

  fn run(&self, core: usize, job: Job) {
    let next = (job.turn)(core, job.state);
    self.0.lock(|q| {
      if let Some(state) = next { q.push(Job { state, ..job }); }
      q.running = false;
    });
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::sync::atomic::{AtomicUsize, Ordering::*};

  #[test]
  fn startup_finishes_immediately_when_all_workers_are_ready() {
    let ticks = std::cell::Cell::new(0);
    let now = || { ticks.set(ticks.get() + 1); ticks.get() };
    assert_eq!(wait_for_workers(|| 0xf, now, 50), 0xf);
    assert_eq!(ticks.get(), 1);
  }

  #[test]
  fn startup_returns_partial_mask_at_deadline_even_across_counter_wrap() {
    let ticks = std::cell::Cell::new(u64::MAX - 2);
    let now = || { let tick = ticks.get(); ticks.set(tick.wrapping_add(1)); tick };
    let online = || if ticks.get() == u64::MAX - 1 { 1 } else { 0xb };
    assert_eq!(wait_for_workers(online, now, 3), 0xb);
    assert_eq!(ticks.get(), 1);
    assert_eq!(wait_for_workers(|| 1, now, 0), 1);
  }

  #[test]
  fn guards_cover_only_alternating_pages_inside_worker_area() {
    let base = 32 * PAGE;
    for address in [0, base - 1, base + 6 * PAGE, usize::MAX] { assert!(!is_guard(base, address)); }
    for page in 0..6 {
      for offset in [0, PAGE - 1] { assert_eq!(is_guard(base, base + page * PAGE + offset), page % 2 == 0); }
    }
  }

  #[test]
  fn reject_boot_invalid_and_offline_cores_before_indexing() {
    for id in [0, 4, usize::MAX] { assert_eq!(worker_index(id, 15), Err(SubmitError::InvalidCore)); }
    for id in 1..=3 {
      assert_eq!(worker_index(id, 15 ^ (1 << id)), Err(SubmitError::Offline));
      assert_eq!(worker_index(id, 1 << id), Ok(id - 1));
    }
  }

  fn job(state: usize) -> Job { Job { turn: |_, state| state.checked_sub(1), state } }

  #[test]
  fn full_queue_reserves_yield_slot_and_wraps_fairly() {
    let worker = Worker::<2>::new();
    assert!(worker.take().is_none());
    for _ in 0..8 {
      assert_eq!(worker.enqueue(job(2)), Ok(true));
      let a = worker.take().unwrap();
      assert_eq!(worker.enqueue(job(0)), Ok(false));
      assert!(worker.take().is_none());
      assert_eq!(worker.enqueue(job(9)), Err(SubmitError::Full));
      worker.run(1, a);
      assert_eq!(worker.enqueue(job(9)), Err(SubmitError::Full));
      for state in [0, 1, 0] {
        let next = worker.take().unwrap();
        assert_eq!(next.state, state);
        worker.run(1, next);
      }
      assert!(worker.take().is_none());
    }
  }

  #[test]
  fn remote_enqueue_between_empty_check_and_wfi_wakes_consumer() {
    use crate::interrupt::LocalIrq;
    use std::cell::Cell;
    struct Idle {
      masked: Cell<bool>,
      pending: Cell<bool>,
      waits: Cell<usize>,
    }
    impl LocalIrq for Idle {
      fn masked(&self) -> bool { self.masked.get() }
      fn mask(&self) { assert!(!self.masked.replace(true)); }
      fn unmask(&self) { assert!(self.masked.replace(false)); self.pending.set(false); }
      fn wait(&self) {
        assert!(self.masked() && self.pending.get());
        assert_eq!(self.waits.replace(1), 0);
      }
    }
    let cpu = Idle { masked: Cell::new(false), pending: Cell::new(false), waits: Cell::new(0) };
    let w = Worker::<1>::new();
    let first = cpu.wait_for(|| {
      let next = w.take();
      if next.is_none() { cpu.pending.set(w.enqueue(job(1)).unwrap()); }
      next
    });
    assert!(!cpu.masked());
    assert_eq!(w.enqueue(job(7)), Err(SubmitError::Full));
    w.run(1, first);
    w.run(1, cpu.wait_for(|| w.take()));
    assert_eq!(cpu.waits.get(), 1);
    assert_eq!(w.enqueue(job(2)), Ok(true));
  }

  #[test]
  fn callback_can_submit_to_its_own_queue_without_lock_recursion() {
    static W: Worker<2> = Worker::new();
    W.enqueue(Job { turn: |core, state| {
      assert_eq!((core, state), (3, 91));
      assert_eq!(W.enqueue(job(0)), Ok(false));
      None
    }, state: 91 }).unwrap();
    W.run(3, W.take().unwrap());
    W.run(3, W.take().unwrap());
    assert!(W.take().is_none());
  }

  #[test]
  fn competing_producers_deliver_each_job_once_and_coalesce_notifications() {
    static SEEN: AtomicUsize = AtomicUsize::new(0);
    let worker = Worker::<64>::new();
    let rings = AtomicUsize::new(0);
    std::thread::scope(|scope| {
      for producer in 0..4 {
        let (w, count) = (&worker, &rings);
        scope.spawn(move || {
          for n in 0..16 {
            let ring = w.enqueue(Job { state: 16 * producer + n, turn: |id, bit| {
              assert_eq!(id, 2);
              let mask = 1 << bit;
              assert_eq!(SEEN.fetch_or(mask, Relaxed) & mask, 0);
              None
            }}).unwrap();
            if ring { count.fetch_add(1, Relaxed); }
          }
        });
      }
    });
    assert_eq!(rings.load(Relaxed), 1);
    while let Some(j) = worker.take() { worker.run(2, j); }
    assert_eq!(SEEN.load(Relaxed), u64::MAX as usize);
  }
}
