// SPDX-License-Identifier: MIT OR Apache-2.0

//! Single-threaded bump allocation with inline byte storage.

use core::{cell::{Cell, UnsafeCell}, slice};

/// Arena usage in bytes, including alignment padding, except for the failure count.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Stats {
  /// Total backing storage.
  pub capacity: usize,
  /// Bytes consumed since the last reset.
  pub current: usize,
  /// Highest usage across all resets.
  pub peak: usize,
  /// Rejected requests, saturating at `usize::MAX`.
  pub failures: usize,
}

/// An inline `N`-byte arena. Slices remain disjoint until exclusive reset.
pub struct Arena<const N: usize> {
  bytes: UnsafeCell<[u8; N]>,
  stats: Cell<Stats>,
}

impl<const N: usize> Arena<N> {
  /// Creates an empty, zero-initialized arena.
  pub const fn new() -> Self {
    Self {
      bytes: UnsafeCell::new([0; N]),
      stats: Cell::new(Stats { capacity: N, current: 0, peak: 0, failures: 0 }),
    }
  }

  /// Reserves `size` bytes at an address divisible by `align`.
  /// Returns `None` for zero size, non-power-of-two alignment, or insufficient
  /// space (including padding). Failure does not advance the cursor.
  /// Bytes may retain previous contents after reset.
  #[allow(clippy::mut_from_ref)]
  pub fn alloc(&self, size: usize, align: usize) -> Option<&mut [u8]> {
    let mut stats = self.stats.get();
    let base = self.bytes.get().cast::<u8>();
    let cursor = base.wrapping_add(stats.current);
    if size != 0 && align.is_power_of_two() {
      let padding = cursor.addr().wrapping_neg() & (align - 1);
      let remaining = N - stats.current;
      if padding <= remaining && size <= remaining - padding {
        stats.current += padding + size;
        stats.peak = stats.peak.max(stats.current);
        self.stats.set(stats);
        // SAFETY: The checked range lies in initialized UnsafeCell storage. We
        // advance past it before lending it out, never borrow the whole array,
        // and cannot rewind while a slice is live. Cell prevents shared threading.
        return Some(unsafe { slice::from_raw_parts_mut(cursor.add(padding), size) });
      }
    }
    stats.failures = stats.failures.saturating_add(1);
    self.stats.set(stats);
    None
  }

  /// Reclaims all space without clearing bytes, peak usage, or failures.
  /// Exclusive access ensures no outstanding slice can be used afterward.
  pub fn reset(&mut self) {
    self.stats.get_mut().current = 0;
  }

  /// Returns a usage snapshot without disturbing outstanding slices.
  pub fn stats(&self) -> Stats {
    self.stats.get()
  }
}

impl<const N: usize> Default for Arena<N> {
  fn default() -> Self {
    Self::new()
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn simultaneous_slices_are_aligned_and_independent() {
    let arena = Arena::<256>::new();
    let a = arena.alloc(3, 1).unwrap();
    let b = arena.alloc(17, 64).unwrap();
    let c = arena.alloc(4, 16).unwrap();
    assert_eq!(b.as_ptr().addr() % 64, 0);
    assert_eq!(c.as_ptr().addr() % 16, 0);
    assert_eq!(c.as_ptr().addr() - b.as_ptr().addr(), 32);
    let used = c.as_ptr().addr() + c.len() - a.as_ptr().addr();
    assert_eq!(arena.stats(), Stats { capacity: 256, current: used, peak: used, failures: 0 });
    b.fill(2);
    c.fill(3);
    a.fill(1);
    assert_eq!(a, &[1; 3]);
    assert_eq!(b, &[2; 17]);
    assert_eq!(c, &[3; 4]);
  }

  #[test]
  fn invalid_and_oversized_requests_are_atomic() {
    let arena = Arena::<8>::default();
    let first = arena.alloc(1, 1).unwrap();
    for (size, align) in [(0, 1), (1, 0), (1, 3), (usize::MAX, 2), (8, 1),
                          (usize::MAX, 1 << (usize::BITS - 1))] {
      assert!(arena.alloc(size, align).is_none());
    }
    assert_eq!(arena.stats(), Stats { capacity: 8, current: 1, peak: 1, failures: 6 });
    let rest = arena.alloc(7, 1).unwrap();
    assert_eq!(rest.as_ptr().addr(), first.as_ptr().addr() + 1);
    assert!(arena.alloc(1, 1).is_none());
    assert_eq!(arena.stats().current, 8);
  }

  #[test]
  fn padding_can_prevent_an_otherwise_exact_fit() {
    let arena = Arena::<32>::new();
    let _first = arena.alloc(1, 8).unwrap();
    let remaining = 32 - arena.stats().current;
    assert!(arena.alloc(remaining, 8).is_none());
    assert!(arena.alloc(remaining, 1).is_some());
    assert_eq!(arena.stats().current, 32);
  }

  #[test]
  fn reset_reclaims_space_and_preserves_history() {
    let mut arena = Arena::<12>::new();
    assert_eq!(arena.stats(), Stats { capacity: 12, current: 0, peak: 0, failures: 0 });
    let all = arena.alloc(12, 1).unwrap();
    assert_eq!(all, &[0; 12]);
    all.fill(42);
    assert!(arena.alloc(1, 1).is_none());
    arena.reset();
    assert_eq!(arena.stats(), Stats { capacity: 12, current: 0, peak: 12, failures: 1 });
    assert!(arena.alloc(2, 1).is_some());
    assert_eq!(arena.stats().peak, 12);
    arena.reset();
    assert!(arena.alloc(12, 1).is_some());
  }

  #[test]
  fn empty_arena() {
    let mut arena = Arena::<0>::new();
    assert!(arena.alloc(1, 1).is_none());
    arena.reset();
    assert_eq!(arena.stats(), Stats { capacity: 0, current: 0, peak: 0, failures: 1 });
  }
}
