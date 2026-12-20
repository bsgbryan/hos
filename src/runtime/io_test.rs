// SPDX-License-Identifier: MIT OR Apache-2.0

//! On-target TX, callback backpressure and remote submission checks.

use crate::{
  channel::{self, Completion}, exception::asynchronous::Local, interrupt::LocalIrq,
  io::{self, Error, Report, Status}, smp,
};
use super::{READY, Scheduler, Task, dispatch, scheduler::Step};
use core::{sync::atomic::{AtomicUsize, Ordering::Relaxed}, time::Duration};

pub(super) static TX_IRQS: AtomicUsize = AtomicUsize::new(0);
static CALLBACKS: AtomicUsize = AtomicUsize::new(0);

// Refill the first batch, forcing I/O to retain a result until the next round.
fn congest(n: usize) {
  if n < 8 { assert!(channel::post(Completion::Value(congest, n + 16)).is_ok()); }
}

fn deadline_checks(echo: &mut dyn FnMut() -> Step, completions: &mut dyn FnMut() -> Step, budget: u64) {
  // QEMU drains TX immediately. Inject a full FIFO, not a fake timer or IRQ.
  let mut stalled = io::stalled_task();
  let clock = crate::time::time_manager();
  let mut scheduler = Scheduler::new(&READY, clock, [
    Task::new(budget, echo), Task::new(budget, completions), Task::new(budget, &mut stalled),
  ]);
  let held: [_; 16] = core::array::from_fn(|_| clock.schedule_at(0).unwrap());
  let at = clock.deadline_after(Duration::from_secs(2)).unwrap();
  io::write(b"no alarm", Some(at), |report| {
    assert_eq!((report.status, report.bytes), (Status::TimerUnavailable, 0));
  }).unwrap();
  // First turn fails to arm, second retires the request, third delivers the result.
  for _ in 0..3 { dispatch(&mut scheduler); }
  assert_eq!(scheduler.tasks[1].stats.runs, 1);
  drop(held);
  let at = clock.deadline_after(Duration::from_millis(25)).unwrap();
  io::write(b"timeout", Some(at), |report| {
    assert_eq!((report.status, report.bytes), (Status::TimedOut, 0));
  }).unwrap();
  for _ in 0..3 { dispatch(&mut scheduler); }
  assert!(clock.now() >= at);
  assert_eq!(scheduler.tasks[1].stats.runs, 2);
  assert_eq!(io::stats().stalls, 2);
  crate::info!("IO: timer exhaustion and stalled deadline verified");
}

pub(super) fn start(echo: &mut dyn FnMut() -> Step, completions: &mut dyn FnMut() -> Step, budget: u64) {
  assert_eq!(crate::bsp::driver::Transmitter::claim().err(), Some("PL011 TX already claimed"));
  deadline_checks(echo, completions, budget);
  assert_eq!(io::write(&[], None, done), Err(Error::Length));
  assert_eq!(io::write(&[0; 65], None, done), Err(Error::Length));
  let first = io::write(b"cancelled", None, done).unwrap();
  io::write(b"expired", Some(0), done).unwrap();
  for c in b'A'..=b'F' { io::write(&[c; 64], None, done).unwrap(); }
  assert_eq!(io::write(b"overflow", None, done), Err(Error::Full));
  assert!(io::cancel(first));
  assert!(!io::cancel(first));
  for n in 0..16 { assert!(channel::post(Completion::Value(congest, n)).is_ok()); }
  crate::info!("IO: Length, Full and duplicate cancellation verified");
}

fn done(report: Report) {
  assert_eq!(smp::current_core(), 0);
  assert!(!Local.masked());
  assert!(!io::cancel(report.id));
  let n = CALLBACKS.fetch_add(1, Relaxed);
  let expected = match n {
    0 => (Status::Cancelled, 0),
    1 => (Status::TimedOut, 0),
    2..=7 => (Status::Accepted, 64),
    8 => (Status::Accepted, 3),
    _ => panic!("Duplicate I/O completion"),
  };
  assert_eq!((report.status, report.bytes), expected);
  if n == 7 {
    assert!(channel::completion_stats().rejected >= 1);
    smp::submit(2, |core, _| {
      assert_eq!(core, 2);
      assert_eq!(crate::bsp::driver::Transmitter::claim().err(), Some("PL011 TX requires core 0"));
      io::write(b"OK\n", None, done).unwrap();
      None
    }, 0).unwrap();
  } else if n == 8 {
    let stats = io::stats();
    assert_eq!((stats.peak, stats.current, stats.submitted), (8, 0, 11));
    assert_eq!((stats.rejected, stats.completed, stats.bytes), (3, 7, 387));
    assert_eq!((stats.cancelled, stats.timed_out, stats.timer_failures), (1, 2, 1));
    assert!(stats.total_ticks >= stats.max_ticks && stats.max_ticks > 0);
    let interrupts = TX_IRQS.load(Relaxed);
    assert_eq!(interrupts, 18); // Six 64-byte requests, three refills per request on QEMU.
    crate::info!("IO: {} TX interrupts, 387 bytes, callbacks and recovery verified", interrupts);
  }
}
