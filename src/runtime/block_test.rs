// SPDX-License-Identifier: MIT OR Apache-2.0

//! Disposable image only. Require the fixture signature before issuing writes.

use super::scheduler::Step;
use crate::{
  block::{Buffer, Error, Op, Report, Request, Target, queue_stats, submit},
  channel::{Completion, completion_stats, post}, exception::asynchronous::Local,
  interrupt::LocalIrq, memory::{alloc_frame, frame_stats}, smp,
};
use core::sync::atomic::{AtomicUsize, Ordering::Relaxed};

static FREE: AtomicUsize = AtomicUsize::new(0);
static ORDER: AtomicUsize = AtomicUsize::new(0);
static NEXT: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];
const COUNT: usize = 256;

fn request(tag: usize, count: usize, complete: fn(Report)) -> Request {
  let buffer = Buffer::new(alloc_frame().unwrap(), count).ok().unwrap();
  Request { tag, buffer, target: Target::Ram, op: Op::Read, start: 0, complete }
}

pub(super) fn start(task: &mut impl FnMut() -> Step) {
  FREE.store(frame_stats().free, Relaxed);
  let frame = Buffer::new(alloc_frame().unwrap(), 0).err().unwrap();
  let frame = Buffer::new(frame, 129).err().unwrap();
  let mut max = Buffer::new(frame, 128).ok().unwrap();
  assert_eq!(max.sectors()[127], [0; 512]);
  max.sectors()[0].fill(7);
  max.sectors()[127].fill(9);
  max.resize(1).unwrap();
  for bad in [0, 129, usize::MAX] {
    assert_eq!(max.resize(bad), Err(Error::Length));
    assert_eq!(max.sectors(), &[[7; 512]]);
  }
  max.resize(128).unwrap();
  assert_eq!(max.sectors()[0], [7; 512]);
  assert!(max.sectors()[1..].iter().flatten().all(|&b| b == 0));
  drop(max);
  for i in 0..16 { assert!(post(Completion::Value(|_| {}, i)).is_ok()); }
  for tag in 0..8 {
    let mut r = request(tag, 2, initial);
    r.start = match tag { 2 => 15, 3 => u64::MAX, _ => 14 };
    if tag == 0 {
      r.op = Op::Write;
      r.buffer.sectors()[0].fill(1);
      r.buffer.sectors()[1].fill(2);
    }
    assert!(submit(r).is_ok());
  }
  let rejected = submit(request(8, 1, initial)).err().unwrap();
  assert_eq!(rejected.tag, 8);
  drop(rejected);
  assert_eq!(queue_stats().rejected, 1);
  // Two sector turns then a retry, with no replay or extra dequeue.
  for rejected in [0, 1, 2] {
    assert!(matches!(task(), Step::Yield));
    assert_eq!(completion_stats().rejected, rejected);
    assert_eq!(queue_stats().received, 1);
  }
}

fn initial(mut report: Report) {
  let tag = report.request.tag;
  assert_eq!(ORDER.fetch_add(1, Relaxed), tag);
  assert_eq!(report.stats.writes, 2);
  match tag {
    2 => assert_eq!(report.result, Err(Error::Range)),
    3 => assert_eq!(report.result, Err(Error::Overflow)),
    _ => {
      report.result.unwrap();
      assert_eq!(report.done, 2);
      assert_eq!(report.request.buffer.sectors(), &[[1; 512], [2; 512]]);
    }
  }
  if report.result.is_err() { assert_eq!(report.done, 0); }
  if tag == 7 {
    assert_eq!(report.stats.hits, 10);
    drop(report);
    assert_eq!(frame_stats().free, FREE.load(Relaxed));
    for core in 1..=3 { smp::submit(core, produce, 0).unwrap(); }
  }
}

fn produce(core: usize, seq: usize) -> Option<usize> {
  let mut r = request((core - 1) * COUNT + seq, 1, record);
  r.start = (core - 1) as u64;
  if seq.is_multiple_of(2) {
    r.op = Op::Write;
    r.buffer.sectors()[0].fill((seq + core) as u8);
  }
  if submit(r).is_err() { return Some(seq); }
  (seq + 1 < COUNT).then_some(seq + 1)
}

fn record(mut report: Report) {
  assert_eq!(smp::current_core(), 0);
  assert!(!Local.masked());
  report.result.unwrap();
  let id = report.request.tag / COUNT;
  let seq = report.request.tag % COUNT;
  assert_eq!(NEXT[id].fetch_add(1, Relaxed), seq);
  assert_eq!(report.request.buffer.sectors()[0], [((seq & !1) + id + 1) as u8; 512]);
  drop(report);
  if NEXT.iter().all(|n| n.load(Relaxed) == COUNT) {
    assert_eq!(queue_stats().received, 8 + 3 * COUNT);
    assert_eq!(frame_stats().free, FREE.load(Relaxed));
    crate::info!("Block: FIFO, pressure, diagnostics and 768 worker transfers verified");
    let mut r = request(0, 2, card);
    r.target = Target::Sd;
    assert!(submit(r).is_ok());
  }
}

fn card(report: Report) {
  let mut r = report.request;
  if r.tag == 0 && report.result == Err(Error::NoMedia) {
    assert_eq!(report.done, 0);
    drop(r);
    assert_eq!(frame_stats().free, FREE.load(Relaxed));
    crate::info!("Block: NoMedia verified");
    return;
  }
  if r.tag == 2 {
    assert_eq!(report.result, Err(Error::Range));
    assert_eq!(report.done, 0);
  } else {
    report.result.unwrap();
    assert_eq!(report.done, 2);
  }
  let data = r.buffer.sectors();
  match r.tag {
    0 => {
      let sectors = u64::from_le_bytes(data[0][..8].try_into().unwrap());
      assert!(sectors == 1 << 16 || sectors == 1 << 23);
      let mut marker = [0xa5; 512];
      marker[..8].copy_from_slice(&sectors.to_le_bytes());
      let label = b"HOS disposable SD fixture";
      marker[8..8 + label.len()].copy_from_slice(label);
      assert_eq!(data[0], marker);
      assert_eq!(data[1], [0; 512]);
      r.start = sectors - 2;
    }
    1 => {
      assert_eq!(data, &[[0; 512], [0x5a; 512]]);
      r.op = Op::Write;
      r.start += 1;
    }
    2 => {
      data[0] = core::array::from_fn(|i| i as u8);
      data[1].fill(0x92);
      r.start = 1;
    }
    3 => { r.op = Op::Read; r.start = 5; }
    4 => { assert_eq!(data, &[[0; 512]; 2]); r.start = 1; }
    5 => {
      assert_eq!(data, &[core::array::from_fn(|i| i as u8), [0x92; 512]]);
      assert_eq!((report.stats.misses, report.stats.evictions), (8, 5));
      drop(r);
      assert_eq!(frame_stats().free, FREE.load(Relaxed));
      crate::info!("Block: SD write and cold read verified");
      return;
    }
    _ => unreachable!(),
  }
  r.tag += 1;
  assert!(submit(r).is_ok());
}
