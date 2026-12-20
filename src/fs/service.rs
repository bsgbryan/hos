// SPDX-License-Identifier: MIT OR Apache-2.0

use super::{Error, Info, Kind, MAX_FILE, Path, Space, Volume, native::Native};
use crate::channel::Mpsc;
#[cfg(not(test))]
use crate::{block, memory, runtime::{self, scheduler::Step}};
#[cfg(test)]
use super::tests::{device as block, memory, runtime};
#[cfg(test)]
use crate::scheduler::Step;
use block::{Buffer, Sector, Target};
use core::sync::atomic::{AtomicU32, Ordering::AcqRel};

static LEASES: AtomicU32 = AtomicU32::new(0);
static QUEUE: Mpsc<(Op, fn(Report)), 8> = Mpsc::new();
static REPLY: Mpsc<block::Report, 1> = Mpsc::new();

/// Exclusive file lease and one initialized frame of caller-owned staging space.
/// Drop releases both. Editing this buffer does not write the file.
pub struct File {
  id: u8,
  writable: bool,
  buffer: Buffer,
}

impl File {
  /// Entire staging area. Reads return bytes at the beginning and clear the tail.
  pub fn contents(&mut self) -> &mut [u8] { self.buffer.sectors().as_flattened_mut() }

  /// First sector, for compatibility with small-file callers.
  pub fn bytes(&mut self) -> &mut Sector { &mut self.buffer.sectors()[0] }
}

impl Drop for File {
  fn drop(&mut self) { LEASES.fetch_and(!(1 << self.id), AcqRel); }
}

/// A single mutation against a previously enumerated directory generation.
/// Source slots are mount-local and must never be reused after remounting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
  /// Create a new empty entry without replacing anything.
  Create(Kind),
  /// Remove a file or empty directory.
  Delete,
  /// Move or rename this slot to the destination path.
  Move(u8),
  /// Copy a verified file to a fresh extent, preserving its seal.
  Copy(u8),
  /// Acquire an exclusive writable lease for an edited snapshot.
  Edit,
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
  /// Check generation and execute without intervening service operations.
  Change(u64, Path, Change),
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
  /// Read up to count bytes at offset into the beginning of staging.
  ReadAt(File, usize, usize),
  /// Patch at offset with count staging bytes, filling any gap with zeros.
  WriteAt(File, usize, usize),
  /// Extend the file with count staging bytes.
  Append(File, usize),
  /// Report free runs, generation and redundancy status without device I/O.
  Space,
  /// Verify every live extent against the validated directory snapshot.
  Check,
}

#[cfg(any(feature = "explorer", test))]
impl Op {
  pub(crate) fn mount_sd() -> Self { Self::Mount(Target::Sd) }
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
  /// Allocation statistics.
  Space(Space),
}

/// End-to-end block work for one operation, including any completed prefix on error.
#[derive(Default, Clone, Copy, Debug)]
pub struct IoStats {
  /// Accepted block requests; queue retries do not increase this count.
  pub requests: usize,
  /// Sectors read, including cache hits.
  pub reads: usize,
  /// Sectors written, including directory traffic.
  pub writes: usize,
  /// Cumulative device cache counters at the final block completion, if any.
  pub cache: Option<crate::block::Stats>,
}

/// Foreground completion, including ownership of read/write handles even on failure.
pub struct Report {
  /// Submitted operation.
  pub op: Op,
  /// Storage work attributable to this operation.
  pub io: IoStats,
  /// Terminal status.
  pub result: Result<Value, Error>,
}

/// Submit from any core after runtime startup. Full queue returns the operation
/// unchanged. Accepted operations receive one callback on core zero outside locks.
pub fn submit(op: Op, complete: fn(Report)) -> Result<(), Op> {
  QUEUE.send_and_notify((op, complete), runtime::notify_fs).map_err(|(op, _)| op)
}

fn buffer(count: usize) -> Result<Buffer, Error> {
  Buffer::new(memory::alloc_frame().ok_or(Error::NoFrame)?, count).map_err(|_| Error::Size)
}

fn reply(report: block::Report) {
  // Only one block request can be outstanding; its reply is consumed before the next issue.
  assert!(REPLY.send_and_notify(report, runtime::notify_fs).is_ok());
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
  Mount,
  Read { offset: usize, count: usize },
  Patch { offset: usize, count: usize },
  Copy(u8),
  Check(u8),
  Data,
  Publish,
}

fn limit(target: Target) -> u8 {
  match target { Target::Ram => 16, Target::Sd => 128 }
}

struct Flight<V> {
  stage: Stage,
  next: V,
  pending: Option<block::Request>,
}

impl<V: Volume> Flight<V> {
  fn new(target: Target, stage: Stage, next: V, start: u64, buffer: Buffer) -> Self {
    let op = match stage {
      Stage::Mount | Stage::Read { .. } | Stage::Patch { .. } | Stage::Check(_) | Stage::Copy(_) => block::Op::Read,
      Stage::Data | Stage::Publish => block::Op::Write,
    };
    let request = block::Request { target, op, start, buffer, tag: 0, complete: reply };
    Self { stage, next, pending: Some(request) }
  }

  fn publish(target: Target, mut next: V, mut scratch: Buffer) -> Result<Self, Error> {
    let start = next.advance()?;
    scratch.resize(2).map_err(Error::Device)?;
    next.encode(scratch.sectors().as_flattened_mut());
    Ok(Self::new(target, Stage::Publish, next, start, scratch))
  }

  fn read(target: Target, table: V, id: u8, stage: Stage) -> Result<Self, Error> {
    let (lba, size) = table.extent(id)?;
    Ok(Self::new(target, stage, table, lba.into(), buffer(size.div_ceil(512))?))
  }
}

struct Service<V> {
  mounted: Option<(Target, V)>,
  flight: Option<Flight<V>>,
}

impl<V: Volume> Service<V> {
  // Patch only verified old contents. Never overwrite the caller's input
  // buffer or the current extent, even on a failed second block request.
  fn write(&mut self, file: &mut File, offset: usize, count: usize, mut scratch: Buffer, old: usize)
    -> Result<Option<Value>, Error>
  {
    let (target, mut next) = self.mounted.unwrap();
    // begin checked the range before scheduling any I/O.
    let end = offset + count;
    let size = old.max(end);
    if size == 0 {
      next.replace(file.id, 0, &[])?;
      self.flight = Some(Flight::publish(target, next, scratch)?);
    } else {
      scratch.resize(size.div_ceil(512)).map_err(Error::Device)?;
      let bytes = scratch.sectors().as_flattened_mut();
      bytes[old..].fill(0);
      bytes[offset..end].copy_from_slice(&file.contents()[..count]);
      let lba = next.replace(file.id, size, bytes)?;
      self.flight = Some(Flight::new(target, Stage::Data, next, lba.into(), scratch));
    }
    Ok(None)
  }

  fn begin(&mut self, op: &mut Op) -> Result<Option<Value>, Error> {
    let leases = LEASES.load(core::sync::atomic::Ordering::Acquire);
    if let Op::Format(target) | Op::Mount(target) = *op {
      if self.mounted.is_some() || leases != 0 { return Err(Error::Busy); }
      let mut next = V::empty(limit(target));
      let mut scratch = buffer(4)?;
      let stage = if matches!(op, Op::Format(_)) {
        let (first, second) = scratch.sectors().as_flattened_mut().split_at_mut(1024);
        next.encode(first);
        next.advance()?;
        next.encode(second);
        Stage::Publish
      } else { Stage::Mount };
      self.flight = Some(Flight::new(target, stage, next, 0, scratch));
      return Ok(None);
    }
    let (target, table) = self.mounted.as_ref().ok_or(Error::Unmounted)?;
    if matches!(op, Op::Change(..) | Op::Create(..) | Op::Seal(_) | Op::Remove(_) | Op::Open(_, true) |
      Op::Write(..) | Op::WriteAt(..) | Op::Append(..)) {
      match table.generation() {
        None => return Err(Error::Legacy),
        Some(u64::MAX) => return Err(Error::Generation),
        Some(g) if matches!(op, Op::Change(expected, ..) if *expected != g) => return Err(Error::Changed),
        _ => {}
      }
    }
    let mut next = *table;
    match op {
      Op::Mount(_) | Op::Format(_) => unreachable!(),
      Op::Unmount => {
        if leases != 0 { return Err(Error::Busy); }
        self.mounted = None;
        return Ok(Some(Value::Done));
      }
      Op::Space => return Ok(Some(Value::Space(table.space()))),
      Op::Check => {
        let Some(id) = next.next_file(0) else { return Ok(Some(Value::Done)) };
        self.flight = Some(Flight::read(*target, next, id, Stage::Check(id))?);
        return Ok(None);
      }
      Op::Stat(p) => return Ok(Some(Value::Entry(Some(table.stat(p)?)))),
      Op::List(p, index) => return Ok(Some(Value::Entry(table.list(p, *index)?))),
      Op::Create(p, kind) => next.create(p, *kind)?,
      Op::Seal(p) => next.seal(p, leases)?,
      Op::Remove(p) => next.remove(p, leases)?,
      Op::Change(_, p, Change::Create(kind)) => next.create(p, *kind)?,
      Op::Change(_, p, Change::Delete) => next.remove(p, leases)?,
      Op::Change(_, p, Change::Move(id)) => next.relocate(*id, p, leases)?,
      Op::Change(_, p, Change::Copy(id)) => {
        let source = table.source(*id, leases)?;
        if source.kind == Kind::Directory { return Err(Error::IsDirectory); }
        next.create(p, Kind::File)?;
        if source.size != 0 {
          self.flight = Some(Flight::read(*target, next, *id, Stage::Copy(*id))?);
          return Ok(None);
        }
        if source.kind == Kind::ReadOnly { next.seal(p, leases)?; }
      }
      Op::Open(..) | Op::Change(_, _, Change::Edit) => {
        let (p, writable) = match op {
          Op::Open(path, write) => (path, *write),
          Op::Change(_, path, _) => (path, true),
          _ => unreachable!(),
        };
        let id = table.file(p, writable)?;
        if leases & (1 << id) != 0 { return Err(Error::Busy); }
        let file = File { id, writable, buffer: buffer(MAX_FILE / 512)? };
        LEASES.fetch_or(1 << id, AcqRel);
        return Ok(Some(Value::Opened(file)));
      }
      Op::Read(_) | Op::ReadAt(..) => {
        let (file, offset, count) = match op {
          Op::Read(f) => (f, 0, MAX_FILE),
          Op::ReadAt(f, off, n) => (f, *off, *n),
          _ => unreachable!(),
        };
        if count > MAX_FILE { return Err(Error::Size); }
        if count == 0 || offset >= table.extent(file.id)?.1 {
          file.contents().fill(0);
          return Ok(Some(Value::Bytes(0)));
        }
        self.flight = Some(Flight::read(*target, next, file.id, Stage::Read { offset, count })?);
        return Ok(None);
      }
      Op::Write(..) | Op::WriteAt(..) | Op::Append(..) => {
        let (file, offset, count, patch) = match op {
          Op::Write(f, n) => (f, 0, *n, false),
          Op::WriteAt(f, off, n) => (f, *off, *n, true),
          Op::Append(f, n) => { let size = next.extent(f.id)?.1; (f, size, *n, true) }
          _ => unreachable!(),
        };
        if !file.writable { return Err(Error::Denied); }
        if patch && count == 0 { return Ok(Some(Value::Bytes(0))); }
        if offset.checked_add(count).is_none_or(|n| n > MAX_FILE) { return Err(Error::Size); }
        if patch && table.extent(file.id)?.1 != 0 {
          self.flight = Some(Flight::read(*target, next, file.id, Stage::Patch { offset, count })?);
          return Ok(None);
        }
        return self.write(file, offset, count, buffer(1)?, 0);
      }
    }
    self.flight = Some(Flight::publish(*target, next, buffer(2)?)?);
    Ok(None)
  }

  fn finish(&mut self, op: &mut Op, report: block::Report) -> Result<Option<Value>, Error> {
    let Flight { stage, next, .. } = self.flight.take().unwrap();
    if let Err(error) = report.result {
      if stage == Stage::Publish { self.mounted = None; }
      return Err(Error::Device(error));
    }
    let block::Request { target, mut buffer, .. } = report.request;
    let data = buffer.sectors().as_flattened();
    match stage {
      Stage::Mount => self.mounted = Some((target, V::mount(data, limit(target))?)),
      Stage::Copy(id) => {
        let Op::Change(_, dest, Change::Copy(_)) = op else { unreachable!() };
        next.verify(id, data)?;
        let source = next.source(id, 0)?;
        let mut next = next;
        let lba = next.replace(next.file(dest, true)?, source.size, data)?;
        if source.kind == Kind::ReadOnly { next.seal(dest, 0)?; }
        self.flight = Some(Flight::new(target, Stage::Data, next, lba.into(), buffer));
        return Ok(None);
      }
      Stage::Check(id) => {
        next.verify(id, data)?;
        if let Some(other) = next.next_file(id) {
          drop(buffer);
          self.flight = Some(Flight::read(target, next, other, Stage::Check(other))?);
          return Ok(None);
        }
      }
      Stage::Patch { offset, count } => {
        let (Op::WriteAt(file, ..) | Op::Append(file, _)) = op else { unreachable!() };
        next.verify(file.id, data)?;
        let old = next.extent(file.id)?.1;
        return self.write(file, offset, count, buffer, old);
      }
      Stage::Read { offset, count } => {
        let (Op::Read(file) | Op::ReadAt(file, ..)) = op else { unreachable!() };
        next.verify(file.id, data)?;
        let size = count.min(next.extent(file.id)?.1 - offset);
        file.contents()[..size].copy_from_slice(&data[offset..offset + size]);
        file.contents()[size..].fill(0);
        return Ok(Some(Value::Bytes(size)));
      }
      Stage::Data => {
        self.flight = Some(Flight::publish(target, next, buffer)?);
        return Ok(None);
      }
      Stage::Publish => {
        self.mounted = Some((target, next));
        if let Op::Write(_, n) | Op::WriteAt(_, _, n) | Op::Append(_, n) = op {
          return Ok(Some(Value::Bytes(*n)));
        }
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
  let mut io = IoStats::default();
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
        io.requests += 1;
        io.cache = Some(report.stats);
        match report.request.op {
          block::Op::Read => io.reads += report.done,
          block::Op::Write => io.writes += report.done,
        }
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
    complete(Report { op, result, io: core::mem::take(&mut io) });
    Step::Yield
  }
}
