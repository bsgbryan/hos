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
fn explorer_path_round_trips_preserve_case_and_canonical_padding() {
  assert_eq!(Path::ROOT, path("/"));
  assert_eq!(Path::ROOT.parent(), Path::ROOT);
  let mut p = Path::ROOT;
  for name in ["01234567890123456789"; 4].into_iter().chain(["Case_A.bin"]) {
    let child = p.child(name).unwrap();
    assert_eq!(child.parent(), p);
    assert_eq!(path(child.as_str()), child);
    p = child;
  }
  assert_eq!(p.as_str().len(), 95);
  assert_eq!(p.child("x"), Err(Error::Path));
  assert_ne!(p.parent().child("case_A.bin"), Ok(p));
  for name in ["", ".", "..", "a/b", "/", "\0", "é", "a b", "012345678901234567890"] {
    assert_eq!(Path::ROOT.child(name), Err(Error::Path));
  }
}

#[test]
fn namespace_errors_listing_and_slot_reuse() {
  let mut fs = Native::empty(128);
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
  let mut sector = [0; 2048];
  fs.encode(&mut sector[..1024]);
  let mut fs = Native::mount(&sector, 128).unwrap();
  assert_eq!(fs.list(&root, 0).unwrap().unwrap().name(), "a");
  assert_eq!(fs.list(&dir, 0).unwrap(), Some(fs.stat(&file).unwrap()));
  assert_eq!(fs.list(&dir, usize::MAX), Ok(None));
  let id = fs.file(&file, true).unwrap();
  assert_eq!(fs.remove(&file, 1 << id), Err(Error::Busy));
  assert_eq!(fs.seal(&file, 1 << id), Err(Error::Busy));
  fs.seal(&file, 0).unwrap();
  assert_eq!(fs.file(&file, true), Err(Error::Denied));
  assert_eq!(fs.replace(id, 1, &sector[..512]), Err(Error::Denied));
  fs.remove(&file, 0).unwrap();
  fs.remove(&dir, 0).unwrap();
  assert_eq!(fs.list(&root, 0), Ok(None));
}

#[test]
fn relocation_preserves_slot_and_descendants_and_rejects_invalid_trees() {
  let mut table = Native::empty(128);
  for dir in ["/a", "/a/b", "/d"] { table.create(&path(dir), Kind::Directory).unwrap(); }
  table.create(&path("/a/b/f"), Kind::File).unwrap();
  assert_eq!(table.list(&Path::ROOT, 1).unwrap().unwrap().slot, 3);
  assert_eq!(table.relocate(0, &path("/z"), 0), Err(Error::Denied));
  assert_eq!(table.relocate(1, &path("/d"), 0), Err(Error::Exists));
  assert_eq!(table.relocate(1, &path("/a/b/loop"), 0), Err(Error::Path));
  assert_eq!(table.relocate(1, &path("/x"), 1 << 4), Err(Error::Busy));
  assert_eq!(table.relocate(1, &path("/a/b/f/x"), 0), Err(Error::NotDirectory));
  assert_eq!(table.relocate(255, &path("/x"), 0), Err(Error::Corrupt));
  let mut deep = Path::ROOT;
  for _ in 0..4 {
    deep = deep.child("01234567890123456789").unwrap();
    table.create(&deep, Kind::Directory).unwrap();
  }
  assert_eq!(table.relocate(1, &deep.child("12345678").unwrap(), 0), Err(Error::Path));
  assert_eq!(table.stat(&path("/a/b/f")).unwrap().slot, 4);
  let before = table.space();
  let start = std::time::Instant::now();
  for i in 0..10_000 {
    let parent = if i % 2 == 0 { "/d/A" } else { "/a" };
    table.relocate(1, &path(parent), 0).unwrap();
    assert_eq!(table.stat(&path(&format!("{parent}/b/f"))).unwrap().slot, 4);
  }
  assert_eq!(table.space(), before);
  assert!(start.elapsed().as_secs() < 3);
}

#[test]
fn full_directory_stress_and_reclamation() {
  let mut fs = Native::empty(128);
  let mut data = [0; 1536];
  for i in 1..=30 {
    fs.create(&path(&format!("/{i}")), Kind::File).unwrap();
    assert_eq!(fs.replace(i, 1536, &data), Ok(4 + (i - 1) * 3));
  }
  assert_eq!(fs.list(&path("/"), 29).unwrap().unwrap().name(), "30");
  assert_eq!(fs.create(&path("/extra"), Kind::File), Err(Error::Full));
  assert_eq!(fs.replace(1, MAX_FILE + 1, &data), Err(Error::Size));
  assert_eq!(fs.space().free, 34);
  for i in 0..10_000 {
    let id = (i % 30 + 1) as u8;
    let (old, _) = fs.extent(id).unwrap();
    data.fill(i as u8);
    let new = fs.replace(id, data.len(), &data).unwrap();
    assert!(new.abs_diff(old) >= 3);
    assert!((1..=122).contains(&fs.space().allocation_probes));
    let mut sector = [0; 2048];
    fs.encode(&mut sector[..1024]);
    fs = Native::mount(&sector, 128).unwrap();
    assert_eq!(fs.verify(id, &data), Ok(()));
    assert_eq!(fs.space().free, 34);
    data[1024] ^= 1;
    assert_eq!(fs.verify(id, &data), Err(Error::Corrupt));
  }
  assert_eq!(fs.replace(30, 0, &[]), Ok(0));
  fs.remove(&path("/1"), 0).unwrap();
  assert_eq!(fs.space().free, 40);
  fs.create(&path("/extra"), Kind::File).unwrap();
}

#[test]
fn allocation_distinguishes_exhaustion_from_fragmentation() {
  let mut fs = Native::empty(16);
  for id in 1..=6 {
    fs.create(&path(&format!("/{id}")), Kind::File).unwrap();
    assert_eq!(fs.replace(id, 1024, &[0; 1024]), Ok(2 + id * 2));
  }
  assert_eq!(fs.replace(1, 1, &[0; 512]), Err(Error::Full));
  for id in [2, 4, 6] { fs.remove(&path(&format!("/{id}")), 0).unwrap(); }
  let space = fs.space();
  assert_eq!((space.free, space.largest, space.runs), (6, 2, 3));
  assert_eq!(fs.replace(1, 1536, &[0; 1536]), Err(Error::Fragmented));
  assert_eq!(fs.space(), space);
  fs.remove(&path("/3"), 0).unwrap();
  assert_eq!(fs.replace(1, 1536, &[0; 1536]), Ok(6));
  assert_eq!(fs.space().allocation_probes, 3);
}

fn resign(bank: &mut [u8]) {
  let sum = bank[12..].iter().fold(0x811c9dc5u32, |s, &b| (s ^ u32::from(b)).wrapping_mul(0x01000193));
  bank[8..12].copy_from_slice(&sum.to_le_bytes());
}

#[test]
fn interrupted_directory_publication_selects_only_complete_generations() {
  let mut fs = Native::empty(128);
  let mut banks = [0; 2048];
  fs.encode(&mut banks[..1024]);
  for i in 0..30 { fs.create(&path(&format!("/{i}")), Kind::File).unwrap(); }
  assert_eq!(fs.advance(), Ok(2));
  fs.encode(&mut banks[1024..]);
  for cut in 0..=1024 {
    let mut torn = banks;
    torn[1024 + cut..].fill(0);
    let selected = Native::mount(&torn, 128).unwrap();
    let complete = torn == banks;
    assert_eq!(selected.space().generation, Some(u64::from(complete)));
    assert_eq!(selected.space().degraded, !complete);
    assert_eq!(selected.list(&path("/"), 29).unwrap().is_some(), complete);
  }
  banks[1040..1048].copy_from_slice(&u64::MAX.to_le_bytes());
  resign(&mut banks[1024..]);
  assert_eq!(Native::mount(&banks, 128).unwrap().advance(), Err(Error::Generation));
  assert!(Native::mount(&banks, 16).is_err());
  banks[5] = 1;
  let fallback = Native::mount(&banks, 128).unwrap();
  assert_eq!(fallback.space().generation, Some(u64::MAX));
  assert!(fallback.space().degraded);
}

#[test]
fn rejects_metadata_bit_flips_and_structural_errors_even_with_valid_checksum() {
  let mut fs = Native::empty(128);
  fs.create(&path("/a"), Kind::Directory).unwrap();
  fs.create(&path("/a/b"), Kind::Directory).unwrap();
  fs.create(&path("/x"), Kind::File).unwrap();
  fs.create(&path("/y"), Kind::File).unwrap();
  let mut raw = [0; 2048];
  fs.replace(3, 1024, &[1; 1024]).unwrap();
  fs.replace(4, 1, &[2; 512]).unwrap();
  fs.encode(&mut raw[..1024]);
  for bit in 0..8192 {
    let mut bad = raw;
    bad[bit / 8] ^= 1 << (bit % 8);
    assert!(matches!(Native::mount(&bad, 128), Err(Error::Corrupt)));
  }
  for (offset, value) in [(12, 1), (24, 0), (25, 1), (64, 9), (65, 2), (65, 255), (65, 5), (65, 3), (67, 1),
    (76, b'.'), (76, 0xff), (78, 1), (130, 127), (130, 0), (133, 33), (162, 5), (172, b'x')] {
    let mut bad = raw;
    bad[offset] = value;
    resign(&mut bad[..1024]);
    assert!(matches!(Native::mount(&bad, 128), Err(Error::Corrupt)), "offset {offset}");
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
  pub struct Buffer(Vec<Sector>);
  impl Buffer {
    pub fn new(_: (), count: usize) -> Result<Self, ()> {
      Ok(Self(vec![[0; 512]; count]))
    }
    pub fn resize(&mut self, count: usize) -> Result<(), Error> {
      assert!((1..=128).contains(&count));
      self.0.resize(count, [0; 512]);
      Ok(())
    }
    pub fn sectors(&mut self) -> &mut [Sector] { self.0.as_mut() }
  }
  #[derive(Clone, Copy)]
  pub enum Target { Ram, Sd }
  pub struct Request {
    pub target: Target, pub buffer: Buffer, pub op: Op, pub tag: usize, pub start: u64,
    pub complete: fn(Report),
  }
  pub struct Report {
    pub request: Request, pub result: Result<(), Error>, pub done: usize, pub stats: crate::block::Stats,
  }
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
  use device::{SLOT, Target::{Ram, Sd}};
  static RESULT: std::sync::Mutex<Option<Report>> = std::sync::Mutex::new(None);
  fn record(report: Report) { assert!(RESULT.lock().unwrap().replace(report).is_none()); }
  fn issue(op: Op) { assert!(submit(op, record).is_ok()); }
  let mut task = task();
  let mut disk: [Sector; 128] = [[0; 512]; 128];
  let p = path("/data");
  assert!(matches!(task(), Step::Wait));
  for _ in 0..8 { issue(Op::Stat(p)); }
  assert!(matches!(submit(Op::Stat(p), record), Err(Op::Stat(_))));
  for _ in 0..8 {
    assert!(matches!(task(), Step::Yield));
    assert!(matches!(RESULT.lock().unwrap().take().unwrap().result, Err(Error::Unmounted)));
  }
  memory::EMPTY.store(true, Relaxed);
  issue(Op::Mount(Sd));
  task();
  assert!(matches!(RESULT.lock().unwrap().take().unwrap().result, Err(Error::NoFrame)));
  memory::EMPTY.store(false, Relaxed);
  device::FULL.store(true, Relaxed);
  issue(Op::Mount(Sd));
  for _ in 0..16 {
    assert!(matches!(task(), Step::Yield));
    assert!(SLOT.lock().unwrap().is_none());
    assert!(RESULT.lock().unwrap().is_none());
  }
  device::FULL.store(false, Relaxed);
  assert!(matches!(task(), Step::Wait));
  let request = SLOT.lock().unwrap().take().unwrap();
  (request.complete)(device::Report {
    request, result: Err(block::Error::NoMedia), done: 0, stats: block::Stats::default(),
  });
  assert!(matches!(task(), Step::Yield));
  assert!(matches!(RESULT.lock().unwrap().take().unwrap().result, Err(Error::Device(block::Error::NoMedia))));
  let mut run = |op, expected: usize, failure: usize| {
    issue(op);
    let mut calls = 0;
    for _ in 0..4 {
      task();
      if let Some(report) = RESULT.lock().unwrap().take() {
        assert_eq!(calls, expected);
        assert_eq!(report.io.requests, expected);
        assert_eq!(report.io.cache.is_some(), expected != 0);
        return report;
      }
      calls += 1;
      assert!(matches!(task(), Step::Wait));
      let mut req = SLOT.lock().unwrap().take().unwrap();
      assert_eq!(req.tag, 0);
      let result = if failure == calls { Err(block::Error::Timeout) } else {
        let start = req.start as usize;
        let extent = &mut disk[start..start + req.buffer.sectors().len()];
        match req.op {
          block::Op::Read => req.buffer.sectors().copy_from_slice(extent),
          block::Op::Write => extent.copy_from_slice(req.buffer.sectors()),
        }
        Ok(())
      };
      let done = if result.is_ok() { req.buffer.sectors().len() } else { 0 };
      (req.complete)(device::Report { request: req, result, done, stats: block::Stats::default() });
    }
    panic!("exceeded four-turn budget")
  };
  assert!(matches!(run(Op::Mount(Sd), 1, 0).result, Err(Error::Corrupt)));
  run(Op::Format(Sd), 1, 0).result.unwrap();
  assert!(matches!(run(Op::Format(Sd), 0, 0).result, Err(Error::Busy)));
  run(Op::Create(p, Kind::File), 1, 0).result.unwrap();
  let Value::Opened(f) = run(Op::Open(p, true), 0, 0).result.unwrap() else { panic!() };
  assert!(matches!(run(Op::Unmount, 0, 0).result, Err(Error::Busy)));
  assert!(matches!(run(Op::Open(p, false), 0, 0).result, Err(Error::Busy)));
  let too_big = run(Op::Write(f, MAX_FILE + 1), 0, 0);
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
  assert!(matches!(run(Op::Mount(Sd), 0, 0).result, Err(Error::Busy)));
  drop(r);
  run(Op::Mount(Sd), 1, 0).result.unwrap();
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
  let Value::Opened(mut f) = run(Op::Open(p, true), 0, 0).result.unwrap() else { panic!() };
  f.contents()[..3].copy_from_slice(b"abc");
  let r = run(Op::WriteAt(f, 511, 3), 2, 0);
  assert!(matches!(r.result, Ok(Value::Bytes(3))));
  let Op::WriteAt(mut f, ..) = r.op else { panic!() };
  f.bytes()[0] = b'd';
  let r = run(Op::Append(f, 1), 3, 0);
  assert!(matches!(r.result, Ok(Value::Bytes(1))));
  let Op::Append(f, _) = r.op else { panic!() };
  let r = run(Op::ReadAt(f, 510, 10), 1, 0);
  assert!(matches!(r.result, Ok(Value::Bytes(5))));
  let Op::ReadAt(mut f, ..) = r.op else { panic!() };
  assert_eq!(&f.contents()[..6], b"\0abcd\0");
  let r = run(Op::WriteAt(f, usize::MAX, 2), 0, 0);
  assert!(matches!(r.result, Err(Error::Size)));
  let Op::WriteAt(mut f, ..) = r.op else { panic!() };
  f.bytes()[0] = b'!';
  let r = run(Op::WriteAt(f, 512, 1), 3, 0);
  let Op::WriteAt(f, ..) = r.op else { panic!() };
  let r = run(Op::Read(f), 1, 0);
  let Op::Read(mut f) = r.op else { panic!() };
  assert_eq!(&f.contents()[511..515], b"a!cd");
  f.contents().fill(0x71);
  let r = run(Op::Write(f, MAX_FILE), 2, 0);
  assert_eq!((r.io.reads, r.io.writes), (0, 18));
  assert!(matches!(r.result, Ok(Value::Bytes(MAX_FILE))));
  let Op::Write(f, _) = r.op else { panic!() };
  assert!(matches!(run(Op::Append(f, 1), 0, 0).result, Err(Error::Size)));
  let Value::Space(stats) = run(Op::Space, 0, 0).result.unwrap() else { panic!() };
  assert_eq!(stats.free, 108);
  let checked = run(Op::Check, 1, 0);
  assert_eq!((checked.io.reads, checked.io.writes), (16, 0));
  checked.result.unwrap();
  let second = path("/more");
  run(Op::Create(second, Kind::File), 1, 0).result.unwrap();
  let Value::Opened(f) = run(Op::Open(second, true), 0, 0).result.unwrap() else { panic!() };
  let r = run(Op::Append(f, 0), 0, 0);
  assert!(matches!(r.result, Ok(Value::Bytes(0))));
  let Op::Append(f, _) = r.op else { panic!() };
  let r = run(Op::Write(f, 513), 2, 0);
  let Op::Write(f, _) = r.op else { panic!() };
  let r = run(Op::ReadAt(f, usize::MAX, 1), 0, 0);
  assert!(matches!(r.result, Ok(Value::Bytes(0))));
  drop(r);
  let r = run(Op::Check, 2, 0);
  assert_eq!(r.io.reads, 18);
  r.result.unwrap();
  assert!(matches!(run(Op::Check, 2, 2).result, Err(Error::Device(block::Error::Timeout))));
  // Browse the same live service, including a slot change between refreshes.
  // This shares the sole receiver with the dispatcher harness above.
  use crate::explorer::{Browser, Command, Mode, permitted};
  assert!(!permitted(&Op::Format(Sd)));
  for prepare in [Op::Write, Op::Append] {
    let Value::Opened(f) = run(Op::Open(p, true), 0, 0).result.unwrap() else { panic!() };
    assert!(!permitted(&prepare(f, 1)));
  }
  let Value::Opened(f) = run(Op::Open(p, true), 0, 0).result.unwrap() else { panic!() };
  assert!(!permitted(&Op::WriteAt(f, 0, 1)));
  let mut shelves = crate::ecs::Store::default();
  let mut browser = Browser::new(&mut shelves).unwrap();
  run(Op::Unmount, 0, 0).result.unwrap();
  let mut browse = |browser: &mut Browser<'_>, command, budget| {
    let mut next = browser.input(command);
    let mut count = 0;
    while let Some(op) = next {
      count += 1;
      assert!(count <= budget && permitted(&op));
      let blocks = match op {
        Op::Mount(_) | Op::Read(_) => 1,
        Op::List(..) | Op::Space | Op::Open(_, false) => 0,
        _ => panic!("unexpected explorer operation"),
      };
      let reply = run(op, blocks, 0);
      assert_eq!(reply.io.writes, 0);
      next = browser.complete(reply);
    }
    assert!(!browser.view().busy);
  };
  browse(&mut browser, Command::Refresh, 6);
  assert_eq!(browser.view().len, 2);
  browse(&mut browser, Command::Right, 0);
  browse(&mut browser, Command::Select, 0);
  browse(&mut browser, Command::Select, 2);
  assert_eq!(browser.view().mode, Mode::Reader);
  assert!(browser.view().page.binary);
  browse(&mut browser, Command::Back, 0);
  run(Op::Remove(second), 1, 0).result.unwrap();
  let mut next = browser.input(Command::Refresh);
  while let Some(op) = next { next = browser.complete(run(op, 0, 0)); }
  assert_eq!((browser.view().len, browser.view().selected), (1, 0));
  assert_eq!(browser.view().entries[1], None);
  let Value::Space(stats) = run(Op::Space, 0, 0).result.unwrap() else { panic!() };
  let g = stats.generation.unwrap();
  let copy = || Op::Change(g, second, Change::Copy(1));
  assert!(!permitted(&copy()));
  assert!(matches!(run(Op::Change(g - 1, p, Change::Delete), 0, 0).result, Err(Error::Changed)));
  let lease = run(Op::Open(p, false), 0, 0);
  assert!(matches!(run(copy(), 0, 0).result, Err(Error::Busy)));
  drop(lease);
  for failure in 1..=3 {
    let report = run(copy(), failure, failure);
    assert!(matches!(report.result, Err(Error::Device(block::Error::Timeout))));
    if failure == 3 { run(Op::Mount(Sd), 1, 0).result.unwrap(); }
    assert!(matches!(run(Op::Stat(second), 0, 0).result, Err(Error::Missing)));
    run(Op::Check, 1, 0).result.unwrap();
  }
  let copied = run(copy(), 3, 0);
  assert_eq!((copied.io.reads, copied.io.writes), (16, 18));
  copied.result.unwrap();
  let Value::Space(after) = run(Op::Space, 0, 0).result.unwrap() else { panic!() };
  assert_eq!((after.free, after.generation), (stats.free - 16, Some(g + 1)));
  assert!(matches!(run(copy(), 0, 0).result, Err(Error::Changed)));
  run(Op::Change(g + 1, second, Change::Delete), 1, 0).result.unwrap();
  run(Op::Seal(p), 1, 0).result.unwrap();
  run(Op::Change(g + 3, second, Change::Copy(1)), 3, 0).result.unwrap();
  assert!(matches!(run(Op::Open(second, true), 0, 0).result, Err(Error::Denied)));
  run(Op::Remove(second), 1, 0).result.unwrap();
  assert!(matches!(run(Op::List(path("/"), 0), 0, 0).result, Ok(Value::Entry(Some(_)))));
  run(Op::Remove(p), 1, 0).result.unwrap();
  // Run an actual draft through the service. A rejected publication releases
  // the file before remount; retry must be explicit and generation-checked.
  run(Op::Create(p, Kind::File), 1, 0).result.unwrap();
  browser.enable_writes();
  for key in "reeiDraft".chars() {
    let mut next = browser.key(key);
    while let Some(op) = next {
      assert!(browser.allows(&op));
      next = browser.complete(run(op, 0, 0));
    }
  }
  let save = browser.key('\x13').unwrap();
  let write = browser.complete(run(save, 0, 0)).unwrap();
  assert!(browser.allows(&write));
  assert!(browser.complete(run(write, 2, 2)).is_none());
  assert_eq!(&browser.view().page.lines[0][..5], b"Draft");
  let retry = browser.key('\x13').unwrap();
  assert!(browser.complete(run(retry, 0, 0)).is_none());
  let mount = browser.key('\x13').unwrap();
  assert!(browser.complete(run(mount, 1, 0)).is_none());
  assert_eq!(browser.view().notice, Some("Remounted - Ctrl-S retry"));
  let retry = browser.key('\x13').unwrap();
  let write = browser.complete(run(retry, 0, 0)).unwrap();
  let mut next = browser.complete(run(write, 2, 0));
  while let Some(op) = next { next = browser.complete(run(op, 0, 0)); }
  assert_eq!(browser.view().entries[0].unwrap().size, 5);
  let Value::Opened(file) = run(Op::Open(p, false), 0, 0).result.unwrap() else { panic!() };
  let Op::Read(mut file) = run(Op::Read(file), 1, 0).op else { panic!() };
  assert_eq!(&file.contents()[..5], b"Draft");
  drop(file);
  run(Op::Unmount, 0, 0).result.unwrap();
  run(Op::Format(Ram), 1, 0).result.unwrap();
  let Value::Space(stats) = run(Op::Space, 0, 0).result.unwrap() else { panic!() };
  assert_eq!(stats.free, 12);
  run(Op::Unmount, 0, 0).result.unwrap();
  assert!(size_of::<Native>() <= 1536);
  assert!(size_of::<Op>() <= 128);
}
