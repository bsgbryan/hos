// SPDX-License-Identifier: MIT OR Apache-2.0

//! Phase 15: the gate road and the two lost patrols. Kenney Micro Roguelike
//! sprite numbers refer to the project's packed CC0 atlas (see THIRD_PARTY.md).
//!
//! From spawn: east 1, interact, east 4, interact, east 4, interact,
//! west 9, interact. The guide is optional before returning the gold.
//! Interact tries the facing neighbor first, then N/E/S/W, then drinks a
//! potion if hurt. Bumping a solid tile turns without moving. Damage occurs
//! only on entry; death resets the whole expedition but not the tick clock.
//! The two scouts heal on first contact and can be found before or after
//! delivery. Return to the guide with both reports for the final greeting.

use crate::ecs::{self, Component, Entity, Store, World};
use crate::sim::{Action, Clock, Error, Input};
use Action::{Down, Idle, Interact, Left, Right, Up};

const DIRECTIONS: [Action; 4] = [Up, Right, Down, Left];
const MAX_HP: u8 = 3;
const WEST_FLASK: u8 = 1;
const EAST_FLASK: u8 = 2;
const EAST_SCOUT: u8 = 4;
const SOUTH_SCOUT: u8 = 8;
const SCOUTS: u8 = EAST_SCOUT | SOUTH_SCOUT;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Item { Key, Gold, Potion }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Tile {
  pub terrain: u8,
  pub decoration: Option<u8>,
  pub object: Option<u8>,
  pub solid: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct State {
  pub x: i32,
  pub y: i32,
  pub ticks: u64,
  pub facing: Action,
  pub hp: u8,
  pub items: [Option<Item>; 3],
  pub message: &'static str,
  gate: bool,
  delivered: bool,
  visits: u8,
}

// Keep the quest item in slot zero and pack flasks behind it. Two unique
// flasks and one mutually exclusive key/gold guarantee room in any order.
impl State {
  pub const INITIAL: Self = Self {
    x: 2, y: 2, ticks: 0, facing: Down, hp: MAX_HP, items: [None; 3],
    message: "FIND THE KEY", gate: false, delivered: false, visits: 0,
  };

  fn has(&self, item: Item) -> bool { self.items.contains(&Some(item)) }

  fn opened(&self) -> bool { self.delivered || self.has(Item::Gold) }

  /// Constant work, including for camera samples outside the 64 by 40 map.
  pub fn tile(&self, x: i32, y: i32) -> Tile {
    let wall = Tile { terrain: 1, decoration: None, object: None, solid: true };
    if !(1..63).contains(&x) || !(1..39).contains(&y) { return wall; }

    // A walled starting garden, a broken cloister, and two mirrored forts.
    let masonry = match (x, y) {
      (8, 2) => false,
      (8, _) | (2..=6, 9) | (2, 10..=13) | (6, 12..=15) => true,
      (16..=24, 7 | 15) => x != 20,
      (16 | 24, 8..=14) => y != 11,
      (49..=59, 4 | 12) => x != 54,
      (49 | 59, 5..=11) => y != 8,
      (13..=23, 26 | 36) => x != 18,
      (13 | 23, 27..=35) => y != 31,
      (38..=56, 26 | 34) => !matches!(x, 41 | 53),
      (38 | 56, 27..=33) => y != 30,
      (43 | 47 | 51, 28..=32) => y != 30,
      _ => false,
    };
    if masonry { return wall; }

    // Gravel roads mark safe crossings of the thorn belts. Grass grows in
    // clusters; coordinate-only variation keeps saves independent of drawing.
    let road = matches!((x, y),
      (2..=20, 2) | (11..=13, 3) | (20, 2..=11) | (20..=35, 11) | (35, 8..=30) |
      (35..=54, 8) | (11, 2..=31) | (11..=18, 31) |
      (17..=56, 30) | (54, 8..=30) | (3, 3..=31) | (3..=5, 6));
    let grass = (x * 7 + y * 13 + x * y) % 11 < 3 + (x / 5 + y / 4) % 3;
    let mut tile = Tile { terrain: 17, decoration: if road { Some(68) } else if grass {
      Some(69)
    } else { None }, object: None, solid: false };
    tile.object = match (x, y) {
      (2, 3) | (54, 8) | (18, 31) => Some(8),
      (4, 2) if !self.gate && !self.has(Item::Key) => Some(90),
      (8, 2) => Some(if self.gate { 37 } else { 36 }),
      (12, 2) => Some(if self.opened() { 93 } else { 92 }),
      (5, 6) if self.visits & WEST_FLASK == 0 => Some(135),
      (47, 30) if self.visits & EAST_FLASK == 0 => Some(135),
      (27..=28, 1..=18) | (9..=62, 20..=21) | (44..=45, 5..=15) |
      (4..=6, 18..=19) | (40..=52, 29 | 31) if !road => Some(99),
      _ => None,
    };
    tile.solid = !matches!(tile.object, None | Some(37 | 99));
    tile
  }

  fn neighbor(&self, direction: Action) -> (i32, i32) {
    match direction {
      Up => (self.x, self.y - 1), Right => (self.x + 1, self.y),
      Down => (self.x, self.y + 1), Left => (self.x - 1, self.y),
      Idle | Interact => unreachable!(),
    }
  }

  fn walk(&mut self, direction: Action) {
    self.facing = direction;
    let (x, y) = self.neighbor(direction);
    let tile = self.tile(x, y);
    if tile.solid { return; }
    self.x = x;
    self.y = y;
    if tile.object == Some(99) {
      self.hp -= 1;
      self.message = "THORNS";
      if self.hp == 0 {
        *self = Self { ticks: self.ticks, message: "BACK AT CAMP", ..Self::INITIAL };
      }
    }
  }

  fn guide(&mut self) -> &'static str {
    if self.has(Item::Gold) {
      self.items.rotate_left(1);
      self.items[2] = None;
      self.delivered = true;
      "QUEST COMPLETE"
    } else if self.delivered {
      match self.visits & SCOUTS {
        SCOUTS => "BOTH PATROLS SAFE",
        EAST_SCOUT => "FIND SOUTH PATROL",
        SOUTH_SCOUT => "FIND EAST PATROL",
        _ => "SCOUT EAST AND SOUTH",
      }
    } else if self.gate { "OPEN THE EAST CHEST" }
    else if self.has(Item::Key) { "UNLOCK THE EAST GATE" }
    else { "KEY BY THE EAST ROAD" }
  }

  fn interact(&mut self) {
    for direction in core::iter::once(self.facing).chain(DIRECTIONS) {
      let (x, y) = self.neighbor(direction);
      self.message = match self.tile(x, y).object {
        Some(8) if x == 2 => self.guide(),
        Some(8) => {
          let flag = if x == 54 { EAST_SCOUT } else { SOUTH_SCOUT };
          if self.visits & flag == 0 {
            self.visits |= flag;
            self.hp = MAX_HP;
            if flag == EAST_SCOUT { "EAST PATROL SAFE" } else { "SOUTH PATROL SAFE" }
          } else { "REPORT TO THE GUIDE" }
        }
        Some(90) => {
          self.items.rotate_right(1);
          self.items[0] = Some(Item::Key);
          "KEY FOUND"
        }
        Some(36) if self.has(Item::Key) => {
          self.items.rotate_left(1);
          self.items[2] = None;
          self.gate = true;
          "GATE OPEN"
        }
        Some(36) => "NEED THE KEY",
        Some(92) => {
          self.items.rotate_right(1);
          self.items[0] = Some(Item::Gold);
          "TAKE GOLD TO GUIDE"
        }
        Some(93) => "CHEST EMPTY",
        Some(135) => {
          self.visits |= if x == 5 { WEST_FLASK } else { EAST_FLASK };
          *self.items.iter_mut().find(|slot| slot.is_none()).unwrap() = Some(Item::Potion);
          "POTION FOUND"
        }
        _ => continue,
      };
      self.facing = direction;
      return;
    }
    self.message = if let Some(i) = self.items.iter().rposition(|&v| v == Some(Item::Potion)) {
      if self.hp == MAX_HP { "HEALTH FULL" } else {
        self.items[i] = None;
        self.hp = MAX_HP;
        "POTION USED"
      }
    } else { "NOTHING HERE" };
  }
}

#[derive(Default, Clone, Copy)]
struct Pose { x: i32, y: i32, facing: Action }
impl Component for Pose { const ID: usize = 0; }
#[derive(Default, Clone, Copy)]
struct Pack { hp: u8, items: [Option<Item>; 3] }
impl Component for Pack { const ID: usize = 1; }

#[derive(Default)]
pub(crate) struct Stores { pose: Store<Pose>, pack: Store<Pack> }

pub(crate) struct Game<'a> {
  world: World<'a>,
  player: Entity,
  ticks: u64,
  message: &'static str,
  gate: bool,
  delivered: bool,
  visits: u8,
}

impl<'a> Game<'a> {
  pub fn new(stores: &'a mut Stores) -> Result<Self, ecs::Error> {
    let mut world = World::new()?;
    world.register(&mut stores.pose)?;
    world.register(&mut stores.pack)?;
    let player = world.spawn()?;
    world.insert(player, Pose::default())?;
    world.insert(player, Pack::default())?;
    let mut game = Self { world, player, ticks: 0, message: "", gate: false,
      delivered: false, visits: 0 };
    game.restore(State::INITIAL);
    Ok(game)
  }

  // Membership is private and fixed for the lifetime of this world.
  pub fn state(&self) -> State {
    let pose = self.world.get::<Pose>(self.player).unwrap();
    let pack = self.world.get::<Pack>(self.player).unwrap();
    State { x: pose.x, y: pose.y, facing: pose.facing, hp: pack.hp, items: pack.items,
      ticks: self.ticks, message: self.message, gate: self.gate,
      delivered: self.delivered, visits: self.visits }
  }

  pub fn restore(&mut self, state: State) {
    *self.world.get_mut::<Pose>(self.player).unwrap() = Pose {
      x: state.x, y: state.y, facing: state.facing };
    *self.world.get_mut::<Pack>(self.player).unwrap() = Pack { hp: state.hp, items: state.items };
    self.ticks = state.ticks;
    self.message = state.message;
    self.gate = state.gate;
    self.delivered = state.delivered;
    self.visits = state.visits;
  }

  pub fn step(&mut self, action: Action) -> Result<(), Error> {
    self.ticks = self.ticks.checked_add(1).ok_or(Error::Ticks)?;
    if action != Idle {
      let mut next = self.state();
      if action == Interact { next.interact(); } else { next.walk(action); }
      self.restore(next);
    }
    Ok(())
  }
}

// Storage notices belong to the console, not the saved world. A load can
// only replace a paused world with no actions queued against the old map.
#[derive(Default)]
pub(crate) struct Controls {
  busy: bool,
  notice: Option<&'static str>,
}

impl Controls {
  #[cfg(any(feature = "desktop", test))]
  pub fn busy(&self) -> bool { self.busy }

  pub fn view(&self, game: &Game<'_>) -> State {
    let mut view = game.state();
    if let Some(text) = self.notice { view.message = text; }
    view
  }

  pub fn finish(&mut self, game: &mut Game<'_>, result: Result<Option<State>, &'static str>) {
    self.busy = false;
    self.notice = Some(match result {
      Ok(None) => "SAVED",
      Ok(Some(state)) => { game.restore(state); "LOADED" }
      Err(message) => message,
    });
  }

  // Return true when the terminal needs a new status line.
  pub fn key(&mut self, game: &mut Game<'_>, clock: &mut Clock, now: u64, key: char,
             start: impl FnOnce(Option<State>) -> Result<(), &'static str>) -> bool {
    if key == '?' || self.busy { return true; }
    if matches!(key, 'k' | 'l') {
      clock.pause();
      let save = key == 'k';
      self.notice = Some(match start(save.then(|| game.state())) {
        Ok(()) => { self.busy = true; if save { "SAVING" } else { "LOADING" } }
        Err(error) => error,
      });
      return true;
    }
    let input = match key {
      'e' => Input::Move(Interact),
      _ => match Input::key(key) { Some(input) => input, None => return false },
    };
    self.notice = clock.control(now, input, || { game.restore(State::INITIAL); Ok(()) })
      .err().map(|error| if error == Error::Full { "INPUT FULL" } else { "CLOCK ERROR" });
    self.notice.is_some()
  }
}

/// ADV v1: magic, little-endian ticks, byte coordinates, direction, HP,
/// three item tags, flags, message index, then little-endian FNV-1a as in sim.
pub const SAVE_SIZE: usize = 25;
const PAYLOAD: usize = SAVE_SIZE - 4;
const MESSAGES: &[&str] = &[
  "FIND THE KEY", "THORNS", "BACK AT CAMP", "QUEST COMPLETE", "BOTH PATROLS SAFE",
  "FIND SOUTH PATROL", "FIND EAST PATROL", "SCOUT EAST AND SOUTH", "OPEN THE EAST CHEST",
  "UNLOCK THE EAST GATE", "KEY BY THE EAST ROAD", "EAST PATROL SAFE", "SOUTH PATROL SAFE",
  "REPORT TO THE GUIDE", "KEY FOUND", "GATE OPEN", "NEED THE KEY", "TAKE GOLD TO GUIDE",
  "CHEST EMPTY", "POTION FOUND", "HEALTH FULL", "POTION USED", "NOTHING HERE",
];

fn checksum(data: &[u8]) -> [u8; 4] {
  data.iter().fold(0x811c9dc5u32, |h, &b| (h ^ u32::from(b)).wrapping_mul(0x01000193))
    .to_le_bytes()
}

impl State {
  pub fn encode(&self) -> [u8; SAVE_SIZE] {
    let mut out = [0; SAVE_SIZE];
    out[..4].copy_from_slice(b"ADV\x01");
    out[4..12].copy_from_slice(&self.ticks.to_le_bytes());
    out[12] = self.x.try_into().unwrap_or(255);
    out[13] = self.y.try_into().unwrap_or(255);
    out[14] = DIRECTIONS.iter().position(|&d| d == self.facing).unwrap_or(255) as u8;
    out[15] = self.hp;
    out[16..19].copy_from_slice(&self.items.map(|item| match item {
      None => 0, Some(Item::Key) => 1, Some(Item::Gold) => 2, Some(Item::Potion) => 3,
    }));
    out[19] = self.visits | (self.gate as u8) << 4 | (self.delivered as u8) << 5;
    out[20] = MESSAGES.iter().position(|&m| m == self.message).unwrap_or(255) as u8;
    let sum = checksum(&out[..PAYLOAD]);
    out[PAYLOAD..].copy_from_slice(&sum);
    out
  }

  pub fn decode(bytes: &[u8]) -> Result<Self, Error> {
    use Error::InvalidSave;
    if bytes.len() != SAVE_SIZE || &bytes[..4] != b"ADV\x01" ||
      bytes[PAYLOAD..] != checksum(&bytes[..PAYLOAD]) || bytes[19] & 0xc0 != 0 {
      return Err(InvalidSave);
    }
    let mut state = Self {
      ticks: u64::from_le_bytes(bytes[4..12].try_into().unwrap()),
      x: bytes[12].into(), y: bytes[13].into(), hp: bytes[15], items: [None; 3],
      facing: *DIRECTIONS.get(bytes[14] as usize).ok_or(InvalidSave)?,
      visits: bytes[19] & 15, gate: bytes[19] & 16 != 0, delivered: bytes[19] & 32 != 0,
      message: MESSAGES.get(bytes[20] as usize).ok_or(InvalidSave)?,
    };
    let mut flasks = (state.visits & (WEST_FLASK | EAST_FLASK)).count_ones();
    for (i, &tag) in bytes[16..19].iter().enumerate() {
      state.items[i] = match tag {
        0 => None,
        1 if i == 0 && !state.gate => Some(Item::Key),
        2 if i == 0 && state.gate && !state.delivered => Some(Item::Gold),
        3 if flasks > 0 && (i == 0 || state.items[i - 1].is_some()) => {
          flasks -= 1;
          Some(Item::Potion)
        }
        _ => return Err(InvalidSave),
      };
    }
    if !(1..=MAX_HP).contains(&state.hp) || state.tile(state.x, state.y).solid ||
      (!state.gate && (state.x >= 8 || state.delivered || state.visits & !WEST_FLASK != 0)) {
      return Err(InvalidSave);
    }
    Ok(state)
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::{collections::VecDeque, hint::black_box, time::Instant};

  #[test]
  fn controller_orders_interactions_and_isolates_pending_loads() {
    let mut stores = Stores::default();
    let mut game = Game::new(&mut stores).unwrap();
    let mut clock = Clock::new(1000).unwrap();
    let mut controls = Controls::default();
    for c in "gde".chars() {
      assert!(!controls.key(&mut game, &mut clock, 0, c, |_| panic!()));
    }
    for now in [20, 40] { assert_eq!(clock.advance(now, |a| game.step(a)), Ok(true)); }
    let key = game.state();
    assert_eq!(key.message, "KEY FOUND");
    for i in 0..1024 {
      assert_eq!(controls.key(&mut game, &mut clock, 40, 'd', |_| panic!()), i >= crate::sim::INPUTS);
    }
    assert_eq!(controls.view(&game).message, "INPUT FULL");
    assert!(controls.key(&mut game, &mut clock, 40, 'k', |s| { assert_eq!(s, Some(key)); Ok(()) }));
    assert_eq!(clock.deadline(), None);
    for c in "grdle?".chars() { assert!(controls.key(&mut game, &mut clock, 60, c, |_| panic!())); }
    assert_eq!(controls.view(&game).message, "SAVING");
    assert_eq!(game.state(), key);
    controls.finish(&mut game, Ok(None));
    assert_eq!(controls.view(&game).message, "SAVED");
    controls.key(&mut game, &mut clock, 60, 'r', |_| panic!());
    assert_eq!(game.state(), State::INITIAL);
    assert!(controls.key(&mut game, &mut clock, 60, 'l', |_| Err("NO FREE FRAME")));
    assert_eq!(controls.view(&game).message, "NO FREE FRAME");
    for outcome in [Err("INVALID SAVE"), Ok(Some(key))] {
      assert!(controls.key(&mut game, &mut clock, 60, 'l', |s| { assert_eq!(s, None); Ok(()) }));
      controls.finish(&mut game, outcome);
      assert_eq!(game.state(), outcome.ok().flatten().unwrap_or(State::INITIAL));
    }
    controls.key(&mut game, &mut clock, 60, 'g', |_| panic!());
    assert_eq!(clock.advance(80, |a| game.step(a)), Ok(true));
    assert_eq!(controls.view(&game).message, "KEY FOUND");
    assert_eq!(game.state().x, key.x);
  }

  fn run(game: &mut Game<'_>, route: &[(Action, usize)]) -> State {
    for &(action, count) in route {
      for _ in 0..count {
        let before = game.state();
        game.step(action).unwrap();
        let state = game.state();
        assert_eq!(state.ticks, before.ticks + 1);
        assert_eq!(State::decode(&state.encode()), Ok(state));
      }
    }
    game.state()
  }

  const UNLOCK: &[(Action, usize)] = &[(Right, 1), (Interact, 1), (Right, 4), (Interact, 1)];

  #[test]
  fn unit_idle_bumps_adjacency_and_locked_gate() {
    let mut stores = Stores::default();
    let mut game = Game::new(&mut stores).unwrap();
    let initial = State::INITIAL;
    assert_eq!(game.state(), initial);
    assert_eq!(run(&mut game, &[(Idle, 1), (Down, 1)]), State { ticks: 2, ..initial });
    assert_eq!(run(&mut game, &[(Interact, 1)]).message, "KEY BY THE EAST ROAD");
    let blocked = run(&mut game, &[(Right, 2)]);
    assert_eq!((blocked.x, blocked.y, blocked.facing), (3, 2, Right));
    assert_eq!(blocked.items, [None; 3]);
    let above = run(&mut game, &[(Up, 2), (Right, 4), (Down, 1), (Right, 1), (Interact, 1)]);
    assert_eq!((above.x, above.y, above.message), (7, 2, "NEED THE KEY"));
    assert!(!above.gate);
    assert_eq!(above.tile(8, 2).object, Some(36));
    assert_eq!(above.tile(4, 2).object, Some(90));
    for y in 0..40 { assert!(above.tile(8, y).solid); }
    for (x, y) in [(i32::MIN, 2), (3, i32::MAX), (64, 3), (0, 2), (1, 39)] {
      assert!(above.tile(x, y).solid);
    }
  }

  #[test]
  fn integration_quest_across_fresh_world_and_reused_stores() {
    let mut stores = Stores::default();
    let save = {
      let mut game = Game::new(&mut stores).unwrap();
      let key = run(&mut game, &UNLOCK[..2]);
      assert_eq!(key.items, [Some(Item::Key), None, None]);
      assert_eq!(key.tile(4, 2).object, None);
      let gate = run(&mut game, &UNLOCK[2..]);
      assert_eq!(gate.items, [None; 3]);
      assert_eq!(gate.tile(8, 2).object, Some(37));
      assert_eq!(gate.tile(12, 2).object, Some(92));
      for x in 1..12 { assert!(!gate.tile(x, 2).solid); }
      run(&mut game, &[(Right, 1)]).encode()
    };
    let mut game = Game::new(&mut stores).unwrap();
    assert_eq!(game.state(), State::INITIAL);
    game.restore(State::decode(&save).unwrap());
    let gold = run(&mut game, &[(Right, 3), (Interact, 1)]);
    assert_eq!(gold.items, [Some(Item::Gold), None, None]);
    assert_eq!(gold.tile(12, 2).object, Some(93));
    let done = run(&mut game, &[(Left, 9), (Interact, 1)]);
    assert_eq!((done.x, done.y, done.ticks, done.message), (2, 2, 22, "QUEST COMPLETE"));
    assert!(done.delivered);
    assert_eq!(done.items, [None; 3]);
    assert_eq!(run(&mut game, &[(Interact, 1)]).message, "SCOUT EAST AND SOUTH");
    let empty = run(&mut game, &[(Right, 9), (Interact, 2)]);
    assert_eq!(empty.message, "CHEST EMPTY");
    assert!(!empty.has(Item::Gold));
  }

  #[test]
  fn integration_hazards_potion_and_death_on_reentry_only() {
    let mut stores = Stores::default();
    let mut game = Game::new(&mut stores).unwrap();
    let flask = run(&mut game, &[(Right, 1), (Down, 4), (Right, 1), (Interact, 2)]);
    assert_eq!(flask.message, "HEALTH FULL");
    assert_eq!(flask.tile(5, 6).object, None);
    let hurt = run(&mut game, &[(Right, 3), (Down, 12), (Left, 1), (Idle, 100)]);
    assert_eq!((hurt.x, hurt.y, hurt.hp, hurt.message), (6, 18, 2, "THORNS"));
    let healed = run(&mut game, &[(Interact, 1)]);
    assert_eq!((healed.hp, healed.items, healed.message), (3, [None; 3], "POTION USED"));
    let dead = run(&mut game, &[(Left, 2), (Right, 1)]);
    assert_eq!(dead, State { ticks: healed.ticks + 3, message: "BACK AT CAMP", ..State::INITIAL });
    assert_eq!(dead.tile(5, 6).object, Some(135));
    assert!(run(&mut game, UNLOCK).gate);
  }

  // Find routes without taking any damage. Use the actual step path to walk
  // them; a disconnected outpost or a road requiring a flask fails the test.
  fn visit(game: &mut Game<'_>, target: (i32, i32)) -> State {
    let start = game.state();
    let mut queue = VecDeque::from([(start.x, start.y, Vec::new())]);
    let mut seen = [[false; 64]; 40];
    while let Some((x, y, path)) = queue.pop_front() {
      if seen[y as usize][x as usize] { continue; }
      seen[y as usize][x as usize] = true;
      for direction in DIRECTIONS {
        let next = State { x, y, ..start }.neighbor(direction);
        if next == target {
          let end = run(game, &path);
          assert_eq!((end.x, end.y, end.hp), (x, y, start.hp));
          return run(game, &[(Interact, 1)]);
        }
        let t = start.tile(next.0, next.1);
        if !t.solid && t.object != Some(99) {
          let mut route = path.clone();
          route.push((direction, 1));
          queue.push_back((next.0, next.1, route));
        }
      }
    }
    panic!("no safe route to {target:?}");
  }

  #[test]
  fn integration_patrols_and_full_pack_before_delivery() {
    let mut stores = Stores::default();
    let mut game = Game::new(&mut stores).unwrap();
    visit(&mut game, (5, 6));
    visit(&mut game, (4, 2));
    visit(&mut game, (8, 2));
    visit(&mut game, (47, 30));
    let full = visit(&mut game, (12, 2));
    assert_eq!(full.items, [Some(Item::Gold), Some(Item::Potion), Some(Item::Potion)]);
    assert_eq!(visit(&mut game, (54, 8)).message, "EAST PATROL SAFE");
    assert_eq!(run(&mut game, &[(Interact, 1)]).message, "REPORT TO THE GUIDE");
    assert_eq!(visit(&mut game, (2, 3)).items, [Some(Item::Potion), Some(Item::Potion), None]);
    assert_eq!(run(&mut game, &[(Interact, 1)]).message, "FIND SOUTH PATROL");
    assert_eq!(visit(&mut game, (18, 31)).message, "SOUTH PATROL SAFE");
    assert_eq!(visit(&mut game, (2, 3)).message, "BOTH PATROLS SAFE");
  }

  #[test]
  fn unit_save_v1_wire_format_is_stable() {
    let state = State {
      x: 11, y: 2, ticks: 0x0807060504030201, facing: Right, hp: 2,
      items: [Some(Item::Gold), Some(Item::Potion), Some(Item::Potion)],
      gate: true, delivered: false, visits: WEST_FLASK | EAST_FLASK,
      message: "TAKE GOLD TO GUIDE",
    };
    let bytes = [65, 68, 86, 1, 1, 2, 3, 4, 5, 6, 7, 8, 11, 2, 1, 2, 2, 3, 3, 19, 17,
      193, 198, 90, 7];
    assert_eq!(state.encode(), bytes);
    assert_eq!(State::decode(&bytes), Ok(state));
  }

  #[test]
  fn integration_no_stranded_tiles_even_at_one_hp() {
    // Flood safe ground from camp. A player already in thorns must be able
    // to step directly out without damage, regardless of remaining supplies.
    for gate in [false, true] {
      let state = State { gate, ..State::INITIAL };
      let mut safe = [[false; 64]; 40];
      let mut queue = VecDeque::from([(2, 2)]);
      while let Some((x, y)) = queue.pop_front() {
        let tile = state.tile(x, y);
        if tile.solid || tile.object == Some(99) || safe[y as usize][x as usize] { continue; }
        safe[y as usize][x as usize] = true;
        for d in DIRECTIONS { queue.push_back(State { x, y, ..state }.neighbor(d)); }
      }
      for y in 1..39 {
        for x in 1..63 {
          let tile = state.tile(x, y);
          if tile.solid || (!gate && x >= 8) { continue; }
          let escape = DIRECTIONS.iter().any(|&d| {
            let (nx, ny) = State { x, y, ..state }.neighbor(d);
            safe[ny as usize][nx as usize]
          });
          assert!(escape, "stranded at {x},{y} gate={gate}");
        }
      }
    }
  }

  #[test]
  fn diagnostics_tick_overflow_is_atomic_and_messages_fit_hud() {
    let mut stores = Stores::default();
    let mut game = Game::new(&mut stores).unwrap();
    let end = State { ticks: u64::MAX, ..State::INITIAL };
    game.restore(State::decode(&end.encode()).unwrap());
    for action in [Right, Interact, Idle] {
      assert_eq!(game.step(action), Err(Error::Ticks));
      assert_eq!(game.state(), end);
    }
    for (i, &message) in MESSAGES.iter().enumerate() {
      assert!(!message.is_empty() && message.len() <= 22);
      assert!(message.bytes().all(|b| b.is_ascii_uppercase() || b == b' '));
      assert!(!MESSAGES[..i].contains(&message));
    }
  }

  #[test]
  fn diagnostics_reject_corruption_and_checksummed_impossibilities() {
    let initial = State::INITIAL.encode();
    let invalid = Err(Error::InvalidSave);
    for len in 0..SAVE_SIZE { assert_eq!(State::decode(&initial[..len]), invalid); }
    assert_eq!(State::decode(&[0; SAVE_SIZE + 1]), invalid);
    for bit in 0..SAVE_SIZE * 8 {
      let mut bytes = initial;
      bytes[bit / 8] ^= 1 << (bit % 8);
      assert_eq!(State::decode(&bytes), invalid);
    }
    for changes in [
      &[(0, 0)][..], &[(3, 2)], &[(12, 255)], &[(13, 40)], &[(12, 8)], &[(12, 9)],
      &[(12, 4)], &[(13, 3)], &[(12, 12), (19, 16)], &[(14, 4)], &[(15, 0)], &[(15, 4)],
      &[(16, 4)], &[(16, 1), (17, 1)], &[(16, 1), (19, 16)], &[(16, 2)],
      &[(16, 2), (19, 48)], &[(16, 3)], &[(17, 3), (19, 1)], &[(16, 3), (17, 3), (19, 1)],
      &[(19, 32)], &[(19, 64)], &[(19, 128)], &[(19, 2)], &[(19, 4)], &[(20, 255)],
    ] {
      let mut bytes = initial;
      for &(i, value) in changes { bytes[i] = value; }
      let sum = checksum(&bytes[..PAYLOAD]);
      bytes[PAYLOAD..].copy_from_slice(&sum);
      assert_eq!(State::decode(&bytes), invalid, "{changes:?}");
    }
  }

  #[test]
  fn stress_replay_and_reload_across_repeated_expeditions() {
    let (mut a, mut b) = (Stores::default(), Stores::default());
    let (mut live, mut loaded) = (Game::new(&mut a).unwrap(), Game::new(&mut b).unwrap());
    let mut seed = 17u32;
    for i in 0..100_000 {
      if i % 1000 == 0 {
        live.restore(State::INITIAL);
        run(&mut live, UNLOCK);
      }
      if i % 37 == 0 || i % 1000 == 0 {
        let bytes = live.state().encode();
        let saved = State::decode(&bytes).unwrap();
        assert_eq!(saved.encode(), bytes);
        loaded.restore(saved);
      }
      seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
      let action = [Up, Down, Left, Right, Interact, Idle][(seed >> 16) as usize % 6];
      live.step(action).unwrap();
      loaded.step(action).unwrap();
      assert_eq!(loaded.state(), live.state());
      let s = live.state();
      assert!(!s.tile(s.x, s.y).solid);
    }
  }

  #[test]
  fn performance_fixed_storage_and_host_tick_cost() {
    // Hard memory budgets for the foreground owner; elapsed host time is
    // informational, not a flaky CI threshold or a Raspberry Pi benchmark.
    let bytes = size_of::<Stores>() + size_of::<Game<'_>>();
    assert!(bytes <= 8192);
    assert!(size_of::<State>() <= 64);
    let mut stores = Stores::default();
    let mut game = Game::new(&mut stores).unwrap();
    let start = Instant::now();
    for _ in 0..10_000 {
      for action in [Idle, Right, Interact, Left, Up, Down] {
        game.step(black_box(action)).unwrap();
      }
    }
    let elapsed = start.elapsed();
    assert_eq!(game.state().ticks, 60_000);
    std::eprintln!("owner {bytes} B, snapshot {} B, 60000 host steps {elapsed:?}", size_of::<State>());
  }
}
