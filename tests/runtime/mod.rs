// SPDX-License-Identifier: MIT OR Apache-2.0

use crate::{
  echo::Echo,
  interrupt::LocalIrq,
  scheduler::{Clock, ReadySet, Scheduler, Step, Task},
};
use std::{cell::{Cell, RefCell}, rc::Rc};

#[derive(Default)]
struct Core<'a> {
  masked: Cell<bool>,
  wake_on_idle: Cell<Option<&'a ReadySet>>,
  waits: Cell<u32>,
}

impl LocalIrq for Core<'_> {
  fn masked(&self) -> bool { self.masked.get() }
  fn mask(&self) { assert!(!self.masked.replace(true)); }
  fn unmask(&self) { assert!(self.masked.replace(false)); }
  fn wait(&self) {
    assert!(self.masked());
    self.waits.set(self.waits.get() + 1);
    self.wake_on_idle.take().expect("Unexpected idle").publish(1);
  }
}

#[derive(Default)]
struct TestClock {
  ticks: Cell<u64>,
  armed: RefCell<Vec<(u64, u64)>>,
  live: Rc<Cell<usize>>,
  full: Cell<bool>,
}

struct Handle(Rc<Cell<usize>>);

impl Drop for Handle {
  fn drop(&mut self) { self.0.set(self.0.get() - 1); }
}

impl Clock for TestClock {
  type Alarm = Handle;
  type Error = &'static str;
  fn now(&self) -> u64 { self.ticks.get() }
  fn arm(&self, bit: u64, at: u64) -> Result<Handle, Self::Error> {
    if self.full.get() { return Err("full"); }
    self.armed.borrow_mut().push((bit, at));
    self.live.set(self.live.get() + 1);
    Ok(Handle(self.live.clone()))
  }
}

#[test]
fn empty_bitmap_waits_and_dispatches_with_irqs_restored() {
  let (ready, core, clock) = (ReadySet::new(), Core::default(), TestClock::default());
  let mut callback = || { assert!(!core.masked()); Step::Wait };
  let mut scheduler = Scheduler::new(&ready, &clock, [Task::new(1, &mut callback)]);
  ready.publish(0);
  core.wake_on_idle.set(Some(&ready));
  scheduler.round(&core).unwrap();
  assert_eq!(core.waits.get(), 1);
  assert_eq!(scheduler.tasks[0].stats.runs, 1);
}

#[test]
fn snapshots_coalesce_duplicates_but_preserve_irqs_during_a_callback() {
  let (ready, core, clock) = (ReadySet::new(), Core::default(), TestClock::default());
  let order = RefCell::new(Vec::new());
  let mut first = || {
    order.borrow_mut().push(0);
    ready.publish(0b110); // Includes one task already in the current snapshot.
    Step::Yield
  };
  let mut second = || { order.borrow_mut().push(1); Step::Wait };
  let mut third = || { order.borrow_mut().push(2); Step::Wait };
  ready.publish(1); // Input before registration must survive scheduler setup.
  let mut scheduler = Scheduler::new(&ready, &clock, [
    Task::new(1, &mut first), Task::new(1, &mut second), Task::new(1, &mut third),
  ]);
  ready.publish(3);
  ready.publish(3);
  scheduler.round(&core).unwrap();
  assert_eq!(order.take(), [0, 1]);
  scheduler.round(&core).unwrap();
  assert_eq!(order.take(), [0, 1, 2]);
  assert_eq!(core.waits.get(), 0);
}

#[test]
fn independent_state_and_budget_accounting_include_only_each_turn() {
  let (ready, core, clock) = (ReadySet::new(), Core::default(), TestClock::default());
  let mut cost = 3;
  let mut first = || {
    clock.ticks.set(clock.now() + cost);
    cost += 1;
    Step::Yield
  };
  let mut other = || { clock.ticks.set(clock.now() + 20); Step::Wait };
  let mut scheduler = Scheduler::new(&ready, &clock, [Task::new(3, &mut first), Task::new(21, &mut other)]);
  ready.publish(3);
  scheduler.round(&core).unwrap();
  clock.ticks.set(1000);
  scheduler.round(&core).unwrap();
  let a = &scheduler.tasks[0].stats;
  let b = &scheduler.tasks[1].stats;
  assert_eq!((a.runs, a.total_ticks, a.max_ticks, a.overruns), (2, 7, 4, 1));
  assert_eq!((b.runs, b.total_ticks, b.max_ticks, b.overruns), (1, 20, 20, 0));
}

#[test]
fn stats_saturate_and_measure_a_counter_wrap() {
  let (ready, core, clock) = (ReadySet::new(), Core::default(), TestClock::default());
  clock.ticks.set(u64::MAX - 1);
  let mut task = || { clock.ticks.set(2); Step::Wait };
  let mut scheduler = Scheduler::new(&ready, &clock, [Task::new(3, &mut task)]);
  let stats = &mut scheduler.tasks[0].stats;
  stats.runs = u64::MAX;
  stats.total_ticks = u64::MAX - 2;
  stats.overruns = u64::MAX;
  ready.publish(1);
  scheduler.round(&core).unwrap();
  let stats = &scheduler.tasks[0].stats;
  assert_eq!(stats.max_ticks, 4);
  assert_eq!((stats.total_ticks, stats.runs, stats.overruns), (u64::MAX, u64::MAX, u64::MAX));
}

#[test]
#[should_panic(expected = "Wake for unregistered task 1")]
fn invalid_wakeup_is_not_silently_ignored() {
  let (ready, core, clock) = (ReadySet::new(), Core::default(), TestClock::default());
  ready.publish(2);
  Scheduler::new(&ready, &clock, [Task::new(1, &mut || Step::Wait)]).round(&core).unwrap();
}

#[test]
fn early_notification_cancels_previous_alarm_before_rearming() {
  let (ready, core, clock) = (ReadySet::new(), Core::default(), TestClock::default());
  let mut passive = || Step::Wait;
  let mut at = 20;
  let mut sleeper = || {
    assert_eq!(clock.live.get(), 0);
    at += 10;
    Step::SleepUntil(at)
  };
  let mut scheduler = Scheduler::new(&ready, &clock, [Task::new(1, &mut passive), Task::new(1, &mut sleeper)]);
  for bit in [2, 1, 2] {
    ready.publish(bit);
    scheduler.round(&core).unwrap();
    assert_eq!(clock.live.get(), 1);
  }
  assert_eq!(clock.armed.take(), [(2, 30), (2, 40)]);
  drop(scheduler);
  assert_eq!(clock.live.get(), 0);
}

#[test]
fn alarm_failure_reports_owner_and_preserves_other_ready_work() {
  let (ready, core, clock) = (ReadySet::new(), Core::default(), TestClock::default());
  let mut sleeper = || Step::SleepUntil(50);
  let mut passive = || Step::Wait;
  let mut scheduler = Scheduler::new(&ready, &clock, [Task::new(1, &mut sleeper), Task::new(1, &mut passive)]);
  clock.full.set(true);
  ready.publish(3);
  assert_eq!(scheduler.round(&core), Err((0, "full")));
  assert_eq!(scheduler.tasks[1].stats.runs, 0);
  scheduler.round(&core).unwrap();
  assert_eq!(scheduler.tasks[0].stats.runs, 1);
  assert_eq!(scheduler.tasks[1].stats.runs, 1);
}

#[test]
fn highest_bit_selects_only_task_63() {
  let (ready, core, clock) = (ReadySet::new(), Core::default(), TestClock::default());
  let mut callbacks = [|| Step::Wait; 64];
  let tasks = callbacks.each_mut().map(|f| Task::new(1, f));
  let mut scheduler = Scheduler::new(&ready, &clock, tasks);
  ready.publish(1 << 63);
  scheduler.round(&core).unwrap();
  assert_eq!(scheduler.tasks[63].stats.runs, 1);
  assert!(scheduler.tasks[..63].iter().all(|task| task.stats.runs == 0));
}

#[test]
#[should_panic(expected = "Expected 1 to 64 tasks")]
fn rejects_more_tasks_than_bits() {
  let mut callbacks = [|| Step::Wait; 65];
  let tasks = callbacks.each_mut().map(|f| Task::new(1, f));
  Scheduler::new(&ReadySet::new(), &TestClock::default(), tasks);
}

#[test]
#[should_panic(expected = "Expected 1 to 64 tasks")]
fn rejects_empty_table() {
  Scheduler::new(&ReadySet::new(), &TestClock::default(), []);
}

#[test]
#[should_panic(expected = "Task budget must be positive")]
fn rejects_zero_budget() { Task::new(0, &mut || Step::Wait); }

#[test]
fn echo_yields_after_a_bounded_batch_then_waits_when_empty() {
  let mut echo = Echo::default();
  let mut input = (0..=255u8).map(char::from);
  let mut output = vec![];
  for n in 1..=16 {
    let step = echo.step(|| input.next(), |bytes| { output.extend_from_slice(bytes); true });
    assert_eq!(step, Step::Yield);
    assert_eq!(output.len(), n * 16);
  }
  assert_eq!(output, (0..=255u8).collect::<Vec<_>>());
  assert_eq!(echo.step(|| None, |_| unreachable!()), Step::Wait);
}

#[test]
fn short_echo_batch_returns_to_idle_without_an_extra_turn() {
  let mut echo = Echo::default();
  let mut input = "ok".chars();
  assert_eq!(echo.step(|| input.next(), |bytes| { assert_eq!(bytes, b"ok"); true }), Step::Wait);
}

#[test]
fn tx_backpressure_retains_the_batch_until_space_notification_without_an_alarm() {
  let mut echo = Echo::default();
  let mut input = "abc".chars();
  assert_eq!(echo.step(|| input.next(), |bytes| { assert_eq!(bytes, b"abc"); false }), Step::Wait);
  assert_eq!(echo.step(|| unreachable!(), |_| false), Step::Wait);
  assert_eq!(echo.step(|| unreachable!(), |bytes| { assert_eq!(bytes, b"abc"); true }), Step::Yield);
  assert_eq!(echo.step(|| None, |_| unreachable!()), Step::Wait);
}

#[test]
fn remote_ready_bit_coalesces_until_snapshot_even_with_other_local_work() {
  let (ready, core, clock) = (ReadySet::new(), Core::default(), TestClock::default());
  let rings = Cell::new(0);
  let notify = || ready.publish_and_notify(2, || rings.set(rings.get() + 1));
  let turns = Cell::new(0);
  let mut local = || Step::Wait;
  let mut completions = || {
    turns.set(turns.get() + 1);
    if turns.get() == 1 { notify(); notify(); }
    Step::Wait
  };
  let mut scheduler = Scheduler::new(&ready, &clock, [Task::new(1, &mut local), Task::new(1, &mut completions)]);
  ready.publish(1);
  notify();
  notify();
  assert_eq!(rings.get(), 1);
  scheduler.round(&core).unwrap();
  assert_eq!(rings.get(), 2);
  scheduler.round(&core).unwrap();
  assert_eq!(turns.get(), 2);
  assert_eq!(scheduler.tasks[0].stats.runs, 1);
  assert_eq!(core.waits.get(), 0);
}

#[test]
fn message_ownership_and_bounded_completion_turns_survive_uart_interleaving() {
  use crate::channel::{Mpsc, Spsc};
  let (ready, core, clock) = (ReadySet::new(), Core::default(), TestClock::default());
  let outgoing = Spsc::<_, 1>::new();
  let incoming = Mpsc::<_, 9>::new();
  let mut rx = incoming.receiver().unwrap();
  let data = Box::new(123);
  let address = std::ptr::from_ref(&*data);
  outgoing.producer().unwrap().try_send(data).unwrap();
  let owned = outgoing.receiver().unwrap().try_recv().unwrap();
  let publish = || ready.publish_and_notify(2, || {});
  incoming.send_and_notify(owned, publish).unwrap();
  for n in 1..9 { incoming.send_and_notify(Box::new(n), publish).unwrap(); }
  let seen = RefCell::new(Vec::new());
  let mut uart = || { seen.borrow_mut().push(999); Step::Wait };
  let mut handler = || {
    if rx.drain_turn(8, |value| {
      if *value == 123 { assert_eq!(std::ptr::from_ref(&*value), address); }
      seen.borrow_mut().push(*value);
    }) { Step::Yield } else { Step::Wait }
  };
  let mut scheduler = Scheduler::new(&ready, &clock, [Task::new(1, &mut uart), Task::new(1, &mut handler)]);
  scheduler.round(&core).unwrap();
  assert_eq!(incoming.stats().current, 1);
  ready.publish(1);
  scheduler.round(&core).unwrap();
  assert_eq!(*seen.borrow(), [123, 1, 2, 3, 4, 5, 6, 7, 999, 8]);
  assert_eq!(incoming.stats().current, 0);
}

#[test]
fn delayed_doorbell_after_drain_is_harmless_and_next_remote_post_wakes_again() {
  use crate::channel::Mpsc;
  let (ready, cpu, clock) = (ReadySet::new(), Core::default(), TestClock::default());
  let queue = Mpsc::<usize, 1>::new();
  let mut rx = queue.receiver().unwrap();
  let rings = Cell::new(0);
  let publish = || ready.publish_and_notify(1, || rings.set(rings.get() + 1));
  let seen = RefCell::new(Vec::new());
  let mut task = || {
    assert!(!rx.drain_turn(1, |n| seen.borrow_mut().push(n)));
    Step::Wait
  };
  let mut scheduler = Scheduler::new(&ready, &clock, [Task::new(1, &mut task)]);
  // Simulate an earlier turn already scheduled when the producer releases the
  // queue lock but has not yet published its own notification.
  ready.publish(1);
  queue.send_and_notify(10, || {
    scheduler.round(&cpu).unwrap();
    assert_eq!(queue.stats().current, 0);
    publish();
  }).unwrap();
  scheduler.round(&cpu).unwrap();
  assert_eq!(*seen.borrow(), [10]);
  queue.send_and_notify(11, publish).unwrap();
  scheduler.round(&cpu).unwrap();
  assert_eq!(*seen.borrow(), [10, 11]);
  assert_eq!(rings.get(), 2);
}
