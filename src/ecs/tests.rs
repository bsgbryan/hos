// SPDX-License-Identifier: MIT OR Apache-2.0

use super::*;
use crate::{channel::Mpsc, scheduler::Step};
use std::{cell::RefCell, time::{Duration, Instant}};

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
struct Number<const ID: usize>(usize);
impl<const ID: usize> Component for Number<ID> { const ID: usize = ID; }
type X = Number<0>;
type Y = Number<7>;

thread_local! {
  static REPORTS: RefCell<Vec<Report>> = const { RefCell::new(Vec::new()) };
}
fn record(report: Report) { REPORTS.with_borrow_mut(|v| v.push(report)); }
fn reports() -> Vec<Report> { REPORTS.take() }
fn enqueue(q: &Mpsc<Request, QUEUED>, tag: usize, op: Op) {
  assert!(q.try_send(Request { tag, op, complete: record }).is_ok());
}

fn init(edit: &mut Edit, n: usize) -> Result<(), Error> {
  edit.insert(Number::<0>(n))?;
  Ok(())
}

#[test]
fn command_rollback_and_fifo_error_reporting() {
  let mut x = Store::<X>::default();
  let mut w = World::new().unwrap();
  w.register(&mut x).unwrap();
  let queue = Mpsc::new();
  let mut step = runner::dispatcher(w, queue.receiver().unwrap());
  enqueue(&queue, 0, Op::Apply(Command::Spawn(|edit, n| {
    init(edit, n)?;
    edit.insert(Y::default())?;
    Ok(())
  }, 17)));
  enqueue(&queue, 1, Op::Apply(Command::Spawn(init, 42)));
  step(); step();
  let r = reports();
  assert_eq!(r[0].result, Err(Error::Unregistered));
  assert_eq!((r[0].stats.live, r[0].stats.removals), (0, 1));
  let e = r[1].result.unwrap().unwrap();
  assert_eq!((r[0].tag, r[1].tag), (0, 1));
  let update = Command::Update(e, |edit, n| {
    assert_eq!(edit.remove::<X>()?.0, n);
    edit.remove::<Y>()?;
    Ok(())
  }, 42);
  for (tag, cmd) in [update, update, Command::Despawn(e), update].into_iter().enumerate() {
    enqueue(&queue, tag, Op::Apply(cmd));
    step();
  }
  let r = reports();
  assert_eq!(r[0].result, Err(Error::Unregistered));
  assert_eq!(r[1].result, Err(Error::Missing));
  assert_eq!(r[2].result, Ok(Some(e)));
  assert_eq!(r[3].result, Err(Error::Stale));
  assert_eq!(r[3].stats.failures, 4);
}

#[test]
fn structural_changes_are_batched_after_all_systems_and_recover_from_full() {
  let mut x = Store::<X>::default();
  let mut w = World::new().unwrap();
  w.register(&mut x).unwrap();
  for _ in 0..DEFERRED + 1 {
    let e = w.spawn().unwrap();
    w.insert(e, X::default()).unwrap();
  }
  let q = w.query::<X>().unwrap();
  w.add_system(q, |row, commands| {
    row.get_mut::<X>()?.0 += 1;
    commands.push(Command::Despawn(row.entity()))
  }).unwrap();
  w.add_system(q, |row, _| {
    assert!(row.get::<X>()?.0 > 0);
    Ok(())
  }).unwrap();
  let queue = Mpsc::new();
  let mut step = runner::dispatcher(w, queue.receiver().unwrap());
  for tag in 0..3 { enqueue(&queue, tag, Op::Tick); }
  for _ in 0..7 {
    assert_eq!(step(), Step::Yield);
    assert_eq!(queue.stats().received, 1);
    assert!(reports().is_empty());
  }
  step();
  let r = reports();
  assert_eq!(r[0].result, Err(Error::CommandsFull));
  assert_eq!((r[0].stats.turns, r[0].stats.matches, r[0].stats.live), (8, 34, 1));
  for _ in 0..5 { step(); }
  let r = reports();
  assert_eq!(r.len(), 2);
  assert_eq!((r[0].result, r[0].stats.live), (Ok(None), 0));
  assert_eq!((r[1].stats.ticks, r[1].stats.turns), (3, 13));
  assert_eq!(step(), Step::Wait);
}

#[test]
fn stress_concurrent_producers_preserve_ownership_order_and_idle_recovery() {
  assert!(size_of::<Request>() <= 64);
  const COUNT: usize = 2000;
  let queue = Mpsc::new();
  let mut step = runner::dispatcher(World::new().unwrap(), queue.receiver().unwrap());
  assert_eq!(step(), Step::Wait);
  for i in 0..QUEUED { enqueue(&queue, i, Op::Tick); }
  let rejected = queue.try_send(Request { tag: usize::MAX, op: Op::Tick, complete: record }).err().unwrap();
  assert_eq!(rejected.tag, usize::MAX);
  let deadline = Instant::now() + Duration::from_secs(10);
  std::thread::scope(|scope| {
    for core in 0..3 {
      let tx = &queue;
      scope.spawn(move || {
        for i in 0..COUNT {
          let mut request = Request { tag: QUEUED + core * COUNT + i, op: Op::Tick, complete: record };
          while let Err(retained) = tx.try_send(request) {
            assert!(Instant::now() < deadline);
            request = retained;
            std::thread::yield_now();
          }
        }
      });
    }
    while queue.stats().received < QUEUED + 3 * COUNT {
      assert!(Instant::now() < deadline);
      if step() == Step::Wait { std::thread::yield_now(); }
    }
  });
  assert_eq!(step(), Step::Wait);
  let results = reports();
  let mut next = [0; 3];
  for (i, r) in results.iter().enumerate() {
    assert_eq!(r.result, Ok(None));
    assert_eq!(r.stats.ticks, i + 1);
    if i < QUEUED { assert_eq!(r.tag, i); continue; }
    let n = r.tag - QUEUED;
    assert_eq!(next[n / COUNT], n % COUNT);
    next[n / COUNT] += 1;
  }
  assert_eq!(next, [COUNT; 3]);
}
