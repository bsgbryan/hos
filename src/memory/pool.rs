// SPDX-License-Identifier: MIT OR Apache-2.0

//! Fixed-capacity, single-threaded storage with automatic slot reclamation.

use core::{
  cell::{Cell, RefCell, RefMut},
  ops::{Deref, DerefMut},
};

/// Pool usage in slots, except for the failure count.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Stats {
  /// Total slots.
  pub capacity: usize,
  /// Occupied slots.
  pub current: usize,
  /// Most slots occupied at once.
  pub peak: usize,
  /// Rejected allocations, saturating at `usize::MAX`.
  pub failures: usize,
}

/// Stores up to `N` values inline. Allocation scans slots; release is constant time.
/// Forgetting a guard reserves its slot until the pool itself is dropped.
pub struct Pool<T, const N: usize> {
  slots: [RefCell<Option<T>>; N],
  stats: Cell<Stats>,
}

impl<T, const N: usize> Pool<T, N> {
  /// Creates an empty pool without constructing any `T`s.
  pub const fn new() -> Self {
    Self {
      slots: [const { RefCell::new(None) }; N],
      stats: Cell::new(Stats { capacity: N, current: 0, peak: 0, failures: 0 }),
    }
  }

  /// Borrows a free slot exclusively, or returns `value` unchanged if full.
  pub fn alloc(&self, value: T) -> Result<Pooled<'_, T>, T> {
    let mut stats = self.stats.get();
    for slot in &self.slots {
      if let Ok(mut slot) = slot.try_borrow_mut() {
        *slot = Some(value);
        stats.current += 1;
        stats.peak = stats.peak.max(stats.current);
        self.stats.set(stats);
        return Ok(Pooled { slot: Some(slot), stats: &self.stats });
      }
    }
    stats.failures = stats.failures.saturating_add(1);
    self.stats.set(stats);
    Err(value)
  }

  /// Returns a snapshot without borrowing any occupied slot.
  pub fn stats(&self) -> Stats {
    self.stats.get()
  }
}

impl<T, const N: usize> Default for Pool<T, N> {
  fn default() -> Self {
    Self::new()
  }
}

/// Exclusive access to a pooled value. Drop destroys the value and frees its slot.
#[must_use = "dropping the guard immediately releases the slot"]
pub struct Pooled<'a, T> {
  slot: Option<RefMut<'a, Option<T>>>,
  stats: &'a Cell<Stats>,
}

impl<T> Pooled<'_, T> {
  /// Frees the slot and transfers the value to the caller without dropping it.
  pub fn into_inner(mut self) -> T {
    self.release().unwrap()
  }

  fn release(&mut self) -> Option<T> {
    // End the borrow before running T's destructor: it may allocate from this pool.
    let value = self.slot.take()?.take();
    let mut stats = self.stats.get();
    stats.current -= 1;
    self.stats.set(stats);
    value
  }
}

impl<T> Drop for Pooled<'_, T> {
  fn drop(&mut self) {
    drop(self.release());
  }
}

impl<T> Deref for Pooled<'_, T> {
  type Target = T;

  fn deref(&self) -> &T {
    self.slot.as_deref().unwrap().as_ref().unwrap()
  }
}

impl<T> DerefMut for Pooled<'_, T> {
  fn deref_mut(&mut self) -> &mut T {
    self.slot.as_deref_mut().unwrap().as_mut().unwrap()
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn independent_slots_and_out_of_order_reuse() {
    let pool = Pool::<_, 2>::new();
    assert_eq!(pool.stats(), Stats { capacity: 2, current: 0, peak: 0, failures: 0 });
    let mut a = pool.alloc(1).unwrap();
    let mut b = pool.alloc(2).unwrap();
    *a += 10;
    *b += *a;
    assert_eq!(pool.alloc(3).err(), Some(3));
    drop(a);
    assert_eq!(pool.stats().current, 1);
    let c = pool.alloc(4).unwrap();
    assert_eq!((*b, *c), (13, 4));
    drop((b, c));
    assert_eq!(pool.stats(), Stats { capacity: 2, current: 0, peak: 2, failures: 1 });
  }

  #[derive(Debug)]
  struct CountDrop<'a>(&'a Cell<usize>);

  impl Drop for CountDrop<'_> {
    fn drop(&mut self) {
      self.0.set(self.0.get() + 1);
    }
  }

  #[test]
  fn ownership_on_failure_transfer_reuse_and_forget() {
    let drops = Cell::new(0);
    {
      let pool = Pool::<_, 1>::default();
      let first = pool.alloc(CountDrop(&drops)).unwrap();
      let rejected = pool.alloc(CountDrop(&drops)).err().unwrap();
      let owned = first.into_inner();
      assert_eq!(pool.stats().current, 0);
      assert_eq!(drops.get(), 0);
      drop(pool.alloc(rejected).unwrap());
      assert_eq!(drops.get(), 1);
      drop(owned);
      assert_eq!(drops.get(), 2);
      core::mem::forget(pool.alloc(CountDrop(&drops)).unwrap());
      assert_eq!(pool.stats().current, 1);
      assert_eq!(drops.get(), 2);
    }
    assert_eq!(drops.get(), 3);
  }

  #[test]
  fn zero_capacity_and_zero_sized_values() {
    let empty = Pool::<(), 0>::new();
    assert!(empty.alloc(()).is_err());
    assert!(empty.alloc(()).is_err());
    assert_eq!(empty.stats(), Stats { capacity: 0, current: 0, peak: 0, failures: 2 });
    let pool = Pool::<(), 1>::new();
    let guard = pool.alloc(()).unwrap();
    assert!(pool.alloc(()).is_err());
    drop(guard);
    assert!(pool.alloc(()).is_ok());
  }

  #[test]
  fn nested_guards_reclaim_both_slots() {
    let drops = Cell::new(0);
    let inner = Pool::<_, 1>::new();
    let outer = Pool::<_, 1>::new();
    for expected in 1..=3 {
      let value = inner.alloc(CountDrop(&drops)).unwrap();
      let guard = outer.alloc(value).ok().unwrap();
      assert_eq!(inner.stats().current, 1);
      assert_eq!(outer.stats().current, 1);
      drop(guard);
      assert_eq!(inner.stats().current, 0);
      assert_eq!(outer.stats().current, 0);
      assert_eq!(drops.get(), expected);
    }
  }
}
