// SPDX-License-Identifier: MIT OR Apache-2.0

use super::*;
use crate::{channel::{self, Completion, Mpsc}, memory, runtime::scheduler::Step};

/// Exclusive frame lease. Only the initialized prefix is accessible.
pub struct Buffer {
  frame: memory::Frame,
  count: usize,
}

impl Buffer {
  /// Zero the requested sectors, returning the untouched frame for invalid lengths.
  pub fn new(frame: memory::Frame, count: usize) -> Result<Self, memory::Frame> {
    let mut buffer = Self { frame, count: 0 };
    if buffer.resize(count).is_err() { return Err(buffer.frame); }
    Ok(buffer)
  }

  /// Reuse a returned transfer frame. Never expose stale bytes on growth.
  pub(crate) fn resize(&mut self, count: usize) -> Result<(), Error> {
    if !(1..=memory::FRAME_SIZE / size_of::<Sector>()).contains(&count) { return Err(Error::Length); }
    let old = self.count;
    if count > old {
      // SAFETY: the exclusive lease owns the whole identity-mapped frame.
      // Initialize the checked suffix before extending the accessible prefix.
      unsafe { (self.frame.address() as *mut Sector).add(old).write_bytes(0, count - old); }
    }
    self.count = count;
    Ok(())
  }

  /// Borrow the entire transfer, never the uninitialized frame tail.
  pub fn sectors(&mut self) -> &mut [Sector] {
    // SAFETY: new established initialization and bounds; the borrow excludes all other access.
    unsafe { core::slice::from_raw_parts_mut(self.frame.address() as *mut Sector, self.count) }
  }
}

/// Independent media with separate caches.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Target {
  /// Sixteen volatile, initially zeroed sectors.
  Ram,
  /// SDHCI slot; initialized on demand.
  Sd,
}

/// One FIFO entry. The caller chooses a correlation tag.
pub struct Request {
  /// Returned unchanged; uniqueness is the caller's responsibility.
  pub tag: usize,
  /// Device to access.
  pub target: Target,
  /// Read or write.
  pub op: Op,
  /// First logical sector.
  pub start: u64,
  /// Its initialized length determines the transfer size.
  pub buffer: Buffer,
  /// Called exactly once on core zero for accepted requests.
  pub complete: fn(Report),
}

/// Terminal result. On error only the completed prefix is guaranteed.
pub struct Report {
  /// Original request including the frame, available for resubmission.
  pub request: Request,
  /// Number of successfully transferred sectors.
  pub done: usize,
  /// Success or reason for stopping.
  pub result: Result<(), Error>,
  /// Snapshot for the selected device.
  pub stats: Stats,
}

static QUEUE: Mpsc<Request, 8> = Mpsc::new();

/// Submit after SMP initialization. Full queue returns ownership without a callback.
pub fn submit(request: Request) -> Result<(), Request> {
  QUEUE.send_and_notify(request, crate::runtime::notify_block)
}

/// Waiting requests only; excludes the one active request and posted reports.
pub fn queue_stats() -> channel::Stats { QUEUE.stats() }

pub(crate) fn task() -> impl FnMut() -> Step {
  let mut rx = QUEUE.receiver().expect("duplicate storage task");
  let mut ram = Cache::new(Ram([[0; 512]; 16]));
  let mut sd = Cache::new(sd::Sd::new(sd::Host));
  let mut active = None;
  let mut delivery = None;
  move || {
    if delivery.is_none() {
      let Some((mut req, mut done)) = active.take().or_else(|| rx.try_recv().map(|r| (r, 0)))
        else { return Step::Wait };
      let count = req.buffer.count;
      let sector = &mut req.buffer.sectors()[done];
      let (progress, stats) = match req.target {
        Target::Ram => (ram.step(req.op, req.start, count, done, sector), ram.stats),
        Target::Sd => (sd.step(req.op, req.start, count, done, sector), sd.stats),
      };
      if progress == Ready(Ok(())) {
        done += 1;
        #[cfg(feature = "fs_test")]
        if req.op == Op::Write && crate::runtime::fs_test::cut_power() {
          // The harness terminates this VM before any more storage work.
          return Step::Wait;
        }
      }
      match progress {
        Ready(result) if result.is_err() || done == count => {
          delivery = Some(Completion::Block(Report { request: req, done, result, stats }));
        }
        _ => { active = Some((req, done)); return Step::Yield; }
      }
    }
    // Never replay a completed write when the shared completion queue is full.
    delivery = channel::post(delivery.take().unwrap()).err();
    Step::Yield
  }
}
