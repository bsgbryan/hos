// SPDX-License-Identifier: MIT OR Apache-2.0

//! The console and simulation share one owner and one wake bit. A UART wake
//! cancels the scheduler alarm, not the absolute deadline retained by Clock.

use super::{echo::Echo, scheduler::Step};
use crate::{console::interface::All, sim::Clock, time::time_manager};
#[cfg(not(feature = "adventure"))]
pub(super) use crate::sim::{Game, Input, Stores};
#[cfg(feature = "adventure")]
pub(super) use crate::adventure::{Game, Stores};
#[cfg(feature = "adventure")]
use crate::adventure::Controls;
use core::{fmt::{self, Write}, sync::atomic::{AtomicBool, Ordering::Relaxed}};

// A single coalesced status line uses the same space notification as echo.
struct Line { bytes: [u8; crate::io::MAX_WRITE], len: usize }

impl Write for Line {
  fn write_str(&mut self, text: &str) -> fmt::Result {
    let end = self.len + text.len();
    self.bytes.get_mut(self.len..end).ok_or(fmt::Error)?.copy_from_slice(text.as_bytes());
    self.len = end;
    Ok(())
  }
}

static FAILED: AtomicBool = AtomicBool::new(false);

pub(super) fn alarm_failed() {
  FAILED.store(true, Relaxed);
  super::wake_console();
}

pub(super) fn task<'a>(uart: &'static dyn All, stores: &'a mut Stores) -> impl FnMut() -> Step + 'a {
  let timer = time_manager();
  let mut game = Game::new(stores).expect("simulation schema");
  let mut clock = Clock::new(timer.frequency().get()).expect("simulation frequency");
  let mut echo = Echo::default();
  #[cfg(feature = "adventure")]
  let mut controls = Controls::default();
  let mut line = Line { bytes: [0; crate::io::MAX_WRITE], len: 0 };
  #[cfg(feature = "sim_test")]
  let mut test = super::sim_test::Test::start();
  move || {
    if FAILED.swap(false, Relaxed) {
      clock.pause();
      #[cfg(feature = "sim_test")]
      test.release_alarms();
      line.len = 0;
      writeln!(line, "Simulation paused: alarm unavailable").unwrap();
    }
    let mut status = false;
    #[cfg(feature = "adventure")]
    if let Some(result) = super::checkpoint::poll() {
      controls.finish(&mut game, result);
      status = true;
    }
    let turn = echo.step(|| {
      let c = uart.try_read_char()?;
      #[cfg(feature = "adventure")]
      { status |= controls.key(&mut game, &mut clock, timer.now(), c, super::checkpoint::start); }
      #[cfg(not(feature = "adventure"))]
      if let Some(event) = Input::key(c) {
        if clock.input(&mut game, timer.now(), event).is_err() { status = true; }
      } else if c == '?' { status = true; }
      Some(c)
    }, crate::io::echo);
    let now = timer.now();
    if let Err(error) = clock.advance(now, |action| game.step(action)) {
      clock.pause();
      line.len = 0;
      writeln!(line, "Simulation paused: {error:?}").unwrap();
    }
    #[cfg(feature = "adventure")]
    {
      let view = controls.view(&game);
      super::show(view, clock.deadline().is_some());
      if status {
        line.len = 0;
        writeln!(line, "Quest: {},{} HP {} {}", view.x, view.y, view.hp, view.message).unwrap();
      }
    }
    #[cfg(all(feature = "graphics", not(feature = "adventure")))]
    super::show(game.state(), clock.deadline().is_some());
    #[cfg(not(feature = "adventure"))]
    if status && line.len == 0 {
      let s = game.state();
      // At most 20 digits per counter and four per bounded map coordinate.
      writeln!(line, "Sim: {} {},{} lost {}", s.ticks, s.x, s.y, clock.rejected()).unwrap();
    }
    if line.len != 0 && crate::io::echo(&line.bytes[..line.len]) { line.len = 0; }
    #[cfg(feature = "sim_test")]
    if test.step(&mut game, &mut clock) { return Step::Yield; }
    if turn == Step::Yield { return turn; }
    match clock.deadline() {
      None => Step::Wait,
      Some(at) if at <= timer.now() => Step::Yield,
      Some(at) => Step::SleepUntil(at),
    }
  }
}
