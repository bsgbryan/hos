// SPDX-License-Identifier: MIT OR Apache-2.0

//! Bounded asynchronous UART writes. Only the core-zero dispatcher touches the device.

#[cfg(not(test))]
mod service;
#[cfg(not(test))]
pub use service::{cancel, stats, write};
#[cfg(not(test))]
pub(crate) use service::{alarm_failed, echo, task};
#[cfg(all(not(test), feature = "io_test"))]
pub(crate) use service::stalled_task;

/// Maximum bytes copied per request.
pub const MAX_WRITE: usize = 64;
/// Number of outstanding writes, including echo and the active request.
pub const CAPACITY: usize = 8;
const BATCH: usize = 16;

/// Stable request identifier. IDs are never reused during a boot.
#[derive(Debug, Copy, Clone, Eq, PartialEq, Ord, PartialOrd)]
pub struct Id(u64);

/// Submission failed; no bytes were queued and no callback will run.
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum Error {
  /// The payload must contain 1 to MAX_WRITE bytes.
  Length,
  /// The deadline would cross the architectural counter boundary.
  Deadline,
  /// All slots are occupied. Retry later without spinning.
  Full,
  /// No more unique IDs can be issued this boot.
  IdExhausted,
}

/// Terminal state of a write. Bytes already in the FIFO cannot be retracted.
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum Status {
  /// The UART accepted every byte, not necessarily shifted onto the wire yet.
  Accepted,
  /// The caller stopped the remaining transfer.
  Cancelled,
  /// The absolute deadline was reached before the next byte.
  TimedOut,
  /// No timer could be armed to guarantee this deadline while stalled.
  TimerUnavailable,
}

/// Delivered once in core-zero foreground context.
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub struct Report {
  /// The identifier returned by submission.
  pub id: Id,
  /// Reason for completion.
  pub status: Status,
  /// Prefix accepted by the hardware, even on cancellation or timeout.
  pub bytes: usize,
  /// Counter ticks from submission to terminal processing, excluding callback delay.
  pub ticks: u64,
}

/// Saturating counters for asynchronous writes, including echo, not boot diagnostics.
#[derive(Debug, Copy, Clone, Default, Eq, PartialEq)]
pub struct Stats {
  /// Occupied request slots.
  pub current: usize,
  /// High-water mark in slots.
  pub peak: usize,
  /// Successful submissions.
  pub submitted: u64,
  /// Invalid or rejected submissions.
  pub rejected: u64,
  /// Writes completely accepted by the FIFO.
  pub completed: u64,
  /// Bytes accepted across all outcomes.
  pub bytes: u64,
  /// Requests stopped by cancellation.
  pub cancelled: u64,
  /// Requests exceeding their deadline.
  pub timed_out: u64,
  /// Requests stopped because a deadline could not be armed.
  pub timer_failures: u64,
  /// Number of FIFO-full observations.
  pub stalls: u64,
  /// Sum of request latency in counter ticks, across all terminal outcomes.
  pub total_ticks: u64,
  /// Worst observed request latency in ticks.
  pub max_ticks: u64,
}

struct Request {
  id: Id,
  bytes: [u8; MAX_WRITE],
  len: usize,
  offset: usize,
  start: u64,
  deadline: Option<u64>,
  stopped: Option<Status>,
  callback: Option<fn(Report)>,
}

struct Queue {
  slots: [Option<Request>; CAPACITY],
  sequence: u64,
  stats: Stats,
  echo_waiting: bool,
  sleeping: Option<Id>,
}

enum Progress {
  Idle,
  Blocked(Option<u64>),
  Finished { report: Report, callback: Option<fn(Report)>, wake_echo: bool, more: bool },
}

impl Queue {
  const fn new() -> Self {
    Self {
      slots: [const { None }; CAPACITY], sequence: 0, echo_waiting: false, sleeping: None,
      stats: Stats { current: 0, peak: 0, submitted: 0, rejected: 0, completed: 0, bytes: 0,
        cancelled: 0, timed_out: 0, timer_failures: 0, stalls: 0, total_ticks: 0, max_ticks: 0 },
    }
  }

  fn submit(&mut self, bytes: &[u8], deadline: Option<u64>, callback: Option<fn(Report)>, now: u64) -> Result<Id, Error> {
    let result = self.insert(bytes, deadline, callback, now);
    if let Err(error) = result {
      self.stats.rejected = self.stats.rejected.saturating_add(1);
      if callback.is_none() && error == Error::Full { self.echo_waiting = true; }
    }
    result
  }

  fn insert(&mut self, bytes: &[u8], deadline: Option<u64>, callback: Option<fn(Report)>, now: u64) -> Result<Id, Error> {
    if !(1..=MAX_WRITE).contains(&bytes.len()) { return Err(Error::Length); }
    if deadline.is_some_and(|at| at > now && at >> 56 != now >> 56) { return Err(Error::Deadline); }
    let slot = self.slots.iter_mut().find(|s| s.is_none()).ok_or(Error::Full)?;
    self.sequence = self.sequence.checked_add(1).ok_or(Error::IdExhausted)?;
    let id = Id(self.sequence);
    let mut data = [0; MAX_WRITE];
    data[..bytes.len()].copy_from_slice(bytes);
    *slot = Some(Request { id, bytes: data, len: bytes.len(), offset: 0, start: now, deadline, callback, stopped: None });
    self.stats.current += 1;
    self.stats.peak = self.stats.peak.max(self.stats.current);
    self.stats.submitted = self.sequence;
    Ok(id)
  }

  fn stop(&mut self, id: Id, reason: Status) -> bool {
    let Some(req) = self.slots.iter_mut().flatten().find(|r| r.id == id) else { return false };
    if req.stopped.is_some() { return false; }
    req.stopped = Some(reason);
    true
  }

  fn alarm_failed(&mut self) {
    if let Some(id) = self.sleeping.take() { self.stop(id, Status::TimerUnavailable); }
  }

  // One request and at most BATCH register writes per turn. Retire expired
  // followers even when the head cannot progress. Only the oldest may send.
  fn step(&mut self, mut now: impl FnMut() -> u64, mut send: impl FnMut(u8) -> bool) -> Progress {
    self.sleeping = None;
    let tick = now();
    let Some((index, _)) = self.slots.iter().enumerate().filter_map(|(i, s)| s.as_ref().map(|r| (i, r)))
      .min_by_key(|(_, r)| (r.stopped.is_none() && r.deadline.is_none_or(|at| tick < at), r.id))
      else { return Progress::Idle };
    let r = self.slots[index].as_mut().unwrap();
    let mut status = r.stopped;
    if status.is_none() {
      for _ in 0..BATCH {
        if r.deadline.is_some_and(|at| now() >= at) { status = Some(Status::TimedOut); break; }
        if !send(r.bytes[r.offset]) {
          self.stats.stalls = self.stats.stalls.saturating_add(1);
          break;
        }
        r.offset += 1;
        self.stats.bytes = self.stats.bytes.saturating_add(1);
        if r.offset == r.len { status = Some(Status::Accepted); break; }
      }
    }
    let Some(status) = status else {
      let earliest = self.slots.iter().flatten().filter_map(|r| Some((r.deadline?, r.id))).min();
      self.sleeping = earliest.map(|(_, id)| id);
      return Progress::Blocked(earliest.map(|(at, _)| at));
    };
    let ticks = now().wrapping_sub(r.start);
    let report = Report { id: r.id, status, bytes: r.offset, ticks };
    let callback = r.callback;
    self.slots[index] = None;
    let s = &mut self.stats;
    s.current -= 1;
    s.total_ticks = s.total_ticks.saturating_add(ticks);
    s.max_ticks = s.max_ticks.max(ticks);
    let counter = match status {
      Status::Accepted => &mut s.completed,
      Status::Cancelled => &mut s.cancelled,
      Status::TimedOut => &mut s.timed_out,
      Status::TimerUnavailable => &mut s.timer_failures,
    };
    *counter = counter.saturating_add(1);
    Progress::Finished { report, callback, wake_echo: core::mem::take(&mut self.echo_waiting), more: s.current != 0 }
  }
}

#[cfg(test)]
#[path = "io/tests.rs"]
mod tests;
