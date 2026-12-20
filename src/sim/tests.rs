// SPDX-License-Identifier: MIT OR Apache-2.0

use super::*;
use std::time::{Duration, Instant};

#[test]
fn controller_mapping_and_fifo_pressure() {
  use Action::*;
  use Input::*;
  for (c, input) in [('g', Play), ('p', Pause), ('r', Reset), ('w', Move(Up)),
    ('s', Move(Down)), ('a', Move(Left)), ('d', Move(Right))] {
    assert_eq!(Input::key(c), Some(input));
  }
  for c in ['?', 'D', '\0', 'λ'] { assert_eq!(Input::key(c), None); }
  let mut stores = Stores::default();
  let mut game = Game::new(&mut stores).unwrap();
  let mut clock = Clock::new(1000).unwrap();
  for _ in 0..INPUTS / 2 {
    clock.input(&mut game, 0, Move(Right)).unwrap();
    clock.input(&mut game, 0, Move(Left)).unwrap();
  }
  for _ in 0..1000 { assert_eq!(clock.input(&mut game, 0, Move(Up)), Err(Error::Full)); }
  assert_eq!(clock.rejected(), 1000);
  assert_eq!(clock.poll(&mut game, 100), Ok(false));
  clock.input(&mut game, 100, Play).unwrap();
  clock.input(&mut game, 119, Play).unwrap();
  assert_eq!(clock.deadline(), Some(120));
  for i in 1..=INPUTS as u64 {
    assert_eq!(clock.poll(&mut game, 100 + 20 * i), Ok(true));
    assert_eq!(game.state().x, INITIAL.x + if i % 2 == 1 { SPEED } else { 0 });
    clock.input(&mut game, 0, Move(Down)).unwrap();
  }
  clock.input(&mut game, 420, Pause).unwrap();
  assert_eq!(clock.deadline(), None);
  assert_eq!(clock.poll(&mut game, 100_000), Ok(false));
  clock.input(&mut game, 100_000, Play).unwrap();
  assert_eq!(clock.poll(&mut game, 100_019), Ok(false));
  assert_eq!(clock.poll(&mut game, 100_020), Ok(true));
  assert_eq!(game.state().y, INITIAL.y);
  assert_eq!(game.tape().replay().unwrap().1.last(), Some(&Idle));
  clock.input(&mut game, 100_020, Reset).unwrap();
  assert_eq!(game.state(), INITIAL);
  assert_eq!(clock.deadline(), None);
  assert!(game.tape().replay().unwrap().1.is_empty());
}

#[test]
fn shared_interaction_is_stationary_but_recorded_in_the_headless_world() {
  let mut stores = Stores::default();
  let mut game = Game::new(&mut stores).unwrap();
  assert_eq!(Input::key('e'), None);
  game.step(Action::Right).unwrap();
  let before = game.state();
  game.step(Action::Interact).unwrap();
  assert_eq!(game.state(), State { ticks: before.ticks + 1, ..before });
  assert_eq!(game.tape().replay().unwrap().1, &[Action::Right, Action::Interact]);
}

#[test]
fn rational_clock_never_fires_early_or_accumulates_rounding_error() {
  let mut stores = Stores::default();
  for frequency in [50u32, 51, 1001, 19_200_000, 62_500_000, u32::MAX] {
    let mut game = Game::new(&mut stores).unwrap();
    let mut clock = Clock::new(frequency).unwrap();
    clock.input(&mut game, 123, Input::Play).unwrap();
    for n in 1..=10_000 {
      let at = 123 + (n * u64::from(frequency)).div_ceil(HZ);
      assert_eq!(clock.deadline(), Some(at));
      assert_eq!(clock.poll(&mut game, at - 1), Ok(false));
      assert_eq!(clock.poll(&mut game, at), Ok(true));
      assert_eq!(game.state().ticks, n);
      assert_eq!(clock.poll(&mut game, at), Ok(false));
    }
    assert_eq!(clock.rebases(), 0);
  }
}

#[test]
fn stalled_clock_is_bounded_and_deadline_failures_disarm() {
  for hz in [0, 49] { assert!(matches!(Clock::new(hz), Err(Error::Deadline))); }
  let mut stores = Stores::default();
  let mut game = Game::new(&mut stores).unwrap();
  let mut clock = Clock::new(1000).unwrap();
  clock.input(&mut game, 0, Input::Play).unwrap();
  for n in 1..=4 {
    assert_eq!(clock.poll(&mut game, 10_000), Ok(true));
    assert_eq!(game.state().ticks, n);
  }
  assert_eq!(clock.deadline(), Some(10_020));
  assert_eq!(clock.rebases(), 1);
  assert_eq!(clock.poll(&mut game, 10_000), Ok(false));
  clock.pause();
  for now in [(1 << 56) - 20, u64::MAX] {
    assert_eq!(clock.input(&mut game, now, Input::Play), Err(Error::Deadline));
    assert_eq!(clock.deadline(), None);
  }
  clock.input(&mut game, (1 << 56) - 21, Input::Play).unwrap();
  assert_eq!(clock.poll(&mut game, (1 << 56) - 1), Err(Error::Deadline));
  assert_eq!(clock.deadline(), None);
  assert_eq!(game.state().ticks, 5);
  game.restore(State { ticks: u64::MAX, ..INITIAL }).unwrap();
  clock.input(&mut game, 0, Input::Play).unwrap();
  assert_eq!(clock.poll(&mut game, 20), Err(Error::Ticks));
  assert_eq!(clock.deadline(), None);
  assert_eq!(game.state().ticks, u64::MAX);
  assert!(game.tape().replay().unwrap().1.is_empty());
}

#[test]
fn collision_clamps_all_faces_and_permits_edge_tangency() {
  use Action::*;
  let mut stores = Stores::default();
  let mut game = Game::new(&mut stores).unwrap();
  for (x, y, action, end_x, end_y) in [
    (5*UNIT-1, 2*UNIT, Right, 5*UNIT, 2*UNIT),
    (7*UNIT+1, 2*UNIT, Left, 7*UNIT, 2*UNIT),
    (11*UNIT, 11*UNIT-1, Down, 11*UNIT, 11*UNIT),
    (11*UNIT, 13*UNIT+1, Up, 11*UNIT, 13*UNIT),
    (5*UNIT, 8*UNIT, Right, 5*UNIT+SPEED, 8*UNIT),
    (5*UNIT, 8*UNIT-1, Right, 5*UNIT, 8*UNIT-1),
    (1, 0, Left, 0, 0), (0, 1, Up, 0, 0),
    (WIDTH-SIZE-1, 0, Right, WIDTH-SIZE, 0),
    (0, HEIGHT-SIZE-1, Down, 0, HEIGHT-SIZE),
  ] {
    game.restore(State { ticks: 0, x, y }).unwrap();
    game.step(action).unwrap();
    assert_eq!(game.state(), State { ticks: 1, x: end_x, y: end_y });
  }
}

#[test]
fn save_diagnostics_are_atomic_and_reject_invalid_geometry() {
  let mut stores = Stores::default();
  let mut game = Game::new(&mut stores).unwrap();
  game.step(Action::Down).unwrap();
  let before = game.state();
  let bytes = before.encode();
  assert_eq!(&bytes[..4], b"SIM\x01");
  assert_eq!(State::decode(&bytes), Ok(before));
  for len in 0..SAVE_SIZE { assert_eq!(State::decode(&bytes[..len]), Err(Error::InvalidSave)); }
  assert_eq!(State::decode(&[0; SAVE_SIZE + 1]), Err(Error::InvalidSave));
  for bit in 0..SAVE_SIZE * 8 {
    let mut corrupt = bytes;
    corrupt[bit / 8] ^= 1 << (bit % 8);
    assert_eq!(State::decode(&corrupt), Err(Error::InvalidSave));
  }
  for (x, y) in [(i32::MIN, 0), (0, i32::MAX), (WIDTH, 0), (0, HEIGHT), (6*UNIT, 2*UNIT)] {
    let invalid = State { ticks: 9, x, y };
    assert_eq!(State::decode(&invalid.encode()), Err(Error::InvalidSave));
    assert_eq!(game.restore(invalid), Err(Error::InvalidSave));
    assert_eq!(game.state(), before);
  }
}

#[test]
fn stress_replay_checkpoint_and_continuation_match_every_tick() {
  let (mut first, mut second) = (Stores::default(), Stores::default());
  let mut a = Game::new(&mut first).unwrap();
  let mut b = Game::new(&mut second).unwrap();
  let mut seed = 43u32;
  let mut expected = [INITIAL; RECORD];
  for _ in 0..200 {
    a.restore(State::decode(&a.state().encode()).unwrap()).unwrap();
    for slot in &mut expected {
      seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
      let action = [Action::Up, Action::Down, Action::Left, Action::Right, Action::Idle][seed as usize % 5];
      a.step(action).unwrap();
      *slot = a.state();
      slot.validate().unwrap();
    }
    let (start, actions) = a.tape().replay().unwrap();
    assert_eq!(actions.len(), RECORD);
    b.restore(start).unwrap();
    for (&action, state) in actions.iter().zip(expected) {
      b.step(action).unwrap();
      assert_eq!(b.state(), state);
    }
  }
  a.step(Action::Idle).unwrap();
  assert_eq!(a.tape().replay(), Err(Error::Truncated));
  assert_eq!(a.state().ticks, 200 * RECORD as u64 + 1);
  a.restore(INITIAL).unwrap();
  assert_eq!(a.tape().replay(), Ok((INITIAL, [].as_slice())));
}

#[test]
fn performance_inline_storage_and_fixed_step_budget() {
  assert!(size_of::<Stores>() + size_of::<Game>() + size_of::<Clock>() <= 8192);
  let mut stores = Stores::default();
  let mut game = Game::new(&mut stores).unwrap();
  let start = Instant::now();
  for _ in 0..25_000 {
    for action in [Action::Right, Action::Down, Action::Left, Action::Up] {
      game.step(action).unwrap();
    }
  }
  let elapsed = start.elapsed();
  assert_eq!(game.state(), State { ticks: 100_000, ..INITIAL });
  eprintln!("host simulation 100,000 steps: {elapsed:?}");
  // Coarse regression budget for unoptimized host tests, not board latency.
  assert!(elapsed < Duration::from_secs(2));
}
