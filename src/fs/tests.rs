// SPDX-License-Identifier: MIT OR Apache-2.0

use super::{native::Native, *};
use crate::{block::Sector, scheduler::Step};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

fn path(s: &str) -> Path { Path::parse(s).unwrap() }

#[test]
fn path_grammar_and_byte_boundaries() {
  for bad in ["", "a", "//", "/a/", "/a//b", "/.", "/a/..", "/a b", "/á", "/a\0b", "/a\\b",
    "/123456789012345678901"] { assert_eq!(Path::parse(bad), Err(Error::Path)); }
  assert_eq!(path("/").components().count(), 0);
  assert_eq!(path("/a_B-2/.txt").components().count(), 2);
  let max = format!("{}{}", "/12345678901234567890".repeat(4), "/1234567890");
  assert_eq!(max.len(), MAX_PATH);
  assert!(Path::parse(&max).is_ok());
  assert_eq!(Path::parse(&(max + "x")), Err(Error::Path));
}

#[test]
fn namespace_errors_listing_and_slot_reuse() {
  let mut fs = Native::empty();
  let (root, dir, file) = (path("/"), path("/a"), path("/a/f"));
  assert_eq!(fs.remove(&root, 0), Err(Error::Denied));
  assert_eq!(fs.create(&root, Kind::Directory), Err(Error::Exists));
  assert_eq!(fs.create(&file, Kind::File), Err(Error::Missing));
  fs.create(&path("/tmp"), Kind::File).unwrap();
  fs.create(&dir, Kind::Directory).unwrap();
  fs.remove(&path("/tmp"), 0).unwrap();
  fs.create(&file, Kind::File).unwrap();
  assert_eq!(fs.file(&dir, false), Err(Error::IsDirectory));
  assert_eq!(fs.create(&file, Kind::File), Err(Error::Exists));
  assert_eq!(fs.create(&path("/a/f/x"), Kind::File), Err(Error::NotDirectory));
  assert_eq!(fs.list(&file, 0), Err(Error::NotDirectory));
  assert_eq!(fs.stat(&path("/a/f/x")), Err(Error::NotDirectory));
  assert_eq!(fs.remove(&dir, 0), Err(Error::NotEmpty));
  let mut sector = [0; 512];
  fs.encode(&mut sector);
  let mut fs = Native::decode(&sector).unwrap();
  assert_eq!(fs.list(&root, 0).unwrap().unwrap().name(), "a");
  assert_eq!(fs.list(&dir, 0).unwrap(), Some(fs.stat(&file).unwrap()));
  assert_eq!(fs.list(&dir, usize::MAX), Ok(None));
  let id = fs.file(&file, true).unwrap();
  assert_eq!(fs.remove(&file, 1 << id), Err(Error::Busy));
  assert_eq!(fs.seal(&file, 1 << id), Err(Error::Busy));
  fs.seal(&file, 0).unwrap();
  assert_eq!(fs.file(&file, true), Err(Error::Denied));
  assert_eq!(fs.replace(id, &[1], &mut sector), Err(Error::Denied));
  fs.remove(&file, 0).unwrap();
  fs.remove(&dir, 0).unwrap();
  assert_eq!(fs.list(&root, 0), Ok(None));
}

#[test]
fn full_volume_always_retains_a_spare_for_replacement() {
  let mut fs = Native::empty();
  let mut data = [0; 512];
  for i in 1..=14 {
    fs.create(&path(&format!("/{i}")), Kind::File).unwrap();
    assert_eq!(fs.replace(i, &[i; 512], &mut data), Ok(i));
  }
  assert_eq!(fs.create(&path("/extra"), Kind::File), Err(Error::Full));
  assert_eq!(fs.replace(1, &[0; 513], &mut data), Err(Error::Size));
  for i in 0..10_000 {
    let id = (i % 14 + 1) as u8;
    let old = fs.extent(id).unwrap();
    let new = fs.replace(id, &[i as u8; 511], &mut data).unwrap();
    assert_ne!(new, old);
    assert_eq!(data[511], 0);
    let mut sector = [0; 512];
    fs.encode(&mut sector);
    fs = Native::decode(&sector).unwrap();
    assert_eq!(fs.verify(id, &data), Ok(511));
    data[1] ^= 1;
    assert_eq!(fs.verify(id, &data), Err(Error::Corrupt));
  }
  assert_eq!(fs.replace(14, &[], &mut data), Ok(0));
  assert_eq!(fs.verify(14, &data), Ok(0));
  fs.remove(&path("/1"), 0).unwrap();
  fs.create(&path("/extra"), Kind::File).unwrap();
}

#[test]
fn rejects_metadata_bit_flips_and_structural_errors_even_with_valid_checksum() {
  let mut fs = Native::empty();
  fs.create(&path("/a"), Kind::Directory).unwrap();
  fs.create(&path("/a/b"), Kind::Directory).unwrap();
  fs.create(&path("/x"), Kind::File).unwrap();
  fs.create(&path("/y"), Kind::File).unwrap();
  let mut raw = [0; 512];
  fs.replace(3, &[1], &mut raw).unwrap();
  fs.replace(4, &[2], &mut raw).unwrap();
  fs.encode(&mut raw);
  for bit in 0..4096 {
    let mut bad = raw;
    bad[bit / 8] ^= 1 << (bit % 8);
    assert!(matches!(Native::decode(&bad), Err(Error::Corrupt)));
  }
  for (offset, value) in [(12, 1), (64, 9), (65, 2), (65, 255), (65, 5), (65, 3), (67, 1),
    (76, b'.'), (76, 0xff), (78, 1), (130, 16), (130, 0), (133, 2), (162, 1), (172, b'x')] {
    let mut bad = raw;
    bad[offset] = value;
    let sum = bad[12..].iter().fold(0x811c9dc5u32, |s, &b| (s ^ u32::from(b)).wrapping_mul(0x01000193));
    bad[8..12].copy_from_slice(&sum.to_le_bytes());
    assert!(matches!(Native::decode(&bad), Err(Error::Corrupt)), "offset {offset}");
  }
}

// The host drives the production dispatcher one turn at a time, controlling
// allocation, block acceptance and completion independently.
pub(super) mod runtime { pub fn notify_fs() {} }
pub(super) mod memory {
  use super::*;
  pub static EMPTY: AtomicBool = AtomicBool::new(false);
  pub fn alloc_frame() -> Option<()> { (!EMPTY.load(Relaxed)).then_some(()) }
}

pub(super) mod device {
  pub use crate::block::{Op, Sector, Error};
  use std::sync::Mutex;
  pub struct Buffer(Box<[Sector; 1]>);
  impl Buffer {
    pub fn new(_: (), count: usize) -> Result<Self, ()> {
      assert_eq!(count, 1);
      Ok(Self(Box::new([[0; 512]])))
    }
    pub fn sectors(&mut self) -> &mut [Sector] { self.0.as_mut() }
  }
  #[derive(Clone, Copy)]
  pub struct Target;
  pub struct Request {
    pub target: Target, pub buffer: Buffer, pub op: Op, pub tag: usize, pub start: u64,
    pub complete: fn(Report),
  }
  pub struct Report { pub request: Request, pub result: Result<(), Error> }
  pub static SLOT: Mutex<Option<Request>> = Mutex::new(None);
  pub static FULL: super::AtomicBool = super::AtomicBool::new(false);
  pub fn submit(request: Request) -> Result<(), Request> {
    let mut slot = SLOT.lock().unwrap();
    if slot.is_some() || FULL.load(super::Relaxed) { return Err(request); }
    *slot = Some(request);
    Ok(())
  }
}

#[test]
fn dispatcher_performance_backpressure_permissions_and_failure_recovery() {
  use device::{SLOT, Target};
  static RESULT: std::sync::Mutex<Option<Report>> = std::sync::Mutex::new(None);
  fn record(report: Report) { assert!(RESULT.lock().unwrap().replace(report).is_none()); }
  fn issue(op: Op) { assert!(submit(op, record).is_ok()); }
  let mut task = task();
  let mut disk: [Sector; 16] = [[0; 512]; 16];
  let p = path("/data");
  assert!(matches!(task(), Step::Wait));
  for _ in 0..8 { issue(Op::Stat(p)); }
  assert!(matches!(submit(Op::Stat(p), record), Err(Op::Stat(_))));
  for _ in 0..8 {
    assert!(matches!(task(), Step::Yield));
    assert!(matches!(RESULT.lock().unwrap().take().unwrap().result, Err(Error::Unmounted)));
  }
  memory::EMPTY.store(true, Relaxed);
  issue(Op::Mount(Target));
  task();
  assert!(matches!(RESULT.lock().unwrap().take().unwrap().result, Err(Error::NoFrame)));
  memory::EMPTY.store(false, Relaxed);
  device::FULL.store(true, Relaxed);
  issue(Op::Mount(Target));
  for _ in 0..16 {
    assert!(matches!(task(), Step::Yield));
    assert!(SLOT.lock().unwrap().is_none());
    assert!(RESULT.lock().unwrap().is_none());
  }
  device::FULL.store(false, Relaxed);
  assert!(matches!(task(), Step::Wait));
  let request = SLOT.lock().unwrap().take().unwrap();
  (request.complete)(device::Report { request, result: Err(block::Error::NoMedia) });
  assert!(matches!(task(), Step::Yield));
  assert!(matches!(RESULT.lock().unwrap().take().unwrap().result, Err(Error::Device(block::Error::NoMedia))));
  let mut run = |op, expected: usize, failure: usize| {
    issue(op);
    let mut calls = 0;
    for _ in 0..4 {
      task();
      if let Some(report) = RESULT.lock().unwrap().take() {
        assert_eq!(calls, expected);
        return report;
      }
      calls += 1;
      assert!(matches!(task(), Step::Wait));
      let mut req = SLOT.lock().unwrap().take().unwrap();
      assert_eq!(req.tag, 0);
      let result = if failure == calls { Err(block::Error::Timeout) } else {
        let sector = &mut disk[req.start as usize];
        match req.op {
          block::Op::Read => req.buffer.sectors()[0] = *sector,
          block::Op::Write => *sector = req.buffer.sectors()[0],
        }
        Ok(())
      };
      (req.complete)(device::Report { request: req, result });
    }
    panic!("exceeded four-turn budget")
  };
  assert!(matches!(run(Op::Mount(Target), 1, 0).result, Err(Error::Corrupt)));
  run(Op::Format(Target), 1, 0).result.unwrap();
  assert!(matches!(run(Op::Format(Target), 0, 0).result, Err(Error::Busy)));
  run(Op::Create(p, Kind::File), 1, 0).result.unwrap();
  let Value::Opened(f) = run(Op::Open(p, true), 0, 0).result.unwrap() else { panic!() };
  assert!(matches!(run(Op::Unmount, 0, 0).result, Err(Error::Busy)));
  assert!(matches!(run(Op::Open(p, false), 0, 0).result, Err(Error::Busy)));
  let too_big = run(Op::Write(f, 513), 0, 0);
  assert!(matches!(too_big.result, Err(Error::Size)));
  let Op::Write(mut f, _) = too_big.op else { panic!() };
  f.bytes()[0] = 19;
  let r = run(Op::Write(f, 1), 2, 0);
  assert!(matches!(r.result, Ok(Value::Bytes(1))));
  let Op::Write(mut f, _) = r.op else { panic!() };
  f.bytes()[0] = 23;
  let r = run(Op::Write(f, 1), 1, 1);
  assert!(matches!(r.result, Err(Error::Device(block::Error::Timeout))));
  let Op::Write(f, _) = r.op else { panic!() };
  let r = run(Op::Read(f), 1, 0);
  let Op::Read(mut f) = r.op else { panic!() };
  assert_eq!(f.bytes()[0], 19);
  let r = run(Op::Write(f, 0), 1, 1);
  assert!(matches!(r.result, Err(Error::Device(_))));
  assert!(matches!(run(Op::Stat(p), 0, 0).result, Err(Error::Unmounted)));
  assert!(matches!(run(Op::Mount(Target), 0, 0).result, Err(Error::Busy)));
  drop(r);
  run(Op::Mount(Target), 1, 0).result.unwrap();
  let Value::Opened(f) = run(Op::Open(p, false), 0, 0).result.unwrap() else { panic!() };
  assert!(matches!(run(Op::Write(f, 1), 0, 0).result, Err(Error::Denied)));
  let Value::Opened(mut f) = run(Op::Open(p, true), 0, 0).result.unwrap() else { panic!() };
  f.bytes().fill(0xab);
  let r = run(Op::Write(f, 0), 1, 0);
  assert!(matches!(r.result, Ok(Value::Bytes(0))));
  let Op::Write(f, _) = r.op else { panic!() };
  let r = run(Op::Read(f), 0, 0);
  assert!(matches!(r.result, Ok(Value::Bytes(0))));
  let Op::Read(mut f) = r.op else { panic!() };
  assert_eq!(f.bytes(), &[0; 512]);
  drop(f);
  run(Op::Seal(p), 1, 0).result.unwrap();
  assert!(matches!(run(Op::List(path("/"), 0), 0, 0).result, Ok(Value::Entry(Some(_)))));
  run(Op::Remove(p), 1, 0).result.unwrap();
  run(Op::Unmount, 0, 0).result.unwrap();
  assert!(size_of::<Native>() <= 768);
  assert!(size_of::<Op>() <= 128);
}
