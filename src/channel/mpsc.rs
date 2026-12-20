// SPDX-License-Identifier: MIT OR Apache-2.0

//! Many senders share the channel by reference; only the leased receiver can drain it.

use super::Stats;
use crate::synchronization::SpinLock;
use core::{cell::Cell, marker::PhantomData, sync::atomic::{AtomicBool, Ordering}};

struct Ring<T, const N: usize> {
  slots: [Option<T>; N],
  head: usize,
  stats: Stats,
}

impl<T, const N: usize> Ring<T, N> {
  fn push(&mut self, value: T, contended: bool) -> Result<bool, T> {
    let s = &mut self.stats;
    if contended { s.contended = s.contended.saturating_add(1); }
    if s.current == N {
      s.rejected = s.rejected.saturating_add(1);
      return Err(value);
    }
    self.slots[(self.head + s.current) % N] = Some(value);
    s.current += 1;
    s.sent = s.sent.saturating_add(1);
    s.peak = s.peak.max(s.current);
    Ok(s.current == 1)
  }

  fn pop(&mut self) -> Option<(T, bool)> {
    let value = self.slots[self.head].take()?;
    self.head = (self.head + 1) % N;
    self.stats.current -= 1;
    self.stats.received = self.stats.received.saturating_add(1);
    Some((value, self.stats.current != 0))
  }
}

/// Bounded FIFO. Operations may spin for the per-channel lock, never for capacity.
/// The critical section masks local IRQs and runs no application callbacks.
pub struct Mpsc<T, const N: usize> {
  ring: SpinLock<Ring<T, N>>,
  receiving: AtomicBool,
}

impl<T, const N: usize> Mpsc<T, N> {
  /// Create an empty queue. Panics for zero capacity.
  pub const fn new() -> Self {
    assert!(N > 0, "Mpsc capacity must be nonzero");
    Self {
      ring: SpinLock::new(Ring {
        slots: [const { None }; N], head: 0,
        stats: Stats { capacity: N, current: 0, peak: 0, sent: 0, received: 0, rejected: 0, contended: 0 },
      }),
      receiving: AtomicBool::new(false),
    }
  }

  fn access<R>(&self, f: impl FnOnce(&mut Ring<T, N>, bool) -> R) -> R {
    #[cfg(not(test))]
    {
      use crate::interrupt::LocalIrq;
      crate::exception::asynchronous::Local.with_masked(|| self.ring.lock_observed(f))
    }
    #[cfg(test)]
    self.ring.lock_observed(f)
  }

  /// Return the original message unchanged when full.
  pub fn try_send(&self, value: T) -> Result<(), T> { self.send_and_notify(value, || {}) }

  /// Notify after unlocking, only on empty-to-nonempty transitions. Delayed
  /// notifications may cause an empty turn; they never carry message data.
  pub(crate) fn send_and_notify(&self, value: T, notify: impl FnOnce()) -> Result<(), T> {
    if self.access(|ring, busy| ring.push(value, busy))? { notify(); }
    Ok(())
  }

  /// Lease the sole receiving endpoint. Dropping it permits a new receiver.
  pub fn receiver(&self) -> Option<Receiver<'_, T, N>> {
    self.receiving.compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed).ok()?;
    Some(Receiver { channel: self, exclusive: PhantomData })
  }

  /// Capture all counters under one lock, without consuming a message.
  pub fn stats(&self) -> Stats { self.access(|ring, _| ring.stats) }
}

impl<T, const N: usize> Default for Mpsc<T, N> {
  fn default() -> Self { Self::new() }
}

/// Movable but not shareable. Dropping this lease does not drain the queue.
#[must_use]
pub struct Receiver<'a, T, const N: usize> {
  channel: &'a Mpsc<T, N>,
  exclusive: PhantomData<Cell<()>>,
}

impl<T, const N: usize> Receiver<'_, T, N> {
  /// Take the oldest message or return `None` when empty.
  pub fn try_recv(&mut self) -> Option<T> { self.channel.access(|q, _| q.pop()).map(|(v, _)| v) }

  /// Return true if the last dequeue left more work. After an empty observation,
  /// a concurrent producer is responsible for a new notification.
  pub(crate) fn drain_turn(&mut self, limit: usize, mut run: impl FnMut(T)) -> bool {
    assert!(limit > 0);
    for _ in 0..limit {
      let Some((value, more)) = self.channel.access(|q, _| q.pop()) else { return false };
      run(value);
      if !more { return false; }
    }
    true
  }
}

impl<T, const N: usize> Drop for Receiver<'_, T, N> {
  fn drop(&mut self) { self.channel.receiving.store(false, Ordering::Release); }
}

#[cfg(test)]
mod tests {
  use crate::channel::{Mpsc, Stats};
  use std::{cell::Cell, sync::atomic::{AtomicUsize, Ordering::Relaxed}, time::{Instant, Duration}};

  #[test]
  #[should_panic(expected = "Mpsc capacity must be nonzero")]
  fn empty_capacity_is_invalid() { let _ = Mpsc::<usize, 0>::new(); }

  #[test]
  fn exclusive_lease_reacquisition_preserves_fifo_across_wraps() {
    let q = Mpsc::<_, 3>::default();
    assert_eq!(q.stats(), Stats { capacity: 3, ..Stats::default() });
    let mut rx = q.receiver().unwrap();
    assert!(q.receiver().is_none());
    assert_eq!(rx.try_recv(), None);
    q.try_send(0).unwrap();
    for i in 0..100 {
      q.try_send(2*i + 1).unwrap();
      q.try_send(2*i + 2).unwrap();
      assert_eq!(q.try_send(999), Err(999));
      assert_eq!(rx.try_recv(), Some(2*i));
      assert_eq!(rx.try_recv(), Some(2*i + 1));
    }
    drop(rx);
    assert_eq!(q.stats(), Stats { capacity: 3, current: 1, peak: 3, sent: 201, received: 200, rejected: 100, contended: 0 });
    let mut rx = q.receiver().unwrap();
    assert_eq!(rx.try_recv(), Some(200));
    assert_eq!(rx.try_recv(), None);
  }

  #[test]
  fn rejection_returns_ownership_and_unread_values_drop_exactly_once() {
    struct Lease<'a>(&'a Cell<usize>);
    impl Drop for Lease<'_> { fn drop(&mut self) { self.0.set(self.0.get() + 1); } }
    let drops = Cell::new(0);
    let q = Mpsc::<_, 1>::new();
    assert!(q.try_send(Lease(&drops)).is_ok());
    let retained = q.try_send(Lease(&drops)).err().unwrap();
    let transferred = q.receiver().unwrap().try_recv().unwrap();
    assert!(q.try_send(retained).is_ok());
    assert_eq!(drops.get(), 0);
    drop(q);
    assert_eq!(drops.get(), 1);
    drop(transferred);
    assert_eq!(drops.get(), 2);
  }

  #[test]
  fn doorbells_are_edge_triggered_and_callbacks_never_hold_the_lock() {
    let q = Mpsc::<_, 3>::new();
    let mut rx = q.receiver().unwrap();
    let rings = Cell::new(0);
    let post = |value| q.send_and_notify(value, || {
      assert_eq!(q.stats().current, 1);
      rings.set(rings.get() + 1);
    });
    assert!(!rx.drain_turn(1, |_| unreachable!()));
    for n in 1..=3 { post(n).unwrap(); }
    assert_eq!(post(4), Err(4));
    assert_eq!(rings.get(), 1);
    let mut seen = vec![];
    assert!(rx.drain_turn(2, |v| seen.push(v)));
    assert_eq!(seen, [1, 2]);
    assert!(!rx.drain_turn(2, |v| { seen.push(v); post(4).unwrap(); }));
    assert_eq!(rings.get(), 2);
    assert!(!rx.drain_turn(1, |v| seen.push(v)));
    assert_eq!(seen, [1, 2, 3, 4]);
  }

  #[test]
  fn counters_saturate_including_contended_and_rejected_attempts() {
    let q = Mpsc::<_, 1>::new();
    q.access(|ring, busy| {
      assert!(!busy);
      ring.stats.sent = usize::MAX;
      ring.stats.received = usize::MAX;
      ring.stats.rejected = usize::MAX;
      ring.stats.contended = usize::MAX - 1;
      assert_eq!(ring.push(1, true), Ok(true));
      assert_eq!(ring.push(2, true), Err(2));
    });
    assert_eq!(q.receiver().unwrap().try_recv(), Some(1));
    assert_eq!(q.stats(), Stats { capacity: 1, current: 0, peak: 1, sent: usize::MAX,
      received: usize::MAX, rejected: usize::MAX, contended: usize::MAX });
  }

  #[test]
  fn four_continuous_producers_preserve_order_per_sender_under_backpressure() {
    const COUNT: usize = 10_000;
    let q = Mpsc::<_, 7>::new();
    let rejects = AtomicUsize::new(0);
    let deadline = Instant::now() + Duration::from_secs(10);
    std::thread::scope(|scope| {
      for id in 0..4 {
        let (queue, retries) = (&q, &rejects);
        scope.spawn(move || {
          for n in 0..COUNT {
            let mut message = (id, n);
            while let Err(value) = queue.try_send(message) {
              message = value;
              retries.fetch_add(1, Relaxed);
              assert!(Instant::now() < deadline);
              std::thread::yield_now();
            }
          }
        });
      }
      let mut next = [0; 4];
      let mut rx = q.receiver().unwrap();
      while next != [COUNT; 4] {
        if let Some((id, n)) = rx.try_recv() {
          assert_eq!(n, next[id]);
          next[id] += 1;
        } else {
          assert!(Instant::now() < deadline);
          std::thread::yield_now();
        }
      }
      assert!(rx.try_recv().is_none());
    });
    let stats = q.stats();
    assert_eq!((stats.sent, stats.received, stats.current), (4*COUNT, 4*COUNT, 0));
    assert_eq!(stats.rejected, rejects.load(Relaxed));
    assert!(stats.contended <= stats.sent + stats.rejected);
    assert!((1..=7).contains(&stats.peak));
  }
}
