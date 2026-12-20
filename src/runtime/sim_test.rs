// SPDX-License-Identifier: MIT OR Apache-2.0

//! Destructive operations require the exact disposable test marker outside the volume.

use crate::{
  block::{self, Buffer, Target}, channel::Mpsc, fs::{self, Kind, Op, Path, Value}, memory,
  sim::{Action, Clock, Game, State, Tape, UNIT}, time::{Alarm, time_manager},
};
use core::sync::atomic::{AtomicBool, Ordering::Relaxed};

static LOAD: AtomicBool = AtomicBool::new(false);
static LOADED: Mpsc<State, 1> = Mpsc::new();
static SAVING: Mpsc<State, 1> = Mpsc::new();
const CHECKPOINT: State = State { ticks: 8, x: 5 * UNIT, y: 2 * UNIT };

pub(super) struct Test {
  alarms: Option<[Alarm; 16]>,
  replay: Option<(Tape, usize)>,
  saved: bool,
  first: Option<u64>,
}

impl Test {
  pub(super) fn start() -> Self {
    let buffer = Buffer::new(memory::alloc_frame().unwrap(), 1).ok().unwrap();
    assert!(block::submit(block::Request { target: Target::Sd, op: block::Op::Read,
      start: 128, tag: 0, buffer, complete: fixture }).is_ok());
    Self { alarms: Some(core::array::from_fn(|_| time_manager().schedule_at(0).unwrap())),
      replay: None, saved: false, first: None }
  }

  pub(super) fn release_alarms(&mut self) {
    assert!(self.alarms.take().is_some());
    self.first = None;
  }

  pub(super) fn step(&mut self, game: &mut Game, clock: &mut Clock) -> bool {
    if let Some(state) = LOADED.receiver().unwrap().try_recv() {
      assert_eq!(state, CHECKPOINT);
      game.restore(state).unwrap();
      game.step(Action::Left).unwrap();
      assert_eq!(game.state(), State { ticks: 9, x: 4 * UNIT + UNIT / 4, y: 2 * UNIT });
      crate::info!("Sim: restored and continued");
    }
    if LOAD.load(Relaxed) || self.saved { return false; }
    if self.first.is_none() && clock.deadline().is_some() {
      self.first = clock.deadline();
    }
    if self.replay.is_none() && game.state().ticks == CHECKPOINT.ticks {
      let timer = time_manager();
      let interval = u64::from(timer.frequency().get()) * (CHECKPOINT.ticks - 1) / crate::sim::HZ;
      assert!(timer.now() >= self.first.unwrap() + interval);
      clock.pause();
      assert_eq!(game.state(), CHECKPOINT);
      let tape = game.tape().clone();
      let (start, actions) = tape.replay().unwrap();
      assert_eq!(actions, &[Action::Right; 8]);
      game.restore(start).unwrap();
      self.replay = Some((tape, 0));
      return true;
    }
    if let Some((tape, index)) = &mut self.replay {
      let (_, actions) = tape.replay().unwrap();
      game.step(actions[*index]).unwrap();
      *index += 1;
      if *index < actions.len() { return true; }
      assert_eq!(game.state(), CHECKPOINT);
      SAVING.try_send(game.state()).unwrap();
      self.saved = true;
      issue(Op::Open(path(), true));
    }
    false
  }
}

fn fixture(mut report: block::Report) {
  report.result.unwrap();
  let bytes = &report.request.buffer.sectors()[0];
  let mut marker = [0xa5; 512];
  let label = b"HOS disposable simulation test";
  marker[..label.len()].copy_from_slice(label);
  assert!(bytes[511] <= 1);
  marker[511] = bytes[511];
  assert_eq!(*bytes, marker);
  let load = bytes[511] == 1;
  LOAD.store(load, Relaxed);
  issue(if load { Op::Mount(Target::Sd) } else { Op::Format(Target::Sd) });
}

fn path() -> Path { Path::parse("/player").unwrap() }
fn issue(op: Op) { assert!(fs::submit(op, complete).is_ok()); }

fn complete(report: fs::Report) {
  let value = report.result.unwrap();
  match report.op {
    Op::Format(_) => issue(Op::Create(path(), Kind::File)),
    Op::Create(..) => crate::info!("Sim: fixture ready"),
    Op::Mount(_) => issue(Op::Open(path(), false)),
    Op::Open(_, writable) => {
      let Value::Opened(file) = value else { panic!() };
      issue(if writable {
        SAVING.receiver().unwrap().try_recv().unwrap().save(file)
      } else { Op::Read(file) });
    }
    Op::Write(file, n) => {
      assert!(matches!(value, Value::Bytes(size) if size == n));
      drop(file);
      issue(Op::Unmount);
    }
    Op::Read(mut file) => {
      let Value::Bytes(n) = value else { panic!() };
      LOADED.try_send(State::decode(&file.contents()[..n]).unwrap()).unwrap();
      drop(file);
      issue(Op::Unmount);
    }
    Op::Unmount if LOAD.load(Relaxed) => super::wake_console(),
    Op::Unmount => crate::info!("Sim: replay and save verified"),
    _ => unreachable!(),
  }
}
