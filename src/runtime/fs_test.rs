// SPDX-License-Identifier: MIT OR Apache-2.0

//! Require the disposable fixture marker before destructive tests.

use crate::{
  block::{self, Buffer, Target}, exception::asynchronous::Local, fs::{self, Error, Kind, Op, Path, Report, Value},
  interrupt::LocalIrq, memory::{alloc_frame, frame_stats}, smp,
};
use core::sync::atomic::{AtomicUsize, Ordering::Relaxed};

static FREE: AtomicUsize = AtomicUsize::new(0);
static MODE: AtomicUsize = AtomicUsize::new(0);
static SEEN: AtomicUsize = AtomicUsize::new(0);
static CUT: AtomicUsize = AtomicUsize::new(0);
const COUNT: usize = 128;

fn dir() -> Path { Path::parse("/saves").unwrap() }
fn path() -> Path { Path::parse("/saves/game.bin").unwrap() }
fn issue(op: Op) { assert!(fs::submit(op, advance).is_ok()); }

pub(crate) fn cut_power() -> bool {
  if CUT.load(Relaxed) == 0 || CUT.fetch_sub(1, Relaxed) != 1 { return false; }
  crate::info!("HOSFS: cut {}", MODE.load(Relaxed));
  true
}

pub(super) fn start() {
  FREE.store(frame_stats().free, Relaxed);
  for _ in 0..8 {
    assert!(fs::submit(Op::Stat(path()), |r| {
      assert!(matches!(r.result, Err(Error::Unmounted)));
      SEEN.fetch_add(1, Relaxed);
    }).is_ok());
  }
  assert!(matches!(fs::submit(Op::Stat(path()), advance), Err(Op::Stat(_))));
  let buffer = Buffer::new(alloc_frame().unwrap(), 1).ok().unwrap();
  assert!(block::submit(block::Request {
    tag: 0, target: Target::Sd, op: block::Op::Read, start: 128, buffer, complete: fixture,
  }).is_ok());
}

fn fixture(mut report: block::Report) {
  report.result.unwrap();
  let data = &report.request.buffer.sectors()[0];
  let mut marker = [0xa5; 512];
  let label = b"HOSFS v2 disposable QEMU test image";
  marker[..label.len()].copy_from_slice(label);
  let mode = data[511];
  assert!(matches!(mode, 0..=8 | 11..=16));
  marker[511] = mode;
  assert_eq!(*data, marker);
  MODE.store(mode.into(), Relaxed);
  issue(if mode == 0 || mode > 10 { Op::Format(Target::Sd) } else { Op::Mount(Target::Sd) });
}

fn advance(report: Report) {
  assert_eq!(smp::current_core(), 0);
  assert!(!Local.masked());
  let mode = MODE.load(Relaxed);
  match report.op {
    Op::Format(_) => {
      report.result.unwrap();
      assert_eq!(SEEN.swap(0, Relaxed), 8);
      issue(Op::Create(dir(), Kind::Directory));
    }
    Op::Create(_, Kind::Directory) => {
      report.result.unwrap();
      // Put the file record in the second sector: a torn publication
      // cannot accidentally commit by updating the first sector alone.
      let n = SEEN.fetch_add(1, Relaxed);
      if n < 14 {
        let name = [b'/', b'a' + n as u8];
        issue(Op::Create(Path::parse(core::str::from_utf8(&name).unwrap()).unwrap(), Kind::Directory));
      } else { issue(Op::Create(path(), Kind::File)); }
    }
    Op::Create(_, _) => { report.result.unwrap(); issue(Op::Open(path(), true)); }
    Op::Open(_, true) if mode == 8 => {
      assert!(matches!(report.result, Err(Error::Legacy)));
      issue(Op::Open(path(), false));
    }
    Op::Open(_, writable) => {
      let Value::Opened(mut file) = report.result.unwrap() else { panic!() };
      if writable {
        for (i, b) in file.contents()[..1025].iter_mut().enumerate() { *b = i as u8; }
        issue(Op::Write(file, 1025));
      } else { issue(Op::Read(file)); }
    }
    Op::Write(mut file, _) => {
      assert!(matches!(report.result, Ok(Value::Bytes(1025))));
      file.bytes()[..3].copy_from_slice(b"HOS");
      issue(Op::WriteAt(file, 511, 3));
    }
    Op::WriteAt(mut file, ..) => {
      assert!(matches!(report.result, Ok(Value::Bytes(3))));
      file.bytes().fill(0x37);
      CUT.store(mode.saturating_sub(10), Relaxed);
      issue(Op::Append(file, 512));
    }
    Op::Append(file, _) => {
      assert_eq!((report.io.requests, report.io.reads, report.io.writes), (3, 3, 6));
      assert!(matches!(report.result, Ok(Value::Bytes(512))));
      drop(file);
      issue(Op::Seal(path()));
    }
    Op::Seal(_) => { report.result.unwrap(); issue(Op::Unmount); }
    Op::Mount(_) if mode == 2 => {
      assert!(matches!(report.result, Err(Error::Corrupt)));
      finish();
    }
    Op::Mount(_) => {
      report.result.unwrap();
      assert_eq!(SEEN.swap(0, Relaxed), 8);
      issue(Op::Space);
    }
    Op::Space => {
      let Value::Space(space) = report.result.unwrap() else { panic!() };
      let generation = match mode { 4 | 7 => Some(20), 5 | 6 => Some(19), 8 => None, _ => Some(21) };
      assert_eq!(space.generation, generation);
      assert_eq!(space.degraded, matches!(mode, 4 | 6));
      issue(Op::Check);
    }
    Op::Check => {
      if mode == 3 { assert!(matches!(report.result, Err(Error::Corrupt))); }
      else { report.result.unwrap(); }
      if mode == 1 {
        for core in 1..=3 { smp::submit(core, lookup, 0).unwrap(); }
      } else { issue(Op::List(dir(), 0)); }
    }
    Op::List(_, _) => {
      let Value::Entry(Some(entry)) = report.result.unwrap() else { panic!() };
      assert_eq!(entry.name(), "game.bin");
      issue(Op::Open(path(), mode == 8));
    }
    Op::Read(mut file) => {
      if mode == 3 {
        assert!(matches!(report.result, Err(Error::Corrupt)));
        assert!(file.contents().iter().all(|&b| b == 0));
      } else if mode == 8 {
        assert!(matches!(report.result, Ok(Value::Bytes(512))));
        assert_eq!(file.bytes(), &core::array::from_fn(|i| i as u8));
      } else {
        let size = if matches!(mode, 5 | 6) { 1025 } else { 1537 };
        assert!(matches!(report.result, Ok(Value::Bytes(n)) if n == size));
        for (i, &b) in file.contents().iter().enumerate() {
          let expected = match i {
            511..=513 => b"HOS"[i - 511], 0..=1024 => i as u8,
            _ if i < size => 0x37, _ => 0,
          };
          assert_eq!(b, expected);
        }
        issue(Op::ReadAt(file, 511, 3));
        return;
      }
      drop(file);
      issue(Op::Unmount);
    }
    Op::ReadAt(mut file, ..) => {
      assert_eq!(report.io.requests, 1);
      assert!(report.io.cache.unwrap().hits >= report.io.reads);
      assert!(matches!(report.result, Ok(Value::Bytes(3))));
      assert_eq!(&file.bytes()[..4], b"HOS\0");
      drop(file);
      issue(Op::Unmount);
    }
    Op::Unmount => { report.result.unwrap(); finish(); }
    _ => unreachable!(),
  }
}

fn lookup(_: usize, n: usize) -> Option<usize> {
  if fs::submit(Op::Stat(path()), found).is_err() { return Some(n); }
  (n + 1 < COUNT).then_some(n + 1)
}

fn found(report: Report) {
  assert_eq!(smp::current_core(), 0);
  assert_eq!(report.io.requests, 0);
  let Value::Entry(Some(info)) = report.result.unwrap() else { panic!() };
  assert_eq!((info.kind, info.size), (Kind::ReadOnly, 1537));
  if SEEN.fetch_add(1, Relaxed) + 1 == COUNT * 3 { issue(Op::List(dir(), 0)); }
}

fn finish() {
  assert_eq!(frame_stats().free, FREE.load(Relaxed));
  crate::info!("HOSFS: scenario {} verified", MODE.load(Relaxed));
}
