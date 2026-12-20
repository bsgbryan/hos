// SPDX-License-Identifier: MIT OR Apache-2.0

use super::*;
use crate::{
  bsp::driver, channel::{Completion, post}, exception::asynchronous::Local, interrupt::LocalIrq,
  runtime::{self, scheduler::Step}, synchronization::{SpinLock, interface::Mutex}, time::time_manager,
};

static TX: SpinLock<Queue> = SpinLock::new(Queue::new());

fn access<R>(f: impl FnOnce(&mut Queue) -> R) -> R {
  Local.with_masked(|| TX.lock(f))
}

fn submit(bytes: &[u8], deadline: Option<u64>, callback: Option<fn(Report)>) -> Result<Id, Error> {
  let id = access(|q| q.submit(bytes, deadline, callback, time_manager().now()))?;
  // Even a follower may introduce an earlier timeout than the current head.
  runtime::notify_io();
  Ok(id)
}

/// Queue a copied UART write from any core after startup. `deadline` is an
/// optional absolute physical counter value. The callback runs on core 0.
pub fn write(bytes: &[u8], deadline: Option<u64>, callback: fn(Report)) -> Result<Id, Error> {
  submit(bytes, deadline, Some(callback))
}

/// Stop future writes for this ID. Returns false for stale or already stopped
/// requests. The normal completion callback reports the accepted prefix.
pub fn cancel(id: Id) -> bool {
  let stopped = access(|q| q.stop(id, Status::Cancelled));
  if stopped { runtime::notify_io(); }
  stopped
}

/// Snapshot of all asynchronous TX activity since boot.
pub fn stats() -> Stats { access(|q| q.stats) }

pub(crate) fn echo(bytes: &[u8]) -> bool {
  match submit(bytes, None, None) {
    Ok(_) => true,
    Err(Error::Full) => false,
    Err(e) => panic!("Invalid echo submission: {e:?}"),
  }
}

pub(crate) fn alarm_failed() {
  access(Queue::alarm_failed);
  runtime::wake_io();
}

pub(crate) fn task() -> impl FnMut() -> Step {
  let tx = driver::Transmitter::claim().expect("Cannot start UART dispatcher");
  let mut pending = None;
  move || turn(&mut pending, |b| tx.try_tx(b), || tx.arm(), || tx.disarm())
}

#[cfg(feature = "io_test")]
pub(crate) fn stalled_task() -> impl FnMut() -> Step {
  let mut pending = None;
  move || turn(&mut pending, |_| false, || true, || {})
}

fn turn(
  pending: &mut Option<Completion>, send: impl Fn(u8) -> bool, arm: impl Fn() -> bool, disarm: impl Fn(),
) -> Step {
  // Completion traffic can fill independently of the device queue. Keep one
  // result locally and yield to the consumer rather than losing a callback.
  if let Some(message) = pending.take() && let Err(message) = post(message) {
    *pending = Some(message);
    return Step::Yield;
  }
  let progress = access(|q| q.step(|| time_manager().now(), send));
  match progress {
    Progress::Idle => { disarm(); Step::Wait }
    Progress::Blocked(deadline) => {
      if !arm() { return Step::Yield; }
      deadline.map_or(Step::Wait, Step::SleepUntil)
    }
    Progress::Finished { report, callback, wake_echo, more } => {
      disarm();
      if wake_echo { runtime::wake_console(); }
      if let Some(run) = callback { *pending = post(Completion::Io(run, report)).err(); }
      if more || pending.is_some() { Step::Yield } else { Step::Wait }
    }
  }
}
