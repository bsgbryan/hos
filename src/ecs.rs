// SPDX-License-Identifier: MIT OR Apache-2.0

//! A headless, single-owner entity/component runtime. Compose a `World` from
//! borrowed `Store`s, create typed queries and register systems in execution
//! order. Move it into `task` at boot. Workers send values, never world borrows.
//! No automatic clock: a `Tick` is one explicitly requested simulation step.
//!
//! For a new boot schema, create the stores before the world in `runtime::run`,
//! register them by mutable reference, then use `query`, `and` and `add_system`
//! before handing the world to the dispatcher. See `runtime/ecs_test.rs` for
//! a position/velocity example. A store reserves `128 * size_of::<T>()` bytes
//! for values plus two byte-index arrays and a length; budget stack space
//! accordingly. The default empty world allocates no component arrays.
//!
//! Dense arrays make the smallest required store the iteration driver. Removing
//! a component swaps its last row into the hole, so order is deterministic for
//! a given command stream, not sorted by ID. Equal-size ties use the lowest
//! component ID. Concurrent producers are ordered by FIFO acceptance.
//!
//! System callbacks may change values immediately. Structural changes go into
//! `Commands` and become visible only after every system finishes. Callbacks,
//! initializers and completions must be bounded, nonblocking foreground work.

use core::{any::Any, sync::atomic::{AtomicU32, Ordering::Relaxed}};

#[path = "ecs/runner.rs"]
mod runner;
pub use runner::*;
#[cfg(test)]
#[path = "ecs/tests.rs"]
mod tests;

/// Maximum simultaneously live entities in a world.
pub const ENTITIES: usize = 128;
/// Number of component IDs; each registered column has one row per possible entity.
pub const COMPONENTS: usize = 8;
/// Maximum ordered systems per world.
pub const SYSTEMS: usize = 8;

// A free bit names one slot and a membership bit names one column.
const _: () = assert!(ENTITIES == u128::BITS as usize && COMPONENTS == u8::BITS as usize);

/// Registration, access and capacity failures. No ID ever wraps into reuse.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
  /// All boot-local world identities have been issued.
  WorldsExhausted,
  /// No free entity slots, including any retired on generation exhaustion.
  EntitiesFull,
  /// Dead, recycled or foreign entity.
  Stale,
  /// Component ID outside the supported range.
  InvalidId,
  /// Another type or store already owns this ID.
  DuplicateId,
  /// Unregistered type, including a different type claiming a registered ID.
  Unregistered,
  /// Entity does not have this component.
  Missing,
  /// A query belongs to a different world.
  ForeignQuery,
  /// No remaining system slots.
  SystemsFull,
  /// No space for another deferred operation this tick.
  CommandsFull,
}

/// Opaque boot-local identity. Do not persist across reboots.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Entity {
  world: u32,
  generation: u32,
  slot: u8,
}

/// Explicit schema. IDs select columns, but Rust type identity is checked too.
/// Store small values or handles, not references to worker-owned memory.
pub trait Component: Copy + Default + 'static {
  /// Unique in this world, in `0..COMPONENTS`.
  const ID: usize;
}

/// Inline sparse set. Only the dense prefix is live. No heap or unsafe casts.
pub struct Store<T: Component> {
  values: [T; ENTITIES],
  dense: [u8; ENTITIES],
  sparse: [u8; ENTITIES],
  len: usize,
}

impl<T: Component> Default for Store<T> {
  fn default() -> Self {
    Self { values: [T::default(); ENTITIES], dense: [0; ENTITIES], sparse: [0; ENTITIES], len: 0 }
  }
}

trait Column: Any {
  fn slots(&self) -> &[u8];
  fn erase(&mut self, slot: usize);
}

impl<T: Component> Column for Store<T> {
  fn slots(&self) -> &[u8] { &self.dense[..self.len] }

  // The world membership mask establishes presence before every sparse lookup.
  fn erase(&mut self, slot: usize) {
    let index = self.sparse[slot] as usize;
    self.len -= 1;
    self.values[index] = self.values[self.len];
    let moved = self.dense[self.len];
    self.dense[index] = moved;
    self.sparse[moved as usize] = index as u8;
  }
}

/// A world-bound intersection of one or more registered components.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Query { world: u32, mask: u8 }

/// Cumulative work counters saturate instead of wrapping. Insertion and removal
/// count individual dense rows, including cleanup and failed-spawn rollback.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Stats {
  /// Currently allocated entities.
  pub live: usize,
  /// Exhausted slots that cannot be recycled safely.
  pub retired: usize,
  /// New component rows (not value updates).
  pub inserts: usize,
  /// Component rows reclaimed.
  pub removals: usize,
  /// Dense candidates tested across all queries.
  pub candidates: usize,
  /// Rows delivered to systems.
  pub matches: usize,
  /// Completed ticks, including ticks with reported errors.
  pub ticks: usize,
  /// Scheduler turns doing ECS work, excluding idle probes.
  pub turns: usize,
  /// Failed system callbacks and structural operations.
  pub failures: usize,
}

/// Sole owner of entity lifetimes and exclusive borrower of registered stores.
/// The erased columns deliberately do not implement Send or Sync.
pub struct World<'a> {
  id: u32,
  free: u128,
  generations: [u32; ENTITIES],
  masks: [u8; ENTITIES],
  columns: [Option<&'a mut dyn Column>; COMPONENTS],
  systems: [Option<(Query, System)>; SYSTEMS],
  count: usize,
  stats: Stats,
}

impl<'a> World<'a> {
  /// Create an empty world. Slot reuse remains local to this identity.
  pub fn new() -> Result<Self, Error> {
    static NEXT: AtomicU32 = AtomicU32::new(1);
    let id = NEXT.try_update(Relaxed, Relaxed, |id| id.checked_add(1))
      .map_err(|_| Error::WorldsExhausted)?;
    Ok(Self {
      id, free: u128::MAX, generations: [1; ENTITIES], masks: [0; ENTITIES],
      columns: [const { None }; COMPONENTS], systems: [None; SYSTEMS], count: 0, stats: Stats::default(),
    })
  }

  /// Borrow an empty column, discarding any previous world's dense prefix.
  pub fn register<T: Component>(&mut self, store: &'a mut Store<T>) -> Result<(), Error> {
    let column = self.columns.get_mut(T::ID).ok_or(Error::InvalidId)?;
    if column.is_some() { return Err(Error::DuplicateId); }
    store.len = 0;
    *column = Some(store);
    Ok(())
  }

  /// Current occupancy and cumulative work.
  pub fn stats(&self) -> Stats { self.stats }

  fn entity(&self, slot: u8) -> Entity {
    Entity { world: self.id, generation: self.generations[slot as usize], slot }
  }

  fn validate(&self, e: Entity) -> Result<usize, Error> {
    let i = e.slot as usize;
    if e.world != self.id || self.free & (1 << i) != 0 || self.generations[i] != e.generation {
      return Err(Error::Stale);
    }
    Ok(i)
  }

  /// Allocate the lowest available slot in constant time.
  pub fn spawn(&mut self) -> Result<Entity, Error> {
    if self.free == 0 { return Err(Error::EntitiesFull); }
    let slot = self.free.trailing_zeros() as u8;
    self.free &= self.free - 1;
    self.stats.live += 1;
    Ok(self.entity(slot))
  }

  /// Reclaim all components and invalidate the handle. Never wrap generation.
  pub fn despawn(&mut self, e: Entity) -> Result<(), Error> {
    let i = self.validate(e)?;
    let mut mask = core::mem::take(&mut self.masks[i]);
    while mask != 0 {
      let column = mask.trailing_zeros() as usize;
      self.columns[column].as_mut().unwrap().erase(i);
      self.stats.removals = self.stats.removals.saturating_add(1);
      mask &= mask - 1;
    }
    self.stats.live -= 1;
    if let Some(next) = self.generations[i].checked_add(1) {
      self.generations[i] = next;
      self.free |= 1 << i;
    } else {
      self.generations[i] = 0;
      self.stats.retired += 1;
    }
    Ok(())
  }

  fn store<T: Component>(&self) -> Result<&Store<T>, Error> {
    let col = self.columns.get(T::ID).ok_or(Error::InvalidId)?.as_deref().ok_or(Error::Unregistered)?;
    (col as &dyn Any).downcast_ref().ok_or(Error::Unregistered)
  }

  fn store_mut<T: Component>(&mut self) -> Result<&mut Store<T>, Error> {
    let col = self.columns.get_mut(T::ID).ok_or(Error::InvalidId)?.as_deref_mut().ok_or(Error::Unregistered)?;
    (col as &mut dyn Any).downcast_mut().ok_or(Error::Unregistered)
  }

  /// Insert or replace a component, returning the previous value if present.
  pub fn insert<T: Component>(&mut self, e: Entity, value: T) -> Result<Option<T>, Error> {
    let i = self.validate(e)?;
    let mask = self.masks[i];
    let store = self.store_mut::<T>()?;
    if mask & (1 << T::ID) != 0 {
      let index = store.sparse[i] as usize;
      return Ok(Some(core::mem::replace(&mut store.values[index], value)));
    }
    store.sparse[i] = store.len as u8;
    store.dense[store.len] = e.slot;
    store.values[store.len] = value;
    store.len += 1;
    self.masks[i] |= 1 << T::ID;
    self.stats.inserts = self.stats.inserts.saturating_add(1);
    Ok(None)
  }

  /// Read a component after checking both identity and membership.
  pub fn get<T: Component>(&self, e: Entity) -> Result<&T, Error> {
    let i = self.validate(e)?;
    let store = self.store::<T>()?;
    if self.masks[i] & (1 << T::ID) == 0 { return Err(Error::Missing); }
    Ok(&store.values[store.sparse[i] as usize])
  }

  /// Mutate an existing value without changing membership.
  pub fn get_mut<T: Component>(&mut self, e: Entity) -> Result<&mut T, Error> {
    let i = self.validate(e)?;
    let mask = self.masks[i];
    let store = self.store_mut::<T>()?;
    if mask & (1 << T::ID) == 0 { return Err(Error::Missing); }
    Ok(&mut store.values[store.sparse[i] as usize])
  }

  /// Remove and return one component in constant time.
  pub fn remove<T: Component>(&mut self, e: Entity) -> Result<T, Error> {
    let value = *self.get::<T>(e)?;
    let i = e.slot as usize;
    self.columns[T::ID].as_mut().unwrap().erase(i);
    self.masks[i] &= !(1 << T::ID);
    self.stats.removals = self.stats.removals.saturating_add(1);
    Ok(value)
  }

  /// Match all entities carrying T.
  pub fn query<T: Component>(&self) -> Result<Query, Error> {
    self.store::<T>()?;
    Ok(Query { world: self.id, mask: 1 << T::ID })
  }

  /// Require another type; repeating a requirement is idempotent.
  pub fn and<T: Component>(&self, query: Query) -> Result<Query, Error> {
    if query.world != self.id { return Err(Error::ForeignQuery); }
    Ok(Query { world: self.id, mask: query.mask | self.query::<T>()?.mask })
  }

  fn driver(&self, query: Query) -> usize {
    (0..COMPONENTS).filter(|id| query.mask & (1 << id) != 0)
      .min_by_key(|&id| self.columns[id].as_ref().unwrap().slots().len()).unwrap()
  }

  /// Iterate matching identities without allocation or mutation. Direct reads
  /// do not contribute to the scheduler's candidate and match counters.
  pub fn matching(&self, query: Query) -> Result<impl Iterator<Item = Entity> + '_, Error> {
    if query.world != self.id { return Err(Error::ForeignQuery); }
    let slots = self.columns[self.driver(query)].as_ref().unwrap().slots();
    Ok(slots.iter().copied()
      .filter(move |&slot| self.masks[slot as usize] & query.mask == query.mask)
      .map(|slot| self.entity(slot)))
  }

  /// Append a system to the deterministic schedule.
  pub fn add_system(&mut self, query: Query, run: System) -> Result<(), Error> {
    if query.world != self.id { return Err(Error::ForeignQuery); }
    let slot = self.systems.get_mut(self.count).ok_or(Error::SystemsFull)?;
    *slot = Some((query, run));
    self.count += 1;
    Ok(())
  }
}
