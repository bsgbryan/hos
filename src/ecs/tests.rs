// SPDX-License-Identifier: MIT OR Apache-2.0

use super::*;
use crate::{channel::Mpsc, scheduler::Step};
use std::{cell::RefCell, time::{Duration, Instant}};

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
struct Number<const ID: usize>(usize);
impl<const ID: usize> Component for Number<ID> { const ID: usize = ID; }
type X = Number<0>;
type Y = Number<7>;

#[derive(Clone, Copy, Default)]
struct Impostor;
impl Component for Impostor { const ID: usize = 0; }

thread_local! {
  static REPORTS: RefCell<Vec<Report>> = const { RefCell::new(Vec::new()) };
}
fn record(report: Report) { REPORTS.with_borrow_mut(|v| v.push(report)); }
fn reports() -> Vec<Report> { REPORTS.take() }
fn enqueue(q: &Mpsc<Request, QUEUED>, tag: usize, op: Op) {
  assert!(q.try_send(Request { tag, op, complete: record }).is_ok());
}
fn noop(_: &mut Row, _: &mut Commands) -> Result<(), Error> { Ok(()) }

#[test]
fn schema_diagnostics_and_world_isolation() {
  let mut x = Store::<X>::default();
  let mut collision = Store::<Impostor>::default();
  let mut invalid = Store::<Number<COMPONENTS>>::default();
  let mut a = World::new().unwrap();
  let mut b = World::new().unwrap();
  let e = a.spawn().unwrap();
  let other = b.spawn().unwrap();
  assert_eq!(a.register(&mut invalid), Err(Error::InvalidId));
  assert_eq!(a.query::<Number<COMPONENTS>>(), Err(Error::InvalidId));
  assert_eq!(a.get::<X>(e), Err(Error::Unregistered));
  a.register(&mut x).unwrap();
  assert_eq!(a.register(&mut collision), Err(Error::DuplicateId));
  assert_eq!(a.query::<Impostor>(), Err(Error::Unregistered));
  assert!(matches!(a.insert(e, Impostor), Err(Error::Unregistered)));
  assert_eq!(a.get_mut::<X>(e), Err(Error::Missing));
  assert_eq!(a.remove::<X>(e), Err(Error::Missing));
  assert_eq!(a.get::<X>(other), Err(Error::Stale));
  assert_eq!(b.despawn(e), Err(Error::Stale));
  let query = a.query::<X>().unwrap();
  assert_eq!(a.and::<X>(query), Ok(query));
  assert_eq!(b.and::<X>(query), Err(Error::ForeignQuery));
  assert!(matches!(b.matching(query), Err(Error::ForeignQuery)));
  assert_eq!(b.add_system(query, noop), Err(Error::ForeignQuery));
  for _ in 0..SYSTEMS { a.add_system(query, noop).unwrap(); }
  assert_eq!(a.add_system(query, noop), Err(Error::SystemsFull));
  assert_eq!(a.stats().live, 1);
}

#[test]
fn slot_recycling_retirement_and_store_reuse() {
  let mut x = Store::<X>::default();
  {
    let mut w = World::new().unwrap();
    w.register(&mut x).unwrap();
    w.generations[0] = u32::MAX;
    let retired = w.spawn().unwrap();
    w.insert(retired, X::default()).unwrap();
    w.despawn(retired).unwrap();
    assert_eq!(w.despawn(retired), Err(Error::Stale));
    assert_eq!(w.stats().retired, 1);
    let old = w.spawn().unwrap();
    assert_eq!(old.slot, 1);
    w.insert(old, Number::<0>(42)).unwrap();
    w.despawn(old).unwrap();
    let fresh = w.spawn().unwrap();
    assert_ne!(fresh, old);
    assert_eq!(fresh.slot, old.slot);
    assert_eq!(w.get::<X>(fresh), Err(Error::Missing));
    assert_eq!(w.insert(old, X::default()), Err(Error::Stale));
    assert_eq!(w.get_mut::<X>(old), Err(Error::Stale));
    assert_eq!(w.remove::<X>(old), Err(Error::Stale));
    w.insert(fresh, X::default()).unwrap();
    for _ in 2..ENTITIES { w.spawn().unwrap(); }
    assert_eq!(w.spawn(), Err(Error::EntitiesFull));
    assert_eq!(w.stats().live, ENTITIES - 1);
  }
  let mut next = World::new().unwrap();
  next.register(&mut x).unwrap();
  assert_eq!(next.matching(next.query::<X>().unwrap()).unwrap().count(), 0);
}

#[test]
fn dense_swap_remove_and_smallest_store_intersection() {
  let (mut x, mut y) = (Store::<X>::default(), Store::<Y>::default());
  let mut w = World::new().unwrap();
  w.register(&mut x).unwrap();
  w.register(&mut y).unwrap();
  let ids: Vec<_> = (0..ENTITIES).map(|n| {
    let e = w.spawn().unwrap();
    w.insert(e, Number::<0>(n)).unwrap();
    e
  }).collect();
  for i in [6, 2, 4] { w.insert(ids[i], Number::<7>(i)).unwrap(); }
  assert_eq!(w.insert(ids[2], Number::<7>(99)), Ok(Some(Number::<7>(2))));
  assert_eq!(w.remove::<X>(ids[2]), Ok(Number::<0>(2)));
  let q = w.and::<Y>(w.query::<X>().unwrap()).unwrap();
  assert_eq!(w.matching(q).unwrap().collect::<Vec<_>>(), [ids[6], ids[4]]);
  assert_eq!(w.get::<X>(ids[127]).unwrap().0, 127);
  w.despawn(ids[6]).unwrap();
  assert_eq!(w.matching(q).unwrap().collect::<Vec<_>>(), [ids[4]]);
  assert_eq!(w.get::<Y>(ids[4]).unwrap().0, 4);
  assert_eq!(w.get::<Y>(ids[2]).unwrap().0, 99);
  assert_eq!((w.stats().inserts, w.stats().removals), (131, 3));
  w.add_system(q, noop).unwrap();
  let queue = Mpsc::new();
  let mut step = runner::dispatcher(w, queue.receiver().unwrap());
  enqueue(&queue, 4, Op::Tick);
  assert_eq!(step(), Step::Yield);
  let stats = reports()[0].stats;
  assert_eq!((stats.candidates, stats.matches, stats.turns), (2, 1, 1));
  assert_eq!(step(), Step::Wait);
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
  assert_eq!(e.generation, 2);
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
fn deferred_fifo_rejects_stale_edits_after_slot_reuse_and_continues() {
  let mut x = Store::<X>::default();
  let mut w = World::new().unwrap();
  w.register(&mut x).unwrap();
  let old = w.spawn().unwrap();
  w.insert(old, X::default()).unwrap();
  let q = w.query::<X>().unwrap();
  w.add_system(q, |row, changes| {
    if row.get::<X>()?.0 == 0 {
      changes.push(Command::Despawn(row.entity()))?;
      changes.push(Command::Spawn(init, 1))?;
      changes.push(Command::Update(row.entity(), init, 99))?;
      changes.push(Command::Spawn(init, 2))?;
    } else {
      assert!(matches!(row.get::<X>()?.0, 1 | 2));
    }
    Ok(())
  }).unwrap();
  let queue = Mpsc::new();
  let mut step = runner::dispatcher(w, queue.receiver().unwrap());
  enqueue(&queue, 1, Op::Tick);
  enqueue(&queue, 2, Op::Tick);
  for _ in 0..3 { assert_eq!(step(), Step::Yield); }
  let r = reports();
  assert_eq!((r[0].result, r[0].stats.live, r[0].stats.matches), (Err(Error::Stale), 2, 1));
  assert_eq!((r[1].result, r[1].stats.failures, r[1].stats.matches), (Ok(None), 1, 3));
  assert_eq!(step(), Step::Wait);
}

#[test]
fn stress_churn_matches_reference_and_preserves_dense_indices() {
  let mut x = Store::<X>::default();
  let mut w = World::new().unwrap();
  w.register(&mut x).unwrap();
  let q = w.query::<X>().unwrap();
  let mut seed = 721u32;
  let mut model = [None; ENTITIES];
  let mut ids: [_; ENTITIES] = core::array::from_fn(|_| w.spawn().unwrap());
  for i in 0..100_000 {
    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
    let n = (seed >> 25) as usize;
    let e = ids[n];
    match seed % 4 {
      0 => {
        w.despawn(e).unwrap();
        ids[n] = w.spawn().unwrap();
        assert_eq!(w.get::<X>(e), Err(Error::Stale));
        model[n] = None;
      }
      1 => assert_eq!(w.remove::<X>(e), model[n].take().ok_or(Error::Missing)),
      _ => assert_eq!(w.insert(e, Number::<0>(i)).unwrap(), model[n].replace(Number::<0>(i))),
    }
    if i % 100 == 0 {
      let mut seen = [None; ENTITIES];
      for id in w.matching(q).unwrap() {
        assert!(seen[id.slot as usize].replace(*w.get::<X>(id).unwrap()).is_none());
      }
      assert_eq!(seen, model);
    }
  }
}

#[test]
fn performance_full_world_budgets_and_saturating_counters() {
  assert!(size_of::<Store<X>>() <= 1296);
  assert!(size_of::<World>() <= 1280);
  assert!(size_of::<Request>() <= 64);
  let mut x = Store::<X>::default();
  let mut w = World::new().unwrap();
  w.register(&mut x).unwrap();
  let (mut inserts, mut queries, mut removals) = (Duration::ZERO, Duration::ZERO, Duration::ZERO);
  let query = w.query::<X>().unwrap();
  for _ in 0..100 {
    let ids: [_; ENTITIES] = core::array::from_fn(|_| w.spawn().unwrap());
    let start = Instant::now();
    for id in ids { w.insert(id, X::default()).unwrap(); }
    inserts += start.elapsed();
    let start = Instant::now();
    assert_eq!(w.matching(query).unwrap().count(), ENTITIES);
    queries += start.elapsed();
    let start = Instant::now();
    for id in ids { w.remove::<X>(id).unwrap(); }
    removals += start.elapsed();
    for id in ids { w.despawn(id).unwrap(); }
  }
  // Coarse regression guard for the unoptimized host binary, not a board latency goal.
  eprintln!("host ECS, 12,800 rows: insert {inserts:?}, query {queries:?}, remove {removals:?}");
  assert!(inserts + queries + removals < Duration::from_secs(1));
  assert_eq!((w.stats().inserts, w.stats().removals), (12800, 12800));
  w.stats.inserts = usize::MAX;
  w.stats.removals = usize::MAX;
  let e = w.spawn().unwrap();
  w.insert(e, X::default()).unwrap();
  w.despawn(e).unwrap();
  assert_eq!((w.stats().inserts, w.stats().removals), (usize::MAX, usize::MAX));
}

#[test]
fn stress_concurrent_producers_preserve_ownership_order_and_idle_recovery() {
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
