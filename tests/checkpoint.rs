// SPDX-License-Identifier: MIT OR Apache-2.0
//! Standalone rustc --test harness. Drive one accepted callback per turn.

use std::sync::{Mutex, atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed}};
#[path = "../src/synchronization.rs"]
mod synchronization;
#[path = "../src/runtime/checkpoint.rs"]
mod checkpoint;
use adventure::State;
use checkpoint::{poll, start};

static SERIAL: Mutex<()> = Mutex::new(());
static WAKES: AtomicUsize = AtomicUsize::new(0);
fn wake_console() { WAKES.fetch_add(1, Relaxed); }

mod sim { pub struct Error; }
mod adventure {
  // Cross the sector boundary so the adapter cannot rely on File::bytes().
  pub const SAVE_SIZE: usize = 513;
  #[derive(Clone, Copy, Debug, Eq, PartialEq)]
  pub struct State { pub ticks: u64 }
  impl State {
    pub const INITIAL: Self = Self { ticks: 37 };
    pub fn encode(&self) -> [u8; SAVE_SIZE] {
      let mut bytes = [0x5a; SAVE_SIZE];
      bytes[..8].copy_from_slice(&self.ticks.to_le_bytes());
      bytes
    }
    pub fn decode(bytes: &[u8]) -> Result<Self, crate::sim::Error> {
      if bytes.len() != SAVE_SIZE || bytes[8..].iter().any(|&b| b != 0x5a) { return Err(crate::sim::Error); }
      Ok(Self { ticks: u64::from_le_bytes(bytes[..8].try_into().unwrap()) })
    }
  }
}

mod memory {
  use super::*;
  pub static EMPTY: AtomicBool = AtomicBool::new(false);
  pub static LIVE: AtomicUsize = AtomicUsize::new(0);
  pub struct Frame;
  impl Drop for Frame { fn drop(&mut self) { LIVE.fetch_sub(1, Relaxed); } }
  pub fn alloc_frame() -> Option<Frame> {
    if EMPTY.load(Relaxed) { return None; }
    assert_eq!(LIVE.fetch_add(1, Relaxed), 0);
    Some(Frame)
  }
}

mod block {
  use super::*;
  pub enum Target { Sd }
  pub enum Op { Read }
  #[derive(PartialEq)]
  pub enum Error { Range, Timeout }
  pub struct Buffer { _frame: memory::Frame, data: Vec<[u8; 512]> }
  impl Buffer {
    pub fn new(frame: memory::Frame, count: usize) -> Result<Self, memory::Frame> {
      assert!((1..=128).contains(&count));
      Ok(Self { _frame: frame, data: vec![[0; 512]; count] })
    }
    pub fn sectors(&mut self) -> &mut [[u8; 512]] { &mut self.data }
  }
  pub struct Request {
    pub tag: usize, pub target: Target, pub op: Op, pub start: u64, pub buffer: Buffer,
    pub complete: fn(Report),
  }
  pub struct Report { pub request: Request, pub result: Result<(), Error>, pub done: usize }
  pub static FULL: AtomicBool = AtomicBool::new(false);
  pub static REQUEST: Mutex<Option<Request>> = Mutex::new(None);
  pub fn submit(r: Request) -> Result<(), Request> {
    if FULL.load(Relaxed) { return Err(r); }
    let (0, Target::Sd, Op::Read) = (r.tag, &r.target, &r.op) else { panic!() };
    assert!(REQUEST.lock().unwrap().replace(r).is_none());
    Ok(())
  }
}

mod fs {
  use super::*;
  use block::Target;
  #[derive(Clone, Copy, PartialEq)]
  pub enum Error { Missing, Busy, Full, Fragmented, NoFrame, Legacy, Denied, Corrupt, Device(()), Unmounted }
  pub struct Path;
  impl Path {
    pub fn parse(s: &str) -> Result<Self, Error> { assert_eq!(s, "/quest"); Ok(Self) }
  }
  pub enum Kind { File }
  pub static LEASE: AtomicBool = AtomicBool::new(false);
  pub struct File(pub Vec<u8>);
  impl File { pub fn contents(&mut self) -> &mut [u8] { &mut self.0 } }
  impl Drop for File { fn drop(&mut self) { assert!(LEASE.swap(false, Relaxed)); } }
  pub enum Op {
    Mount(Target), Format(Target), Unmount, Open(Path, bool), Create(Path, Kind), Read(File), Write(File, usize),
  }
  pub enum Value { Done, Opened(File), Bytes(usize) }
  pub struct Report { pub op: Op, pub result: Result<Value, Error> }
  pub static FULL: AtomicBool = AtomicBool::new(false);
  type Entry = (Op, fn(Report));
  pub static REQUEST: Mutex<Option<Entry>> = Mutex::new(None);
  pub fn submit(op: Op, callback: fn(Report)) -> Result<(), Op> {
    if matches!(op, Op::Unmount) { assert!(!LEASE.load(Relaxed)); }
    if FULL.load(Relaxed) { return Err(op); }
    assert!(REQUEST.lock().unwrap().replace((op, callback)).is_none());
    Ok(())
  }
}

#[derive(Default)]
struct Disk {
  sectors: Vec<[u8; 512]>, capacity: u64, mounted: bool, formatted: bool, file: Option<Vec<u8>>,
  formats: usize, writes: usize, reads: usize, fail: Option<u64>, short: bool,
}

impl Disk {
  fn marked() -> Self {
    let mut sectors = vec![[0; 512]; 129];
    let label = b"HOS adventure disk v1";
    sectors[128][..label.len()].copy_from_slice(label);
    Self { sectors, capacity: 65536, ..Self::default() }
  }

  fn step(&mut self) {
    let request = block::REQUEST.lock().unwrap().take();
    if let Some(mut request) = request {
      assert!(fs::REQUEST.lock().unwrap().is_none());
      let start = request.start;
      let buf = request.buffer.sectors();
      let count = buf.len();
      self.reads += count;
      let result = if self.fail == Some(start) { Err(block::Error::Timeout) }
        else if start + count as u64 > self.capacity { Err(block::Error::Range) }
        else {
          if start < 129 { buf.copy_from_slice(&self.sectors[start as usize..][..count]); }
          Ok(())
        };
      let done = if result.is_err() { 0 } else { count - usize::from(self.short && start == 0) };
      (request.complete)(block::Report { request, result, done });
      return;
    }
    use fs::{Error::*, Op::*, Value::*};
    let (mut op, complete) = fs::REQUEST.lock().unwrap().take().expect("lost callback");
    if !matches!(op, Mount(_) | Format(_) | Unmount) { assert!(self.mounted); }
    let result = match &mut op {
      Mount(_) if self.mounted => Err(Busy),
      Mount(_) if !self.formatted => Err(Corrupt),
      Mount(_) => { self.mounted = true; Ok(Done) }
      Format(_) => {
        assert!(!self.mounted && !self.formatted);
        self.formats += 1;
        self.formatted = true;
        self.mounted = true;
        self.sectors[0][0] = 1;
        Ok(Done)
      }
      Open(..) if self.file.is_none() => Err(Missing),
      Open(..) => {
        assert!(!fs::LEASE.swap(true, Relaxed));
        Ok(Opened(fs::File(vec![0; 8192])))
      }
      Create(..) => { assert!(self.file.replace(vec![]).is_none()); Ok(Done) }
      Write(file, n) => {
        self.writes += 1;
        self.file = Some(file.0[..*n].to_vec());
        Ok(Bytes(*n))
      }
      Read(file) => {
        let bytes = self.file.as_ref().unwrap();
        file.0[..bytes.len()].copy_from_slice(bytes);
        Ok(Bytes(bytes.len()))
      }
      Unmount if !self.mounted => Err(Unmounted),
      Unmount => { self.mounted = false; Ok(Done) }
    };
    complete(fs::Report { op, result });
  }

  fn run(&mut self, save: Option<State>, budget: usize) -> Result<Option<State>, &'static str> {
    let wakes = WAKES.load(Relaxed);
    start(save).unwrap();
    for _ in 0..budget {
      assert_eq!(poll(), None);
      self.step();
      assert_eq!(start(None), Err("CHECKPOINT BUSY"));
      if let Some(result) = poll() {
        assert_eq!(WAKES.load(Relaxed), wakes + 1);
        assert_eq!(poll(), None);
        assert_eq!(memory::LIVE.load(Relaxed), 0);
        assert!(!fs::LEASE.load(Relaxed));
        assert!(!self.mounted);
        if let Err(e) = result {
          assert!((1..=22).contains(&e.len()) && e.bytes().all(|b| b.is_ascii_uppercase() || b == b' '));
        }
        return result;
      }
    }
    panic!("callback budget exceeded")
  }
}

const SAVE: Option<State> = Some(State::INITIAL);

#[test]
fn format_gate_rejects_every_sector_marker_byte_and_partial_transfer() {
  let _guard = SERIAL.lock().unwrap();
  let mut d = Disk::marked();
  assert!(d.run(None, 1).is_err());
  assert_eq!(d.reads, 0);
  for i in 0..512 {
    d.sectors[128][i] ^= 1;
    assert!(d.run(SAVE, 1).is_err());
    d.sectors[128][i] ^= 1;
  }
  for i in 0..128 {
    d.sectors[i][511] = 1;
    assert!(d.run(SAVE, 5).is_err());
    d.sectors[i][511] = 0;
  }
  for n in [65535, 65537] {
    d.capacity = n;
    assert!(d.run(SAVE, 4).is_err());
  }
  d.capacity = 65536;
  for lba in [128, 65535, 65536, 0] {
    d.fail = Some(lba);
    assert!(d.run(SAVE, 5).is_err());
  }
  d.fail = None;
  d.short = true;
  assert!(d.run(SAVE, 5).is_err());
  assert_eq!((d.formats, d.writes), (0, 0));
}

#[test]
fn bounded_round_trips_and_bad_payloads() {
  let _guard = SERIAL.lock().unwrap();
  let mut d = Disk::marked();
  assert_eq!(d.run(SAVE, 11), Ok(None));
  assert_eq!(d.reads, 131);
  for i in 0..1024 {
    let mut next = State::INITIAL;
    next.ticks = i;
    let state = Some(next);
    assert_eq!(d.run(state, 5), Ok(None));
    assert_eq!(d.run(None, 4), Ok(state));
  }
  assert_eq!((d.formats, d.writes, d.reads), (1, 1025, 131 + 1024));
  for size in [0, adventure::SAVE_SIZE - 1, adventure::SAVE_SIZE + 1] {
    d.file = Some(vec![0; size]);
    assert_eq!(d.run(None, 4), Err("INVALID SAVE"));
  }
  d.file = Some(State::INITIAL.encode().to_vec());
  d.file.as_mut().unwrap()[adventure::SAVE_SIZE - 1] ^= 1;
  assert_eq!(d.run(None, 4), Err("INVALID SAVE"));
  d.file = None;
  assert_eq!(d.run(None, 3), Err("NO SAVE"));
  assert!(d.file.is_none());
  assert_eq!(d.run(SAVE, 7), Ok(None));
  let writes = d.writes;
  d.sectors[128].fill(0);
  assert!(d.run(SAVE, 1).is_err());
  assert_eq!(d.writes, writes);
  assert_eq!(d.run(None, 4), Ok(SAVE));
}

#[test]
fn service_failures_do_not_format_or_retain_leases() {
  let _guard = SERIAL.lock().unwrap();
  let mut d = Disk::marked();
  let reject = |error| {
    let (op, complete) = fs::REQUEST.lock().unwrap().take().unwrap();
    complete(fs::Report { op, result: Err(error) });
    assert!(!fs::LEASE.load(Relaxed));
  };
  for (error, message) in [(fs::Error::Full, "DISK FULL"), (fs::Error::Fragmented, "DISK FULL"),
    (fs::Error::NoFrame, "NO FREE FRAME"), (fs::Error::Legacy, "READ ONLY"), (fs::Error::Denied, "READ ONLY")] {
    start(None).unwrap();
    reject(error);
    assert_eq!(poll(), Some(Err(message)));
  }
  // Mount I/O failure must not enter the blank-disk path. Format failure
  // after all checks must not recurse into another attempt either.
  for steps in [1, 5] {
    start(SAVE).unwrap();
    for _ in 0..steps { d.step(); }
    reject(fs::Error::Device(()));
    assert_eq!(poll(), Some(Err("SD IO ERROR")));
    assert_eq!(d.formats, 0);
  }
  assert_eq!(d.run(SAVE, 11), Ok(None));
  start(SAVE).unwrap();
  for _ in 0..3 { d.step(); }
  d.mounted = false; // publication failed; HOSFS invalidated the mount
  reject(fs::Error::Device(()));
  d.step();
  assert_eq!(poll(), Some(Err("SD IO ERROR")));
  start(None).unwrap();
  d.step();
  d.step();
  reject(fs::Error::Corrupt);
  d.step();
  assert!(matches!(checkpoint::completion(), Some(checkpoint::Completion::Released(Err("CORRUPT DISK")))));
  start(None).unwrap();
  for _ in 0..3 { d.step(); }
  d.mounted = false;
  d.step();
  assert!(matches!(checkpoint::completion(), Some(checkpoint::Completion::Unreleased)));
  assert_eq!(poll(), None);
  start(None).unwrap();
  for _ in 0..3 { d.step(); }
  d.mounted = false;
  d.step();
  assert_eq!(poll(), Some(Err("UNMOUNT FAILED")));
  assert_eq!(d.run(None, 4), Ok(SAVE));
}

#[test]
fn exhaustion_cleanup_and_reuse() {
  let _guard = SERIAL.lock().unwrap();
  let mut d = Disk::marked();
  memory::EMPTY.store(true, Relaxed);
  assert_eq!(start(SAVE), Err("NO FREE FRAME"));
  memory::EMPTY.store(false, Relaxed);
  block::FULL.store(true, Relaxed);
  assert!(start(SAVE).is_err());
  block::FULL.store(false, Relaxed);
  fs::FULL.store(true, Relaxed);
  assert!(start(None).is_err());
  assert!(d.run(SAVE, 1).is_err());
  fs::FULL.store(false, Relaxed);
  assert_eq!(d.run(SAVE, 11), Ok(None));
  for steps in 1..=3 {
    start(None).unwrap();
    for _ in 1..steps { d.step(); }
    fs::FULL.store(true, Relaxed);
    d.step();
    for _ in 0..64 {
      let wakes = WAKES.load(Relaxed);
      assert_eq!(poll(), None);
      assert_eq!(WAKES.load(Relaxed), wakes + 1);
      assert!(!fs::LEASE.load(Relaxed));
    }
    fs::FULL.store(false, Relaxed);
    assert_eq!(poll(), None);
    d.step();
    assert_eq!(poll(), Some(if steps == 3 { Ok(SAVE) } else { Err("STORAGE QUEUE FULL") }));
    assert_eq!(d.run(None, 4), Ok(SAVE));
  }
  d.mounted = true;
  start(SAVE).unwrap();
  d.step();
  d.step();
  assert_eq!(poll(), Some(Err("VOLUME BUSY")));
  assert!(d.mounted);
  d.mounted = false;
  assert_eq!(d.run(None, 4), Ok(SAVE));
}
