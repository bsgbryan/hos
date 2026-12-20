// SPDX-License-Identifier: MIT OR Apache-2.0

//! Worker results for the boot-core scheduler, never dispatched in interrupt context.

use crate::{bsp, channel::{Mpsc, Stats}, memory::Frame, smp};
use super::{READY, scheduler::Step};

const READY_BIT: u64 = 1 << 1;
const BATCH: usize = 8;
static QUEUE: Mpsc<Completion, 16> = Mpsc::new();

/// A short foreground callback and its owned argument. A frame is moved, not copied.
pub enum Completion {
  /// Return one word of state.
  Value(fn(usize), usize),
  /// Transfer a physical frame lease to core 0.
  Frame(fn(Frame), Frame),
  /// Deliver the terminal state of an asynchronous device request.
  Block(crate::block::Report),
  /// Deliver an asynchronous UART result.
  Io(fn(crate::io::Report), crate::io::Report),
}

/// Schedule a callback on core 0 after SMP initialization. A full queue returns
/// the entire completion so the caller can retry, redirect or drop its payload.
pub fn post(message: Completion) -> Result<(), Completion> {
  QUEUE.send_and_notify(message, || {
    READY.publish_and_notify(READY_BIT, || {
      if smp::current_core() != 0 { bsp::notify_boot(); }
    });
  })
}

/// Return a consistent snapshot of the boot-core completion queue.
pub fn completion_stats() -> Stats { QUEUE.stats() }

pub(super) fn task() -> impl FnMut() -> Step {
  let mut receiver = QUEUE.receiver().expect("Completion task already registered");
  move || {
    let more = receiver.drain_turn(BATCH, |message| match message {
      Completion::Value(run, value) => run(value),
      Completion::Frame(run, frame) => run(frame),
      Completion::Block(report) => (report.request.complete)(report),
      Completion::Io(run, report) => run(report),
    });
    if more { Step::Yield } else { Step::Wait }
  }
}
