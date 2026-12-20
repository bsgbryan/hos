// SPDX-License-Identifier: MIT OR Apache-2.0

//! Fixed-step, headless simulation. This world belongs to one foreground task,
//! separate from the general ECS request queue: outside commands must not change
//! membership mid-step. Only logical state is saved, never entity IDs, pending
//! input or host time. Map, movement rules and initial positions are versioned
//! together. The player moves once per action; empty ticks apply zero velocity.

use crate::ecs::{self, Component, Entity, Store, World};

#[path = "sim/clock.rs"]
mod clock;
pub use clock::{Clock, HZ};
#[cfg(test)]
#[path = "sim/tests.rs"]
mod tests;

/// Signed fixed-point coordinates use 256 subunits per tile.
pub const UNIT: i32 = 256;
const SPEED: i32 = UNIT * 3 / 4;
const WIDTH: i32 = 32 * UNIT;
const HEIGHT: i32 = 24 * UNIT;
const SIZE: i32 = UNIT;
/// Maximum pending movements. A full queue rejects the newest action.
pub const INPUTS: usize = 16;
/// Maximum ticks retained in one recording. Overflow stops recording, not play.
pub const RECORD: usize = 512;
/// Canonical snapshot length in bytes.
pub const SAVE_SIZE: usize = 24;

/// Scheduling, input and persistence diagnostics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
  /// Pending action queue full.
  Full,
  /// The clock cannot represent another absolute deadline.
  Deadline,
  /// The simulation tick counter cannot advance.
  Ticks,
  /// Bad size, version, checksum or impossible player position.
  InvalidSave,
  /// The supplied recording ended before the current simulation state.
  Truncated,
}

/// Controller-independent movement applied for exactly one step.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Action {
  /// No movement.
  #[default]
  Idle,
  /// Negative Y.
  Up,
  /// Positive Y.
  Down,
  /// Negative X.
  Left,
  /// Positive X.
  Right,
  /// Use an adjacent object in the adventure world.
  #[cfg(any(feature = "adventure", test))]
  Interact,
}

/// Control events are distinct from recorded simulation actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Input {
  /// Start or resume without advancing time spent paused.
  Play,
  /// Disarm the clock and discard pending movements.
  Pause,
  /// Restore initial state, clear recording and stop.
  Reset,
  /// Enqueue one movement.
  Move(Action),
}

impl Input {
  /// Translate UART keys; unrelated bytes remain available to echo.
  pub fn key(c: char) -> Option<Self> {
    Some(match c {
      'g' => Self::Play, 'p' => Self::Pause, 'r' => Self::Reset,
      'w' => Self::Move(Action::Up), 's' => Self::Move(Action::Down),
      'a' => Self::Move(Action::Left), 'd' => Self::Move(Action::Right),
      _ => return None,
    })
  }
}

#[derive(Clone, Copy, Default)]
struct Body { x: i32, y: i32, width: i32, height: i32 }
impl Component for Body { const ID: usize = 0; }
#[derive(Clone, Copy, Default)]
struct Velocity(i32, i32);
impl Component for Velocity { const ID: usize = 1; }
#[derive(Clone, Copy, Default)]
struct Solid;
impl Component for Solid { const ID: usize = 2; }

impl Body {
  fn player(x: i32, y: i32) -> Self { Self { x, y, width: SIZE, height: SIZE } }

  fn overlaps(self, other: Self) -> bool {
    self.x < other.x + other.width && other.x < self.x + self.width &&
      self.y < other.y + other.height && other.y < self.y + self.height
  }
}

const WALLS: [Body; 2] = [
  Body { x: 6 * UNIT, y: UNIT, width: UNIT, height: 7 * UNIT },
  Body { x: 10 * UNIT, y: 12 * UNIT, width: 8 * UNIT, height: UNIT },
];

#[cfg(any(all(feature = "graphics", not(feature = "adventure")), test))]
pub(crate) fn wall(col: i32, row: i32) -> bool {
  let tile = Body::player(col * UNIT, row * UNIT);
  WALLS.iter().any(|wall| tile.overlaps(*wall))
}

/// Caller-owned component storage. Reuse after the previous game is dropped.
#[derive(Default)]
pub struct Stores {
  bodies: Store<Body>,
  velocities: Store<Velocity>,
  solids: Store<Solid>,
}

/// Complete logical state at a tick boundary. Velocity is recomputed from input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct State {
  /// Completed simulation ticks.
  pub ticks: u64,
  /// Player left edge in subunits.
  pub x: i32,
  /// Player top edge in subunits.
  pub y: i32,
}

const INITIAL: State = State { ticks: 0, x: 2 * UNIT, y: 2 * UNIT };

fn checksum(data: &[u8]) -> u32 {
  data.iter().fold(0x811c9dc5, |h, &b| (h ^ u32::from(b)).wrapping_mul(0x01000193))
}

impl State {
  /// Stable little-endian representation suitable for HOSFS `Write`.
  pub fn encode(self) -> [u8; SAVE_SIZE] {
    let mut out = [0; SAVE_SIZE];
    out[..4].copy_from_slice(b"SIM\x01");
    out[4..12].copy_from_slice(&self.ticks.to_le_bytes());
    out[12..16].copy_from_slice(&self.x.to_le_bytes());
    out[16..20].copy_from_slice(&self.y.to_le_bytes());
    let sum = checksum(&out[..20]);
    out[20..].copy_from_slice(&sum.to_le_bytes());
    out
  }

  /// Decode only a complete, valid snapshot for the current map version.
  pub fn decode(bytes: &[u8]) -> Result<Self, Error> {
    if bytes.len() != SAVE_SIZE || &bytes[..4] != b"SIM\x01" ||
      bytes[20..] != checksum(&bytes[..20]).to_le_bytes() { return Err(Error::InvalidSave); }
    let state = Self {
      ticks: u64::from_le_bytes(bytes[4..12].try_into().unwrap()),
      x: i32::from_le_bytes(bytes[12..16].try_into().unwrap()),
      y: i32::from_le_bytes(bytes[16..20].try_into().unwrap()),
    };
    state.validate()?;
    Ok(state)
  }

  fn validate(self) -> Result<(), Error> {
    if !(0..=WIDTH - SIZE).contains(&self.x) || !(0..=HEIGHT - SIZE).contains(&self.y) ||
       WALLS.iter().any(|&wall| Body::player(self.x, self.y).overlaps(wall)) {
      return Err(Error::InvalidSave);
    }
    Ok(())
  }

  /// Prepare a whole-file replacement. Caller submits the returned operation
  /// and retains the handle on queue rejection; no implicit mount or format.
  #[cfg(not(test))]
  pub fn save(self, mut file: crate::fs::File) -> crate::fs::Op {
    file.contents()[..SAVE_SIZE].copy_from_slice(&self.encode());
    crate::fs::Op::Write(file, SAVE_SIZE)
  }
}

/// Inputs consumed at logical tick boundaries, including idle ticks.
#[derive(Clone)]
pub struct Tape {
  start: State,
  actions: [Action; RECORD],
  len: usize,
  overflow: bool,
}

impl Tape {
  /// Return the initial state and exact action sequence, or flag missing history.
  pub fn replay(&self) -> Result<(State, &[Action]), Error> {
    if self.overflow { return Err(Error::Truncated); }
    Ok((self.start, &self.actions[..self.len]))
  }
}

/// Single-player simulation with static axis-aligned obstacles.
pub struct Game<'a> {
  world: World<'a>,
  player: Entity,
  walls: ecs::Query,
  ticks: u64,
  tape: Tape,
}

impl<'a> Game<'a> {
  /// Instantiate the fixed map without allocating from a heap.
  pub fn new(stores: &'a mut Stores) -> Result<Self, ecs::Error> {
    let mut world = World::new()?;
    world.register(&mut stores.bodies)?;
    world.register(&mut stores.velocities)?;
    world.register(&mut stores.solids)?;
    let walls = world.and::<Solid>(world.query::<Body>()?)?;
    let player = world.spawn()?;
    world.insert(player, Body::player(INITIAL.x, INITIAL.y))?;
    world.insert(player, Velocity::default())?;
    for wall in WALLS {
      let id = world.spawn()?;
      world.insert(id, wall)?;
      world.insert(id, Solid)?;
    }
    Ok(Self { world, player, walls, ticks: 0,
      tape: Tape { start: INITIAL, actions: [Action::Idle; RECORD], len: 0, overflow: false } })
  }

  /// Snapshot without timing or platform-specific identities.
  pub fn state(&self) -> State {
    let body = self.world.get::<Body>(self.player).unwrap();
    State { ticks: self.ticks, x: body.x, y: body.y }
  }

  /// Start a new recording at the supplied boundary. Invalid states do not mutate the world.
  pub fn restore(&mut self, state: State) -> Result<(), Error> {
    state.validate()?;
    *self.world.get_mut::<Body>(self.player).unwrap() = Body::player(state.x, state.y);
    *self.world.get_mut::<Velocity>(self.player).unwrap() = Velocity::default();
    self.ticks = state.ticks;
    self.tape.start = state;
    self.tape.len = 0;
    self.tape.overflow = false;
    Ok(())
  }

  /// Current recording. Clone it before restoring to replay in the same world.
  pub fn tape(&self) -> &Tape { &self.tape }

  /// Advance one fixed interval. Movement is cardinal; clamp to the nearest
  /// crossed face instead of rejecting the entire step on contact.
  pub fn step(&mut self, action: Action) -> Result<(), Error> {
    self.ticks = self.ticks.checked_add(1).ok_or(Error::Ticks)?;
    let velocity = self.world.get_mut::<Velocity>(self.player).unwrap();
    *velocity = match action {
      #[cfg(any(feature = "adventure", test))]
      Action::Interact => Velocity(0, 0),
      Action::Idle => Velocity(0, 0), Action::Left => Velocity(-SPEED, 0),
      Action::Right => Velocity(SPEED, 0), Action::Up => Velocity(0, -SPEED),
      Action::Down => Velocity(0, SPEED),
    };
    let Velocity(dx, dy) = *velocity;
    let old = *self.world.get::<Body>(self.player).unwrap();
    let mut next = Body::player((old.x + dx).clamp(0, WIDTH - old.width),
                                (old.y + dy).clamp(0, HEIGHT - old.height));
    for id in self.world.matching(self.walls).unwrap() {
      let wall = *self.world.get::<Body>(id).unwrap();
      // SPEED is less than the player's width and height, so a single
      // cardinal step cannot tunnel through a solid from a valid state.
      if !next.overlaps(wall) { continue; }
      if dx > 0 { next.x = wall.x - old.width; }
      if dx < 0 { next.x = wall.x + wall.width; }
      if dy > 0 { next.y = wall.y - old.height; }
      if dy < 0 { next.y = wall.y + wall.height; }
    }
    *self.world.get_mut::<Body>(self.player).unwrap() = next;
    if let Some(slot) = self.tape.actions.get_mut(self.tape.len) {
      *slot = action;
      self.tape.len += 1;
    } else { self.tape.overflow = true; }
    Ok(())
  }
}
