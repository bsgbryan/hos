// SPDX-License-Identifier: MIT OR Apache-2.0

use super::{Error, Info, Kind, Path, Volume, native::Native};
use crate::channel::Mpsc;
#[cfg(not(test))]
use crate::{block, memory, runtime::{self, scheduler::Step}};
#[cfg(test)]
use super::tests::{device as block, memory, runtime};
#[cfg(test)]
use crate::scheduler::Step;
use block::{Buffer, Sector, Target};
use core::sync::atomic::{AtomicU16, Ordering::AcqRel};

static LEASES: AtomicU16 = AtomicU16::new(0);
static QUEUE: Mpsc<(Op, fn(Report)), 8> = Mpsc::new();
static REPLY: Mpsc<block::Report, 1> = Mpsc::new();

/// Exclusive file lease and one initialized sector of caller-owned staging space.
/// Drop releases both. Editing this buffer does not write the file.
pub struct File {
  id: u8,
  writable: bool,
  buffer: Buffer,
}

impl File {
  /// Contents after a successful read, or input for the next whole-file write.
  pub fn bytes(&mut self) -> &mut Sector { &mut self.buffer.sectors()[0] }
}

impl Drop for File {
  fn drop(&mut self) { LEASES.fetch_and(!(1 << self.id), AcqRel); }
}

/// Owned, asynchronous operations on the single mounted volume.
pub enum Op {
  /// Destructively replace the directory on an unmounted device. Does not erase data sectors.
  Format(Target),
  /// Validate and mount; never implicitly format.
  Mount(Target),
  /// Forget the volume. Fails while a file is leased.
  Unmount,
  /// Create an empty entry; parents must already exist.
  Create(Path, Kind),
  /// Unlink a closed file or empty directory. Read-only protects contents, not the name.
  Remove(Path),
  /// Permanently disable writes to a closed file.
  Seal(Path),
  /// Query metadata.
  Stat(Path),
  /// Enumerate a direct child by zero-based index.
  List(Path, usize),
  /// Acquire an exclusive handle, optionally allowing writes.
  Open(Path, bool),
  /// Read and verify the entire file. The returned operation owns the handle.
  Read(File),
  /// Replace contents with the first N staging bytes. Zero truncates.
  Write(File, usize),
}

/// Result payload of a successful operation.
pub enum Value {
  /// No additional payload.
  Done,
  /// Lookup or listing result; None marks the end of a directory.
  Entry(Option<Info>),
  /// Exclusive lease returned by open.
  Opened(File),
  /// Number of bytes read or written.
  Bytes(usize),
}

/// Foreground completion, including ownership of read/write handles even on failure.
pub struct Report {
  /// Submitted operation.
  pub op: Op,
  /// Terminal status.
  pub result: Result<Value, Error>,
}

/// Submit from any core after runtime startup. Full queue returns the operation
/// unchanged. Accepted operations receive one callback on core zero outside locks.
pub fn submit(op: Op, complete: fn(Report)) -> Result<(), Op> {
  QUEUE.send_and_notify((op, complete), runtime::notify_fs).map_err(|(op, _)| op)
}

fn buffer() -> Result<Buffer, Error> {
  Buffer::new(memory::alloc_frame().ok_or(Error::NoFrame)?, 1).map_err(|_| Error::Size)
}

fn reply(report: block::Report) {
  // Only one block request can be outstanding; its reply is consumed before the next issue.
  assert!(REPLY.send_and_notify(report, runtime::notify_fs).is_ok());
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage { Mount, Read, Data, Publish }

struct Flight<V> {
  stage: Stage,
  next: V,
  // None while the block task owns the transfer frame.
  pending: Option<block::Request>,
}

impl<V: Volume> Flight<V> {
  fn new(target: Target, stage: Stage, next: V, lba: u8, mut buffer: Buffer) -> Self {
    if stage == Stage::Publish { next.encode(&mut buffer.sectors()[0]); }
    let op = match stage {
      Stage::Mount | Stage::Read => block::Op::Read,
      Stage::Data | Stage::Publish => block::Op::Write,
    };
    let request = block::Request { target, op, start: u64::from(lba), buffer, tag: 0, complete: reply };
    Self { stage, next, pending: Some(request) }
  }
}

struct Service<V> {
  mounted: Option<(Target, V)>,
  flight: Option<Flight<V>>,
}

impl<V: Volume> Service<V> {
  fn begin(&mut self, op: &mut Op) -> Result<Option<Value>, Error> {
    let leases = LEASES.load(core::sync::atomic::Ordering::Acquire);
    if let Op::Format(target) | Op::Mount(target) = *op {
      if self.mounted.is_some() || leases != 0 { return Err(Error::Busy); }
      let stage = if matches!(op, Op::Format(_)) { Stage::Publish } else { Stage::Mount };
      self.flight = Some(Flight::new(target, stage, V::empty(), 0, buffer()?));
      return Ok(None);
    }
    let (target, table) = self.mounted.as_ref().ok_or(Error::Unmounted)?;
    let mut next = *table;
    match op {
      Op::Mount(_) | Op::Format(_) => unreachable!(),
      Op::Unmount => {
        if leases != 0 { return Err(Error::Busy); }
        self.mounted = None;
        return Ok(Some(Value::Done));
      }
      Op::Stat(p) => return Ok(Some(Value::Entry(Some(table.stat(p)?)))),
      Op::List(p, index) => return Ok(Some(Value::Entry(table.list(p, *index)?))),
      Op::Create(p, kind) => next.create(p, *kind)?,
      Op::Seal(p) => next.seal(p, leases)?,
      Op::Remove(p) => next.remove(p, leases)?,
      Op::Open(p, writable) => {
        let id = table.file(p, *writable)?;
        if leases & (1 << id) != 0 { return Err(Error::Busy); }
        let file = File { id, writable: *writable, buffer: buffer()? };
        // Only this task acquires leases; other cores can concurrently release them.
        LEASES.fetch_or(1 << id, AcqRel);
        return Ok(Some(Value::Opened(file)));
      }
      Op::Read(file) => {
        let lba = table.extent(file.id)?;
        if lba == 0 { file.bytes().fill(0); return Ok(Some(Value::Bytes(0))); }
        self.flight = Some(Flight::new(*target, Stage::Read, next, lba, buffer()?));
        return Ok(None);
      }
      Op::Write(file, count) => {
        if !file.writable { return Err(Error::Denied); }
        let id = file.id;
        let bytes = file.bytes().get(..*count).ok_or(Error::Size)?;
        let mut scratch = buffer()?;
        let lba = next.replace(id, bytes, &mut scratch.sectors()[0])?;
        let stage = if lba == 0 { Stage::Publish } else { Stage::Data };
        self.flight = Some(Flight::new(*target, stage, next, lba, scratch));
        return Ok(None);
      }
    }
    self.flight = Some(Flight::new(*target, Stage::Publish, next, 0, buffer()?));
    Ok(None)
  }

  fn finish(&mut self, op: &mut Op, report: block::Report) -> Result<Option<Value>, Error> {
    let Flight { stage, next, .. } = self.flight.take().unwrap();
    if let Err(error) = report.result {
      // A failed metadata write may have reached the card. Do not continue
      // allocating against an uncertain directory; require a fresh mount.
      if stage == Stage::Publish { self.mounted = None; }
      return Err(Error::Device(error));
    }
    let block::Request { target, mut buffer, .. } = report.request;
    match stage {
      Stage::Mount => self.mounted = Some((target, V::decode(&buffer.sectors()[0])?)),
      Stage::Read => {
        let Op::Read(file) = op else { unreachable!() };
        let data = &buffer.sectors()[0];
        let size = next.verify(file.id, data)?;
        file.bytes()[..size].copy_from_slice(&data[..size]);
        file.bytes()[size..].fill(0);
        return Ok(Some(Value::Bytes(size)));
      }
      Stage::Data => {
        self.flight = Some(Flight::new(target, Stage::Publish, next, 0, buffer));
        return Ok(None);
      }
      Stage::Publish => {
        self.mounted = Some((target, next));
        if let Op::Write(_, count) = op { return Ok(Some(Value::Bytes(*count))); }
      }
    }
    Ok(Some(Value::Done))
  }
}

pub(crate) fn task() -> impl FnMut() -> Step {
  let mut requests = QUEUE.receiver().unwrap();
  let mut replies = REPLY.receiver().unwrap();
  let mut service = Service::<Native> { mounted: None, flight: None };
  let mut active = None;
  move || {
    let Some((mut op, complete)) = active.take().or_else(|| requests.try_recv()) else { return Step::Wait };
    let progress = match &service.flight {
      None => service.begin(&mut op),
      Some(f) if f.pending.is_some() => Ok(None),
      Some(_) => {
        let Some(report) = replies.try_recv() else {
          active = Some((op, complete));
          return Step::Wait;
        };
        service.finish(&mut op, report)
      }
    };
    let result = match progress {
      Ok(Some(value)) => Ok(value),
      Err(error) => Err(error),
      Ok(None) => {
        active = Some((op, complete));
        let flight = service.flight.as_mut().unwrap();
        flight.pending = block::submit(flight.pending.take().unwrap()).err();
        return if flight.pending.is_some() { Step::Yield } else { Step::Wait };
      }
    };
    complete(Report { op, result });
    Step::Yield
  }
}
