// SPDX-License-Identifier: MIT OR Apache-2.0

//! Bounded, allocation-free FIFO with independently leased endpoints.

use core::{
  cell::{Cell, UnsafeCell},
  marker::PhantomData,
  mem::MaybeUninit,
  sync::atomic::{AtomicBool, AtomicUsize, Ordering::{Acquire, Relaxed, Release}},
};

use super::Stats;

/// A lock-free single-producer, single-consumer channel with `N` usable slots.
///
/// Dropping an endpoint releases its lease without disconnecting or draining
/// the channel. Forgetting it permanently reserves that side.
pub struct Spsc<T, const N: usize> {
  slots: [UnsafeCell<MaybeUninit<T>>; N],
  producing: AtomicBool,
  receiving: AtomicBool,
  write: Cell<usize>,
  read: Cell<usize>,
  current: AtomicUsize,
  peak: AtomicUsize,
  sent: AtomicUsize,
  received: AtomicUsize,
  rejected: AtomicUsize,
}

// SAFETY: Each cursor belongs to one exclusive lease. Release on lease drop
// and acquire on reuse transfer the cursor and its side's counter writes.
// Slots transfer ownership, never shared references, so T need only be Send.
// Every change to current is a release RMW, continuing earlier release
// sequences. An acquire load thus sees the slot writes or reads it relies on,
// even across intervening increments/decrements. Coherence prevents a side
// from observing a count older than its own last update; the other side can
// only make more slots available to it between the check and the transfer.
unsafe impl<T: Send, const N: usize> Sync for Spsc<T, N> {}

impl<T, const N: usize> Spsc<T, N> {
  /// Creates an empty channel suitable for static initialization.
  ///
  /// # Panics
  /// Panics if `N` is zero.
  #[must_use]
  pub const fn new() -> Self {
    assert!(N != 0, "Spsc capacity must be nonzero");
    Self {
      slots: [const { UnsafeCell::new(MaybeUninit::uninit()) }; N],
      producing: AtomicBool::new(false),
      receiving: AtomicBool::new(false),
      write: Cell::new(0),
      read: Cell::new(0),
      current: AtomicUsize::new(0),
      peak: AtomicUsize::new(0),
      sent: AtomicUsize::new(0),
      received: AtomicUsize::new(0),
      rejected: AtomicUsize::new(0),
    }
  }

  /// Leases the sending side, or returns `None` if already leased.
  pub fn producer(&self) -> Option<Producer<'_, T, N>> {
    self.producing.compare_exchange(false, true, Acquire, Relaxed).ok()?;
    Some(Producer { channel: self, exclusive: PhantomData })
  }

  /// Leases the receiving side, or returns `None` if already leased.
  pub fn receiver(&self) -> Option<Receiver<'_, T, N>> {
    self.receiving.compare_exchange(false, true, Acquire, Relaxed).ok()?;
    Some(Receiver { channel: self, exclusive: PhantomData })
  }

  /// Returns saturating traffic counts and occupancy in slots. Only full
  /// sends count as rejected; contention is always zero. Fields are sampled
  /// independently during concurrent transfers and are exact when idle.
  #[must_use]
  pub fn stats(&self) -> Stats {
    let current = self.current.load(Relaxed);
    Stats {
      capacity: N,
      current,
      peak: self.peak.load(Relaxed).max(current),
      sent: self.sent.load(Relaxed),
      received: self.received.load(Relaxed),
      rejected: self.rejected.load(Relaxed),
      contended: 0,
    }
  }

  fn next(index: usize) -> usize {
    if index + 1 == N { 0 } else { index + 1 }
  }
}

impl<T, const N: usize> Default for Spsc<T, N> {
  fn default() -> Self {
    Self::new()
  }
}

impl<T, const N: usize> Drop for Spsc<T, N> {
  fn drop(&mut self) {
    let mut index = *self.read.get_mut();
    for _ in 0..*self.current.get_mut() {
      // SAFETY: Exclusive access precludes transfers. Exactly `current`
      // initialized slots remain in FIFO order beginning at `read`.
      unsafe { self.slots[index].get_mut().assume_init_drop() };
      index = Self::next(index);
    }
  }
}

// Each traffic counter has just one writer, so saturation needs no CAS loop.
fn increment(counter: &AtomicUsize) {
  counter.store(counter.load(Relaxed).saturating_add(1), Relaxed);
}

/// Exclusive sending lease. Movable between threads for `T: Send`, not shareable.
#[must_use = "dropping the producer releases the sending lease"]
pub struct Producer<'a, T, const N: usize> {
  channel: &'a Spsc<T, N>,
  exclusive: PhantomData<Cell<()>>,
}

impl<T, const N: usize> Producer<'_, T, N> {
  /// Publishes `value` without waiting, returning it unchanged if full.
  ///
  /// # Errors
  /// Returns `Err(value)` when all `N` slots are occupied.
  pub fn try_send(&mut self, value: T) -> Result<(), T> {
    let channel = self.channel;
    if channel.current.load(Acquire) == N {
      increment(&channel.rejected);
      return Err(value);
    }

    let index = channel.write.get();
    // SAFETY: Only this producer writes the next free slot. Acquire above
    // observes its previous read; release below publishes initialization.
    unsafe { (*channel.slots[index].get()).write(value) };
    channel.write.set(Spsc::<T, N>::next(index));
    let depth = channel.current.fetch_add(1, Release) + 1;
    if depth > channel.peak.load(Relaxed) {
      channel.peak.store(depth, Relaxed);
    }
    increment(&channel.sent);
    Ok(())
  }
}

impl<T, const N: usize> Drop for Producer<'_, T, N> {
  fn drop(&mut self) {
    self.channel.producing.store(false, Release);
  }
}

/// Exclusive receiving lease. Movable between threads for `T: Send`, not shareable.
#[must_use = "dropping the receiver releases the receiving lease"]
pub struct Receiver<'a, T, const N: usize> {
  channel: &'a Spsc<T, N>,
  exclusive: PhantomData<Cell<()>>,
}

impl<T, const N: usize> Receiver<'_, T, N> {
  /// Takes the oldest value without waiting, or returns `None` if empty.
  pub fn try_recv(&mut self) -> Option<T> {
    let channel = self.channel;
    if channel.current.load(Acquire) == 0 {
      return None;
    }

    let index = channel.read.get();
    // SAFETY: Acquire observes publication of this initialized slot. Only
    // this receiver moves it out, then release permits the slot's reuse.
    let value = unsafe { (*channel.slots[index].get()).assume_init_read() };
    channel.read.set(Spsc::<T, N>::next(index));
    channel.current.fetch_sub(1, Release);
    increment(&channel.received);
    Some(value)
  }
}

impl<T, const N: usize> Drop for Receiver<'_, T, N> {
  fn drop(&mut self) {
    self.channel.receiving.store(false, Release);
  }
}

#[cfg(test)]
mod tests {
  extern crate std;

  use super::*;
  use std::{thread, time::{Duration, Instant}};

  #[test]
  #[should_panic(expected = "Spsc capacity must be nonzero")]
  fn zero_capacity_panics() {
    drop(Spsc::<(), 0>::new());
  }

  #[test]
  fn static_leases_resume_independently() {
    static QUEUE: Spsc<usize, 3> = Spsc::new();
    let mut tx = QUEUE.producer().unwrap();
    let mut rx = QUEUE.receiver().unwrap();
    assert!(QUEUE.producer().is_none());
    assert!(QUEUE.receiver().is_none());
    tx.try_send(1).unwrap();
    tx.try_send(2).unwrap();
    assert_eq!(rx.try_recv(), Some(1));
    drop(tx);
    assert!(QUEUE.receiver().is_none());
    thread::spawn(|| QUEUE.producer().unwrap().try_send(3).unwrap()).join().unwrap();
    drop(rx);
    let mut rx = QUEUE.receiver().unwrap();
    assert_eq!(rx.try_recv(), Some(2));
    assert_eq!(rx.try_recv(), Some(3));
    assert_eq!(rx.try_recv(), None);
    assert_eq!(QUEUE.stats(), Stats { capacity: 3, peak: 2, sent: 3, received: 3, ..Stats::default() });
  }

  #[test]
  fn one_slot_backpressure_and_metrics() {
    let queue = Spsc::<_, 1>::default();
    let mut tx = queue.producer().unwrap();
    let mut rx = queue.receiver().unwrap();
    assert_eq!(rx.try_recv(), None);
    assert_eq!(queue.stats(), Stats { capacity: 1, ..Stats::default() });
    tx.try_send(7).unwrap();
    assert_eq!(tx.try_send(8), Err(8));
    assert_eq!(tx.try_send(9), Err(9));
    assert_eq!(queue.stats(), Stats {
      capacity: 1, current: 1, peak: 1, sent: 1, received: 0, rejected: 2, contended: 0,
    });
    assert_eq!(rx.try_recv(), Some(7));
    tx.try_send(8).unwrap();
    assert_eq!(rx.try_recv(), Some(8));
    assert_eq!(queue.stats(), Stats {
      capacity: 1, current: 0, peak: 1, sent: 2, received: 2, rejected: 2, contended: 0,
    });
  }

  #[test]
  fn every_slot_is_usable_across_wraps() {
    let queue = Spsc::<_, 5>::new();
    let mut tx = queue.producer().unwrap();
    let mut rx = queue.receiver().unwrap();
    for n in 0..5 {
      tx.try_send(n).unwrap();
    }
    for n in 5..505 {
      assert_eq!(tx.try_send(n), Err(n));
      assert_eq!(rx.try_recv(), Some(n - 5));
      tx.try_send(n).unwrap();
    }
    for n in 500..505 {
      assert_eq!(rx.try_recv(), Some(n));
    }
    assert_eq!(rx.try_recv(), None);
    assert_eq!(queue.stats(), Stats {
      capacity: 5, current: 0, peak: 5, sent: 505, received: 505, rejected: 500, contended: 0,
    });
  }

  #[test]
  fn saturated_counters_do_not_affect_transfers() {
    let mut queue = Spsc::<(), 1>::new();
    *queue.sent.get_mut() = usize::MAX - 1;
    *queue.received.get_mut() = usize::MAX - 1;
    *queue.rejected.get_mut() = usize::MAX - 1;
    let mut tx = queue.producer().unwrap();
    let mut rx = queue.receiver().unwrap();
    for _ in 0..3 {
      assert_eq!(tx.try_send(()), Ok(()));
      assert_eq!(tx.try_send(()), Err(()));
      assert_eq!(rx.try_recv(), Some(()));
    }
    assert_eq!(queue.stats(), Stats {
      capacity: 1, current: 0, peak: 1, sent: usize::MAX, received: usize::MAX,
      rejected: usize::MAX, contended: 0,
    });
  }

  #[test]
  fn only_unread_values_are_dropped_with_wrapped_queue() {
    #[derive(Debug)]
    struct Token<'a>(&'a Cell<usize>);
    impl Drop for Token<'_> {
      fn drop(&mut self) {
        self.0.set(self.0.get() + 1);
      }
    }

    let drops = [const { Cell::new(0) }; 5];
    let queue = Spsc::<_, 3>::new();
    let mut tx = queue.producer().unwrap();
    let mut rx = queue.receiver().unwrap();
    for count in &drops[..3] {
      tx.try_send(Token(count)).unwrap();
    }
    let rejected = tx.try_send(Token(&drops[3])).unwrap_err();
    let received = rx.try_recv().unwrap();
    tx.try_send(Token(&drops[4])).unwrap();
    drop(rx.try_recv().unwrap());
    drop((tx, rx));
    assert_eq!(drops.each_ref().map(Cell::get), [0, 1, 0, 0, 0]);
    drop(queue);
    assert_eq!(drops.each_ref().map(Cell::get), [0, 1, 1, 0, 1]);
    drop((received, rejected));
    assert_eq!(drops.each_ref().map(Cell::get), [1; 5]);
  }

  fn stress<const N: usize>() {
    const TOTAL: usize = 100_000;
    // Cell is Send but not Sync: the queue transfers ownership, not references.
    let queue = Spsc::<Cell<usize>, N>::new();
    let mut tx = queue.producer().unwrap();
    let mut rx = queue.receiver().unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    let rejected = thread::scope(|scope| {
      let sender = scope.spawn(move || {
        let mut rejected = 0;
        for n in 0..TOTAL {
          let mut value = Cell::new(n);
          while let Err(returned) = tx.try_send(value) {
            value = returned;
            rejected += 1;
            assert!(Instant::now() < deadline, "sender stalled");
            thread::yield_now();
          }
        }
        rejected
      });
      for n in 0..TOTAL {
        loop {
          if let Some(value) = rx.try_recv() {
            assert_eq!(value.into_inner(), n);
            break;
          }
          assert!(Instant::now() < deadline, "receiver stalled");
          thread::yield_now();
        }
      }
      sender.join().unwrap()
    });
    assert_eq!(rx.try_recv(), None);
    let stats = queue.stats();
    assert!((1..=N).contains(&stats.peak));
    assert_eq!(stats, Stats {
      capacity: N, current: 0, peak: stats.peak, sent: TOTAL, received: TOTAL, rejected, contended: 0,
    });
  }

  #[test]
  fn threaded_fifo_and_slot_reuse() {
    stress::<1>();
    stress::<17>();
  }
}
