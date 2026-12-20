// SPDX-License-Identifier: MIT OR Apache-2.0

//! Separate test image: core 0 never polls for a worker result.

use crate::{
  channel::{Completion, Spsc, completion_stats, post},
  exception::asynchronous::Local,
  interrupt::LocalIrq,
  memory::{Frame, alloc_frame, frame_stats},
  smp::{current_core, submit},
  time::time_manager,
};
use core::sync::atomic::{AtomicUsize, Ordering::Relaxed};

const COUNT: usize = 512;
static OUTBOUND: Spsc<Frame, 1> = Spsc::new();
static ADDRESS: AtomicUsize = AtomicUsize::new(0);
static FREE: AtomicUsize = AtomicUsize::new(0);
static NEXT: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];

pub(super) fn start() {
  // Fill before the first scheduler turn. No local submission needs an IPI.
  for n in 0..16 { assert!(post(Completion::Value(prefill, n)).is_ok()); }
  FREE.store(frame_stats().free, Relaxed);
  let frame = alloc_frame().unwrap();
  ADDRESS.store(frame.address(), Relaxed);
  let Err(Completion::Frame(_, retained)) = post(Completion::Frame(returned, frame)) else {
    panic!("Full completion queue did not return the lease");
  };
  assert_eq!(retained.address(), ADDRESS.load(Relaxed));
  assert!(OUTBOUND.producer().unwrap().try_send(retained).is_ok());
  let stats = completion_stats();
  assert_eq!((stats.current, stats.peak, stats.rejected), (16, 16, 1));
}

fn prefill(n: usize) {
  assert_eq!(current_core(), 0);
  assert!(!Local.masked());
  assert_eq!(completion_stats().received, n + 1);
  if n == 15 {
    crate::info!("Channels: FIFO and full-queue ownership verified");
    submit(1, transform, 0).unwrap();
  }
}

fn transform(core: usize, _: usize) -> Option<usize> {
  assert_eq!(core, 1);
  let frame = OUTBOUND.receiver().unwrap().try_recv().unwrap();
  // SAFETY: sole lease owner, aligned mapped frame. Publication transfers it to core 0.
  unsafe { (frame.address() as *mut u64).write_volatile(0xfeed_1234); }
  // Test-only delay gives the dispatcher time to enter WFI without arming a timer.
  let clock = time_manager();
  let start = clock.now();
  while clock.now().wrapping_sub(start) < u64::from(clock.frequency().get()) / 100 {
    core::hint::spin_loop();
  }
  assert!(post(Completion::Frame(returned, frame)).is_ok());
  None
}

fn returned(frame: Frame) {
  assert_eq!(current_core(), 0);
  assert!(!Local.masked());
  assert_eq!(frame.address(), ADDRESS.load(Relaxed));
  // SAFETY: the worker initialized this word before moving the lease into the queue.
  assert_eq!(unsafe { (frame.address() as *const u64).read_volatile() }, 0xfeed_1234);
  drop(frame);
  assert_eq!(frame_stats().free, FREE.load(Relaxed));
  assert_eq!(OUTBOUND.stats().received, 1);
  crate::info!("Channels: remote frame returned to core 0");
  for id in 1..=3 { submit(id, produce, 0).unwrap(); }
}

fn produce(core: usize, sequence: usize) -> Option<usize> {
  let word = (core - 1) * COUNT + sequence;
  if post(Completion::Value(record, word)).is_err() {
    return Some(sequence); // Yield under backpressure; never spin waiting for space.
  }
  (sequence + 1 < COUNT).then_some(sequence + 1)
}

fn record(word: usize) {
  assert_eq!(current_core(), 0);
  assert!(!Local.masked());
  assert_eq!(NEXT[word / COUNT].fetch_add(1, Relaxed), word % COUNT);
  if word % COUNT == COUNT - 1 && NEXT.iter().all(|v| v.load(Relaxed) == COUNT) {
    let stats = completion_stats();
    assert_eq!((stats.sent, stats.received, stats.current), (17 + 3 * COUNT, 17 + 3 * COUNT, 0));
    crate::info!("Channels: {} worker messages in order, {} rejected, {} contended", 3 * COUNT, stats.rejected, stats.contended);
  }
}
