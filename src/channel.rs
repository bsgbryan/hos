// SPDX-License-Identifier: MIT OR Apache-2.0

//! Fixed-capacity, ownership-transferring inter-core channels. No heap or disconnect protocol.

#[path = "channel/spsc.rs"]
pub mod spsc;
#[path = "channel/mpsc.rs"]
pub mod mpsc;

pub use mpsc::Mpsc;
pub use spsc::Spsc;
#[cfg(not(test))]
pub use crate::runtime::completion::{Completion, completion_stats, post};

/// Occupancy and cumulative traffic. Counters saturate at `usize::MAX`.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Stats {
  /// Total usable slots.
  pub capacity: usize,
  /// Messages awaiting receipt.
  pub current: usize,
  /// Maximum simultaneous occupancy.
  pub peak: usize,
  /// Successfully enqueued messages.
  pub sent: usize,
  /// Successfully dequeued messages.
  pub received: usize,
  /// Full-queue attempts; ownership stayed with the caller.
  pub rejected: usize,
  /// Send attempts that initially encountered a held lock (always zero for SPSC).
  pub contended: usize,
}
