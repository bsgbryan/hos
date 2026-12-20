// SPDX-License-Identifier: MIT OR Apache-2.0

//! Only the disposable test fixture's explicit creation marker permits format.

use crate::{
  block::{self, Buffer, Target}, exception::asynchronous::Local, fs::{self, Error, Kind, Op, Path, Report, Value},
  interrupt::LocalIrq, memory::{alloc_frame, frame_stats}, smp,
};
use core::sync::atomic::{AtomicUsize, Ordering::Relaxed};

static FREE: AtomicUsize = AtomicUsize::new(0);
static MODE: AtomicUsize = AtomicUsize::new(0);
static SEEN: AtomicUsize = AtomicUsize::new(0);
const COUNT: usize = 128;

fn dir() -> Path { Path::parse("/saves").unwrap() }
fn path() -> Path { Path::parse("/saves/game.bin").unwrap() }
fn issue(op: Op) { assert!(fs::submit(op, advance).is_ok()); }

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
    tag: 0, target: Target::Sd, op: block::Op::Read, start: 16, buffer, complete: fixture,
  }).is_ok());
}

fn fixture(mut report: block::Report) {
  report.result.unwrap();
  let data = &report.request.buffer.sectors()[0];
  let mut marker = [0xa5; 512];
  let label = b"HOSFS disposable QEMU test image";
  marker[..label.len()].copy_from_slice(label);
  let mode = data[511];
  assert!(mode <= 3);
  marker[511] = mode;
  assert_eq!(*data, marker);
  MODE.store(mode.into(), Relaxed);
  issue(if mode == 0 { Op::Format(Target::Sd) } else { Op::Mount(Target::Sd) });
}

fn advance(report: Report) {
  assert_eq!(smp::current_core(), 0);
  assert!(!Local.masked());
  let mode = MODE.load(Relaxed);
  match report.op {
    Op::Format(_) => {
      report.result.unwrap();
      assert_eq!(SEEN.load(Relaxed), 8);
      issue(Op::Create(dir(), Kind::Directory));
    }
    Op::Create(_, kind) => {
      report.result.unwrap();
      if kind == Kind::Directory { issue(Op::Create(path(), Kind::File)); }
      else { issue(Op::Open(path(), true)); }
    }
    Op::Open(_, writable) => {
      let Value::Opened(mut file) = report.result.unwrap() else { panic!() };
      if writable {
        *file.bytes() = core::array::from_fn(|i| i as u8);
        issue(Op::Write(file, 512));
      } else { issue(Op::Read(file)); }
    }
    Op::Write(file, _) => {
      assert!(matches!(report.result, Ok(Value::Bytes(512))));
      drop(file);
      issue(Op::Seal(path()));
    }
    Op::Seal(_) => {
      report.result.unwrap();
      issue(Op::Unmount);
    }
    Op::Mount(_) if mode == 2 => {
      assert!(matches!(report.result, Err(Error::Corrupt)));
      finish();
    }
    Op::Mount(_) => {
      report.result.unwrap();
      assert_eq!(SEEN.swap(0, Relaxed), 8);
      for core in 1..=3 { smp::submit(core, lookup, 0).unwrap(); }
    }
    Op::List(_, _) => {
      let Value::Entry(Some(entry)) = report.result.unwrap() else { panic!() };
      assert_eq!(entry.name(), "game.bin");
      issue(Op::Open(path(), false));
    }
    Op::Read(mut file) => {
      if mode == 3 {
        assert!(matches!(report.result, Err(Error::Corrupt)));
        assert_eq!(file.bytes(), &[0; 512]);
      } else {
        assert!(matches!(report.result, Ok(Value::Bytes(512))));
        assert_eq!(file.bytes(), &core::array::from_fn(|i| i as u8));
      }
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
  let Value::Entry(Some(info)) = report.result.unwrap() else { panic!() };
  assert_eq!((info.kind, info.size), (Kind::ReadOnly, 512));
  if SEEN.fetch_add(1, Relaxed) + 1 == COUNT * 3 { issue(Op::List(dir(), 0)); }
}

fn finish() {
  assert_eq!(frame_stats().free, FREE.load(Relaxed));
  crate::info!("HOSFS: scenario {} verified", MODE.load(Relaxed));
}
