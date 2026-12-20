// SPDX-License-Identifier: MIT OR Apache-2.0

use super::{Component, Entity, Error, Stats, World};
use crate::channel::mpsc::Receiver;
#[cfg(not(test))]
use crate::{channel::Mpsc, runtime::scheduler::Step};
#[cfg(test)]
use crate::scheduler::Step;

/// Maximum candidate rows or deferred operations per foreground turn.
pub const BATCH: usize = 8;
/// Maximum structural changes buffered across all systems in a tick.
pub const DEFERRED: usize = 16;
/// Number of waiting requests, excluding the active tick.
pub const QUEUED: usize = 16;

/// A single matching entity. No structural access is available while iterating.
pub struct Row<'r, 'w> {
  world: &'r mut World<'w>,
  entity: Entity,
}

impl Row<'_, '_> {
  /// Identity for later commands.
  pub fn entity(&self) -> Entity { self.entity }
  /// Read a required or optional component on this entity.
  pub fn get<T: Component>(&self) -> Result<&T, Error> { self.world.get(self.entity) }
  /// Mutate this entity only. Rust prevents overlapping mutable borrows.
  pub fn get_mut<T: Component>(&mut self) -> Result<&mut T, Error> { self.world.get_mut(self.entity) }
}

/// Restricted structural access to the target of one command.
pub struct Edit<'r, 'w>(Row<'r, 'w>);

impl Edit<'_, '_> {
  /// Attach or overwrite a component.
  pub fn insert<T: Component>(&mut self, value: T) -> Result<Option<T>, Error> {
    self.0.world.insert(self.0.entity, value)
  }
  /// Detach one component.
  pub fn remove<T: Component>(&mut self) -> Result<T, Error> { self.0.world.remove(self.0.entity) }
}

/// Runs once per match. Return an error to record it, not to roll back earlier work.
pub type System = fn(&mut Row<'_, '_>, &mut Commands) -> Result<(), Error>;
/// Short owner-core edit with one caller-supplied word of input.
pub type Change = fn(&mut Edit<'_, '_>, usize) -> Result<(), Error>;

/// A value-only change, safe to transfer from a worker without sharing the world.
#[derive(Clone, Copy)]
pub enum Command {
  /// Allocate and initialize. Failure removes the partially built entity.
  Spawn(Change, usize),
  /// Edit an existing entity. Successful edits before an error remain in effect.
  Update(Entity, Change, usize),
  /// Destroy an entity and every attached component.
  Despawn(Entity),
}

impl Command {
  fn apply(self, world: &mut World<'_>) -> Result<Entity, Error> {
    match self {
      Self::Spawn(init, input) => {
        let entity = world.spawn()?;
        if let Err(error) = init(&mut Edit(Row { world, entity }), input) {
          world.despawn(entity)?;
          return Err(error);
        }
        Ok(entity)
      }
      Self::Update(entity, change, input) => {
        world.validate(entity)?;
        change(&mut Edit(Row { world, entity }), input)?;
        Ok(entity)
      }
      Self::Despawn(entity) => { world.despawn(entity)?; Ok(entity) }
    }
  }
}

/// Tick-local FIFO. Commands are copied, never executed inside a query.
pub struct Commands {
  slots: [Option<Command>; DEFERRED],
  len: usize,
}

impl Commands {
  /// Queue a change or return `CommandsFull` without disturbing accepted changes.
  pub fn push(&mut self, command: Command) -> Result<(), Error> {
    let slot = self.slots.get_mut(self.len).ok_or(Error::CommandsFull)?;
    *slot = Some(command);
    self.len += 1;
    Ok(())
  }
}

/// Work accepted from any core. Requests cannot interleave with an active tick.
#[derive(Clone, Copy)]
pub enum Op {
  /// Execute a single structural change between ticks.
  Apply(Command),
  /// Run all systems in order, then commit their queued changes in FIFO order.
  Tick,
}

/// One completion per accepted request, on core zero outside the FIFO lock.
pub struct Request {
  /// Correlation value returned unchanged.
  pub tag: usize,
  /// Work to schedule.
  pub op: Op,
  /// Bounded foreground callback, permitted to submit more work.
  pub complete: fn(Report),
}

/// A tick continues after individual errors and reports the first; `stats`
/// includes all reported failures. Earlier successful effects are retained.
pub struct Report {
  /// Original request tag.
  pub tag: usize,
  /// Affected ID for a command (stale after destruction), or None for a tick.
  pub result: Result<Option<Entity>, Error>,
  /// Cumulative owner-side counters after this operation.
  pub stats: Stats,
}

#[cfg(not(test))]
static QUEUE: Mpsc<Request, QUEUED> = Mpsc::new();

/// Submit after SMP startup. A full FIFO returns ownership without a callback.
#[cfg(not(test))]
pub fn submit(request: Request) -> Result<(), Request> {
  QUEUE.send_and_notify(request, crate::runtime::notify_ecs)
}

/// Cross-core contention, occupancy and rejection counters.
#[cfg(not(test))]
pub fn queue_stats() -> crate::channel::Stats { QUEUE.stats() }

struct Tick {
  system: usize,
  cursor: usize,
  changes: Commands,
  first: Option<Error>,
}

impl Tick {
  fn new() -> Self {
    Self { system: 0, cursor: 0, changes: Commands { slots: [None; DEFERRED], len: 0 }, first: None }
  }

  fn record(&mut self, stats: &mut Stats, result: Result<(), Error>) {
    if let Err(error) = result {
      stats.failures = stats.failures.saturating_add(1);
      self.first.get_or_insert(error);
    }
  }

  // No structural changes until the last query finishes. Dense indices and
  // driver lengths therefore remain stable across scheduler yields.
  fn step(&mut self, world: &mut World<'_>) -> bool {
    if self.system < world.count {
      let (query, run) = world.systems[self.system].unwrap();
      let driver = world.driver(query);
      let len = world.columns[driver].as_ref().unwrap().slots().len();
      let end = len.min(self.cursor + BATCH);
      for i in self.cursor..end {
        let slot = world.columns[driver].as_ref().unwrap().slots()[i];
        world.stats.candidates = world.stats.candidates.saturating_add(1);
        if world.masks[slot as usize] & query.mask != query.mask { continue; }
        world.stats.matches = world.stats.matches.saturating_add(1);
        let entity = world.entity(slot);
        let result = run(&mut Row { world, entity }, &mut self.changes);
        self.record(&mut world.stats, result);
      }
      self.cursor = end;
      if end == len { self.system += 1; self.cursor = 0; }
      return self.system == world.count && self.changes.len == 0;
    }
    let end = self.changes.len.min(self.cursor + BATCH);
    for i in self.cursor..end {
      let result = self.changes.slots[i].take().unwrap().apply(world);
      self.record(&mut world.stats, result.map(|_| ()));
    }
    self.cursor = end;
    end == self.changes.len
  }
}

#[cfg(not(test))]
pub(crate) fn task(world: World<'_>) -> impl FnMut() -> Step {
  dispatcher(world, QUEUE.receiver().expect("duplicate ECS task"))
}

pub(super) fn dispatcher(mut world: World<'_>, mut requests: Receiver<'_, Request, QUEUED>)
  -> impl FnMut() -> Step
{
  let mut active = None;
  let mut tick = Tick::new();
  move || {
    let Some(request) = active.take().or_else(|| requests.try_recv()) else { return Step::Wait };
    world.stats.turns = world.stats.turns.saturating_add(1);
    let result = match request.op {
      Op::Apply(command) => {
        let result = command.apply(&mut world);
        if result.is_err() { world.stats.failures = world.stats.failures.saturating_add(1); }
        result.map(Some)
      }
      Op::Tick => {
        if !tick.step(&mut world) {
          active = Some(request);
          return Step::Yield;
        }
        world.stats.ticks = world.stats.ticks.saturating_add(1);
        let result = tick.first.map_or(Ok(None), Err);
        tick = Tick::new();
        result
      }
    };
    (request.complete)(Report { tag: request.tag, result, stats: world.stats });
    Step::Yield
  }
}
