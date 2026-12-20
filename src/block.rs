// SPDX-License-Identifier: MIT OR Apache-2.0

//! FIFO block transfers. Only the foreground task touches devices. A transfer
//! can fail after a successful prefix; writes are not atomic or crash durable.
//! Media must remain installed and exclusively owned until shutdown.

use core::task::Poll::{self, Pending, Ready};

#[path = "block/sd.rs"]
mod sd;
#[cfg(not(test))]
mod service;
#[cfg(not(test))]
pub use service::*;
#[cfg(test)]
#[path = "block/tests.rs"]
mod tests;

/// One logical sector, independent of card addressing mode.
pub type Sector = [u8; 512];

/// Transfer direction.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Op {
  /// Copy from media into the buffer.
  Read,
  /// Copy from the buffer through to media.
  Write,
}

/// Terminal request errors. Controller failures invalidate the SD cache.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
  /// Empty transfer or larger than one frame.
  Length,
  /// Exclusive end address cannot be represented.
  Overflow,
  /// At least one sector is outside the device.
  Range,
  /// No card detected.
  NoMedia,
  /// Card or capacity format not supported.
  Unsupported,
  /// Controller failed to progress before its deadline.
  Timeout,
  /// SDHCI interrupt status on failure.
  Host(u32),
  /// SD response on failure.
  Card(u32),
}

fn validate(start: u64, count: usize, capacity: u64) -> Result<(), Error> {
  if !(1..=128).contains(&count) { return Err(Error::Length); }
  let end = start.checked_add(count as u64).ok_or(Error::Overflow)?;
  if end > capacity { return Err(Error::Range); }
  Ok(())
}

// The caller must validate the entire range against capacity first and
// repeat a pending operation with the same arguments until it completes.
trait Device {
  fn capacity(&mut self) -> Poll<Result<u64, Error>>;
  fn transfer(&mut self, op: Op, lba: u64, data: &mut Sector) -> Poll<Result<(), Error>>;
}

struct Ram<const N: usize>([Sector; N]);

impl<const N: usize> Device for Ram<N> {
  fn capacity(&mut self) -> Poll<Result<u64, Error>> { Ready(Ok(N as u64)) }

  fn transfer(&mut self, op: Op, lba: u64, data: &mut Sector) -> Poll<Result<(), Error>> {
    let sector = &mut self.0[lba as usize];
    match op {
      Op::Read => *data = *sector,
      Op::Write => *sector = *data,
    }
    Ready(Ok(()))
  }
}

/// Cumulative direct-mapped cache counters, saturating at `usize::MAX`.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stats {
  /// Reads served without a device transfer.
  pub hits: usize,
  /// Reads that reached the device, including failed reads.
  pub misses: usize,
  /// Successful write-throughs.
  pub writes: usize,
  /// Successful replacements of a different sector.
  pub evictions: usize,
  /// Failed device transfers, excluding probes and invalid ranges.
  pub failures: usize,
}

struct Cache<D> {
  device: D,
  lines: [Option<(u64, Sector)>; 4],
  stats: Stats,
}

impl<D: Device> Cache<D> {
  fn new(device: D) -> Self { Self { device, lines: [None; 4], stats: Stats::default() } }

  fn step(&mut self, op: Op, start: u64, count: usize, done: usize, data: &mut Sector)
    -> Poll<Result<(), Error>>
  {
    validate(start, count, u64::MAX)?;
    let capacity = match self.device.capacity() {
      Pending => return Pending,
      Ready(Err(e)) => { self.lines.fill(None); return Ready(Err(e)); }
      Ready(Ok(n)) => n,
    };
    validate(start, count, capacity)?;
    let lba = start + done as u64;
    let line = &mut self.lines[lba as usize % 4];
    let stats = &mut self.stats;
    if op == Op::Read && let Some((tag, value)) = line && *tag == lba {
      stats.hits = stats.hits.saturating_add(1);
      *data = *value;
      return Ready(Ok(()));
    }
    let Ready(result) = self.device.transfer(op, lba, data) else { return Pending };
    if op == Op::Read { stats.misses = stats.misses.saturating_add(1); }
    if result.is_err() {
      stats.failures = stats.failures.saturating_add(1);
      self.lines.fill(None);
    } else {
      if op == Op::Write { stats.writes = stats.writes.saturating_add(1); }
      if line.as_ref().is_some_and(|(tag, _)| *tag != lba) {
        stats.evictions = stats.evictions.saturating_add(1);
      }
      *line = Some((lba, *data));
    }
    Ready(result)
  }
}
