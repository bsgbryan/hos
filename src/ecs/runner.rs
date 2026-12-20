// SPDX-License-Identifier: MIT OR Apache-2.0

use super::{Command, Entity, Error, Runner, Stats, World};
use core::task::Poll;
use crate::channel::mpsc::Receiver;
#[cfg(not(test))]
use crate::{channel::Mpsc, runtime::scheduler::Step};
#[cfg(test)]
use crate::scheduler::Step;

/// Number of waiting requests, excluding the active tick.
pub const QUEUED: usize = 16;

/// Work accepted from any core. Requests cannot interleave with an active tick.
#[derive(Clone, Copy)]
pub enum Op {
  /// Execute a single structural change between ticks.
  Apply(Command),
  /// Run all systems in order, then commit their queued changes in FIFO order.
  Tick,
}

/// One completion per accepted request, on core zero outside the FIFO lock.
pub struct Request {
  /// Correlation value returned unchanged.
  pub tag: usize,
  /// Work to schedule.
  pub op: Op,
  /// Bounded foreground callback, permitted to submit more work.
  pub complete: fn(Report),
}

/// A tick continues after individual errors and reports the first; `stats`
/// includes all reported failures. Earlier successful effects are retained.
pub struct Report {
  /// Original request tag.
  pub tag: usize,
  /// Affected ID for a command (stale after destruction), or None for a tick.
  pub result: Result<Option<Entity>, Error>,
  /// Cumulative owner-side counters after this operation.
  pub stats: Stats,
}

#[cfg(not(test))]
static QUEUE: Mpsc<Request, QUEUED> = Mpsc::new();

/// Submit after SMP startup. A full FIFO returns ownership without a callback.
#[cfg(not(test))]
pub fn submit(request: Request) -> Result<(), Request> {
  QUEUE.send_and_notify(request, crate::runtime::notify_ecs)
}

/// Cross-core contention, occupancy and rejection counters.
#[cfg(not(test))]
pub fn queue_stats() -> crate::channel::Stats { QUEUE.stats() }

#[cfg(not(test))]
pub(crate) fn task(world: World<'_>) -> impl FnMut() -> Step {
  dispatcher(world, QUEUE.receiver().expect("duplicate ECS task"))
}

pub(super) fn dispatcher(world: World<'_>, mut requests: Receiver<'_, Request, QUEUED>)
  -> impl FnMut() -> Step
{
  let mut active = None;
  let mut runner = Runner::new(world);
  move || {
    let Some(request) = active.take().or_else(|| requests.try_recv()) else { return Step::Wait };
    let result = match request.op {
      Op::Apply(command) => runner.apply(command).map(Some),
      Op::Tick => match runner.step_tick() {
        Poll::Pending => {
          active = Some(request);
          return Step::Yield;
        }
        Poll::Ready(result) => result.map(|()| None),
      },
    };
    (request.complete)(Report { tag: request.tag, result, stats: runner.stats() });
    Step::Yield
  }
}
