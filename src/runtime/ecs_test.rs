// SPDX-License-Identifier: MIT OR Apache-2.0

//! Deterministic headless movement on core zero with three concurrent tick producers.

use crate::{
  ecs::{self, Command, Commands, Component, Edit, Error, Op, Report, Request, Row, Store, World},
  exception::asynchronous::Local, interrupt::LocalIrq, smp, time::time_manager,
};
use core::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};

const ROWS: usize = 24;
const PER_WORKER: usize = 128;
const TICKS: usize = ecs::QUEUED - 1 + 3 * PER_WORKER;
static MOVES: AtomicUsize = AtomicUsize::new(0);
static CHECKS: AtomicUsize = AtomicUsize::new(0);
static RECEIVED: AtomicUsize = AtomicUsize::new(0);
static NEXT: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];
static START: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Default)]
struct Position(usize);
impl Component for Position { const ID: usize = 0; }
#[derive(Clone, Copy, Default)]
struct Velocity(usize);
impl Component for Velocity { const ID: usize = 1; }

#[derive(Default)]
pub(super) struct Stores {
  positions: Store<Position>,
  velocities: Store<Velocity>,
}

fn replacement(edit: &mut Edit, seed: usize) -> Result<(), Error> {
  edit.insert(Position(seed))?;
  edit.insert(Velocity(1))?;
  Ok(())
}

fn integrate(row: &mut Row, changes: &mut Commands) -> Result<(), Error> {
  let i = MOVES.fetch_add(1, Relaxed);
  let velocity = row.get::<Velocity>()?.0;
  row.get_mut::<Position>()?.0 += velocity;
  if i == 0 {
    changes.push(Command::Despawn(row.entity()))?;
    changes.push(Command::Spawn(replacement, 1))?;
  }
  Ok(())
}

fn verify(row: &mut Row, _: &mut Commands) -> Result<(), Error> {
  let tick = CHECKS.fetch_add(1, Relaxed) / ROWS + 1;
  assert_eq!(MOVES.load(Relaxed), tick * ROWS);
  assert_eq!(row.get::<Position>()?.0, tick);
  Ok(())
}

pub(super) fn start(stores: &mut Stores) -> World<'_> {
  let mut world = World::new().unwrap();
  world.register(&mut stores.positions).unwrap();
  world.register(&mut stores.velocities).unwrap();
  let moving = world.and::<Velocity>(world.query::<Position>().unwrap()).unwrap();
  world.add_system(moving, integrate).unwrap();
  world.add_system(moving, verify).unwrap();
  for _ in 0..ROWS {
    let e = world.spawn().unwrap();
    world.insert(e, Position(0)).unwrap();
    world.insert(e, Velocity(1)).unwrap();
  }
  let first = world.matching(moving).unwrap().next().unwrap();
  for tag in 0..ecs::QUEUED {
    let op = if tag == 1 { Op::Apply(Command::Despawn(first)) } else { Op::Tick };
    assert!(ecs::submit(Request { tag, op, complete }).is_ok());
  }
  let rejected = ecs::submit(Request { tag: usize::MAX, op: Op::Tick, complete }).err().unwrap();
  assert_eq!(rejected.tag, usize::MAX);
  assert_eq!(ecs::queue_stats().rejected, 1);
  START.store(time_manager().now(), Relaxed);
  world
}

fn produce(core: usize, seq: usize) -> Option<usize> {
  let tag = ecs::QUEUED + (core - 1) * PER_WORKER + seq;
  if ecs::submit(Request { tag, op: Op::Tick, complete }).is_err() { return Some(seq); }
  (seq + 1 < PER_WORKER).then_some(seq + 1)
}

fn complete(report: Report) {
  assert_eq!(smp::current_core(), 0);
  assert!(!Local.masked());
  let i = RECEIVED.fetch_add(1, Relaxed);
  if i < ecs::QUEUED { assert_eq!(report.tag, i); }
  else {
    let n = report.tag - ecs::QUEUED;
    assert_eq!(NEXT[n / PER_WORKER].fetch_add(1, Relaxed), n % PER_WORKER);
  }
  if i == 1 { assert_eq!(report.result, Err(Error::Stale)); }
  else { assert_eq!(report.result, Ok(None)); }
  let s = report.stats;
  assert_eq!(s.live, ROWS);
  assert_eq!(s.ticks, if i == 0 { 1 } else { i });
  assert_eq!(s.matches, 2 * ROWS * s.ticks);
  assert_eq!(s.turns, 2 * (ROWS / ecs::BATCH) * s.ticks + 1 + usize::from(i > 0));
  if i + 1 == ecs::QUEUED {
    crate::info!("ECS: deferred replacement, stale ID and full queue verified");
    for core in 1..=3 { smp::submit(core, produce, 0).unwrap(); }
  }
  if i == TICKS {
    let q = ecs::queue_stats();
    assert_eq!((q.sent, q.received, q.current), (TICKS + 1, TICKS + 1, 0));
    assert_eq!((s.inserts, s.removals, s.failures), (2 * ROWS + 2, 2, 1));
    assert_eq!(s.candidates, s.matches);
    let elapsed = time_manager().now().wrapping_sub(START.load(Relaxed));
    crate::info!("ECS: {} ticks, {} matches, {} turns, {} counter ticks", s.ticks, s.matches, s.turns, elapsed);
  }
}
