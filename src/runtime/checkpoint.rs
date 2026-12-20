// SPDX-License-Identifier: MIT OR Apache-2.0

//! One foreground transaction at a time. As with other HOSFS clients, reserve
//! the single volume and its raw media for this transaction until release is confirmed.

use crate::{
  adventure::{SAVE_SIZE, State}, block::{self, Buffer, Target},
  fs::{self, Error, Kind, Op, Path, Value}, memory::alloc_frame,
  synchronization::{SpinLock, interface::Mutex},
};

type Outcome = Result<Option<State>, &'static str>;
type Submitted = Result<(), &'static str>;
const QUEUE: &str = "STORAGE QUEUE FULL";
const MEDIA: &str = "NOT A QUEST DISK";
const IO: &str = "SD READ ERROR";
const INVALID: &str = "INVALID SAVE";
const SECTORS: u64 = (32 << 20) / 512;

#[derive(Clone, Copy)]
pub(super) enum Completion {
  Released(Outcome),
  Unreleased,
}

enum Slot {
  Idle,
  Active(Option<State>),
  RetryUnmount(Outcome),
  Unmounting(Outcome),
  Ready(Completion),
}

static SLOT: SpinLock<Slot> = SpinLock::new(Slot::Idle);

pub(super) fn start(save: Option<State>) -> Submitted {
  SLOT.lock(|slot| {
    if !matches!(slot, Slot::Idle) { return Err("CHECKPOINT BUSY"); }
    *slot = Slot::Active(save);
    Ok(())
  })?;
  let result = if save.is_some() { probe(128, 1) } else { issue(Op::Mount(Target::Sd)) };
  if result.is_err() { SLOT.lock(|slot| *slot = Slot::Idle); }
  result
}

#[cfg(not(feature = "desktop"))]
pub(super) fn poll() -> Option<Outcome> {
  completion().map(|done| match done {
    Completion::Released(result) => result,
    Completion::Unreleased => Err("UNMOUNT FAILED"),
  })
}

pub(super) fn completion() -> Option<Completion> {
  let mut retry = None;
  let ready = SLOT.lock(|slot| match *slot {
    Slot::Ready(result) => { *slot = Slot::Idle; Some(result) }
    Slot::RetryUnmount(result) => {
      *slot = Slot::Unmounting(result);
      retry = Some(result);
      None
    }
    _ => None,
  });
  if let Some(result) = retry { submit_unmount(result); }
  ready
}

fn finish(result: Outcome) {
  publish(Completion::Released(result));
}

fn publish(done: Completion) {
  SLOT.lock(|slot| *slot = Slot::Ready(done));
  super::wake_console();
}

fn unmount(result: Outcome) {
  SLOT.lock(|slot| *slot = Slot::Unmounting(result));
  submit_unmount(result);
}

fn submit_unmount(result: Outcome) {
  if fs::submit(Op::Unmount, unmounted).is_err() {
    // A rejected request has no callback. Retry once per console turn.
    SLOT.lock(|slot| *slot = Slot::RetryUnmount(result));
    super::wake_console();
  }
}

fn unmounted(report: fs::Report) {
  let Some(result) = SLOT.lock(|slot| match *slot {
    Slot::Unmounting(result) => Some(result),
    _ => None,
  }) else { return };
  // Failed directory publication may already have invalidated the mount.
  match report.result {
    Ok(Value::Done) => finish(result),
    Err(Error::Unmounted) if result.is_err() => finish(result),
    _ => publish(Completion::Unreleased),
  }
}

fn issue(op: Op) -> Submitted { fs::submit(op, advance).map_err(|_| QUEUE) }

fn probe(start: u64, count: usize) -> Submitted {
  let frame = alloc_frame().ok_or("NO FREE FRAME")?;
  let buffer = Buffer::new(frame, count).map_err(|_| IO)?;
  block::submit(block::Request {
    tag: 0, target: Target::Sd, op: block::Op::Read, start, buffer, complete: inspected,
  }).map_err(|_| QUEUE)
}

fn inspected(mut report: block::Report) {
  let start = report.request.start;
  let sectors = report.request.buffer.sectors();
  let complete = report.result.is_ok() && report.done == sectors.len();
  // Only a corrupt mount on marked media reaches the capacity probes. The
  // block service validates the range before dispatching a device transfer.
  let result = match start {
    SECTORS if report.result == Err(block::Error::Range) && report.done == 0 => {
      drop(report);
      probe(0, 128)
    }
    _ if !complete => Err(IO),
    128 => {
      let label: &[u8] = if cfg!(feature = "desktop") { b"HOS village disk v1" } else { b"HOS adventure disk v1" };
      let bytes = sectors.as_flattened();
      if bytes.len() != 512 || !bytes.starts_with(label) || bytes[label.len()..].iter().any(|&b| b != 0) {
        Err(MEDIA)
      } else { issue(Op::Mount(Target::Sd)) }
    }
    n if n == SECTORS - 1 => { drop(report); probe(SECTORS, 1) }
    0 if sectors.len() == 128 && sectors.as_flattened().iter().all(|&b| b == 0) => {
      issue(Op::Format(Target::Sd))
    }
    _ => Err(MEDIA),
  };
  if let Err(error) = result { finish(Err(error)); }
}

fn diagnostic(error: Error) -> &'static str {
  match error {
    Error::Missing => "NO SAVE",
    Error::Busy => "VOLUME BUSY",
    Error::Full | Error::Fragmented => "DISK FULL",
    Error::NoFrame => "NO FREE FRAME",
    Error::Legacy | Error::Denied => "READ ONLY",
    Error::Corrupt => "CORRUPT DISK",
    Error::Device(_) => "SD IO ERROR",
    _ => "HOSFS ERROR",
  }
}

fn advance(report: fs::Report) {
  let save = SLOT.lock(|slot| match *slot { Slot::Active(save) => save, _ => None });
  if matches!(report.op, Op::Mount(_) | Op::Format(_)) && let Err(error) = report.result {
    // Never unmount somebody else's volume or treat an I/O error as blank.
    if !cfg!(feature = "desktop") && matches!(report.op, Op::Mount(_)) && save.is_some() && error == Error::Corrupt {
      if let Err(e) = probe(SECTORS - 1, 1) { finish(Err(e)); }
    } else { finish(Err(diagnostic(error))); }
    return;
  }
  // Consume the report (and any returned lease) before submitting Unmount.
  match mounted(report, save) {
    Ok(Progress::Pending) => {}
    Ok(Progress::Done(result)) => unmount(Ok(result)),
    Err(error) => unmount(Err(error)),
  }
}

enum Progress { Pending, Done(Option<State>) }

fn mounted(report: fs::Report, save: Option<State>) -> Result<Progress, &'static str> {
  let next = match (report.op, report.result) {
    (Op::Mount(_) | Op::Format(_), Ok(Value::Done)) => {
      Op::Open(Path::parse("/quest").map_err(diagnostic)?, save.is_some())
    }
    (Op::Open(path, true), Err(Error::Missing)) => Op::Create(path, Kind::File),
    (Op::Create(path, _), Ok(Value::Done)) => Op::Open(path, true),
    (Op::Open(_, false), Ok(Value::Opened(file))) => Op::Read(file),
    (Op::Open(_, true), Ok(Value::Opened(mut file))) => {
      let bytes = save.ok_or(INVALID)?.encode();
      file.contents().get_mut(..SAVE_SIZE).ok_or(INVALID)?.copy_from_slice(&bytes);
      Op::Write(file, SAVE_SIZE)
    }
    (Op::Write(_, SAVE_SIZE), Ok(Value::Bytes(SAVE_SIZE))) => return Ok(Progress::Done(None)),
    (Op::Read(mut file), Ok(Value::Bytes(SAVE_SIZE))) => {
      let bytes = file.contents().get(..SAVE_SIZE).ok_or(INVALID)?;
      return State::decode(bytes).map(|state| Progress::Done(Some(state))).map_err(|_| INVALID);
    }
    (_, Err(error)) => return Err(diagnostic(error)),
    _ => return Err(INVALID),
  };
  issue(next)?;
  Ok(Progress::Pending)
}
