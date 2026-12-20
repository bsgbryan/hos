// SPDX-License-Identifier: MIT OR Apache-2.0

//! Core-zero adapter. The filesystem callback only transfers ownership;
//! directory assembly, input and screen publication happen on console turns.

use super::{echo::Echo, scheduler::Step};
use crate::{channel::Mpsc, console::interface::All, ecs::Store,
  explorer::{Browser, Command, Object}, fs::{self, Op, Report}, synchronization::interface::Mutex};

static REPLIES: Mpsc<Report, 1> = Mpsc::new();

fn received(report: Report) {
  // One request at a time. Its reply is consumed before the next submission.
  assert!(REPLIES.try_send(report).is_ok());
  super::wake_console();
}

fn submit(browser: &mut Browser<'_>, op: Op) {
  if !browser.allows(&op) {
    browser.fail("Read only");
  } else if fs::submit(op, received).is_err() {
    browser.fail("Storage queue full");
  }
}

#[cfg(not(feature = "desktop"))]
pub(super) fn task<'a>(uart: &'static dyn All, store: &'a mut Store<Object>) -> impl FnMut() -> Step + 'a {
  let mut browser = Browser::new(store).expect("explorer schema");
  if cfg!(feature = "writable") { browser.enable_writes(); }
  let mut replies = REPLIES.receiver().unwrap();
  let mut echo = Echo::default();
  let mut first = true;
  move || {
    let mut changed = first;
    if first {
      first = false;
      if let Some(op) = browser.input(Command::Refresh) { submit(&mut browser, op); }
    }
    if let Some(report) = replies.try_recv() {
      if let Some(op) = browser.complete(report) { submit(&mut browser, op); }
      changed = !browser.view().busy;
    }
    let turn = echo.step(|| {
      // Keep later keys in the bounded UART queue until this room is ready.
      // The completion callback wakes us even if no more keys arrive.
      if browser.view().busy { return None; }
      let key = uart.try_read_char()?;
      if let Some(op) = browser.key(key) { submit(&mut browser, op); }
      changed = true;
      Some(key)
    }, crate::io::echo);
    if changed && super::SCREEN.lock(|screen| screen.submit(browser.view())) {
      super::wake_tasks(1 << (super::ECS_TASK + 1));
    }
    turn
  }
}

#[cfg(feature = "desktop")]
static FAILED: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

#[cfg(feature = "desktop")]
pub(super) fn alarm_failed() {
  FAILED.store(true, core::sync::atomic::Ordering::Relaxed);
  super::wake_console();
}

#[cfg(feature = "desktop")]
fn counters() -> [usize; 7] {
  let frames = crate::memory::frame_stats();
  let timer = crate::time::time_manager();
  let io = crate::io::stats();
  [crate::smp::online_mask().count_ones() as usize, timer.uptime().as_secs() as usize,
    timer.frequency().get() as usize, frames.current, frames.free, io.completed as usize, io.bytes as usize]
}

#[cfg(feature = "desktop")]
pub(super) fn desktop<'a>(uart: &'static dyn All, store: &'a mut Store<Object>,
                          stores: &'a mut crate::adventure::Stores) -> impl FnMut() -> Step + 'a {
  use crate::{adventure::{Controls, Game}, explorer::{Place::*, Prompt, View, Village}, sim::Clock};
  let timer = crate::time::time_manager();
  let mut game = Game::new(stores).expect("arcade schema");
  let mut clock = Clock::new(timer.frequency().get()).expect("arcade frequency");
  let mut controls = Controls::default();
  let mut browser = Browser::new(store).expect("explorer schema");
  let mut replies = REPLIES.receiver().unwrap();
  let mut echo = Echo::default();
  let mut village = Village::START;
  let mut home = View::new();
  move || {
    if FAILED.swap(false, core::sync::atomic::Ordering::Relaxed) { clock.pause(); }
    if let Some(result) = super::checkpoint::poll() { controls.finish(&mut game, result); }
    if let Some(report) = replies.try_recv()
      && let Some(op) = browser.reply(&mut village, report) { submit(&mut browser, op); }
    let turn = echo.step(|| {
      if browser.view().busy || controls.busy() { return None; }
      let key = uart.try_read_char()?;
      match village.place {
        Home => {
          village.walk(key);
          match village.place {
            Library | Workshop => {
              browser.enter(village.place == Workshop);
              if let Some(op) = browser.input(Command::Refresh) { submit(&mut browser, op); }
            }
            Observatory => village.counters = counters(),
            _ => {}
          }
        }
        Library | Workshop => {
          let op = if key == 'q' && browser.view().prompt == Prompt::None {
            browser.leave(&mut village)
          } else { browser.key(key) };
          if let Some(op) = op { submit(&mut browser, op); }
        }
        Arcade if key != 'q' => {
          controls.key(&mut game, &mut clock, timer.now(), key, super::checkpoint::start);
        }
        Observatory if key == 'r' => village.counters = counters(),
        _ if key == 'q' => { clock.pause(); village.place = Home; }
        _ => {}
      }
      Some(key)
    }, crate::io::echo);
    if village.place == Arcade && clock.advance(timer.now(), |action| game.step(action)).is_err() {
      clock.pause();
    }
    let changed = super::SCREEN.lock(|screen| match village.place {
      Arcade => screen.submit_game(controls.view(&game), clock.deadline().is_some()),
      Library | Workshop => !browser.view().busy && screen.submit(browser.view()),
      Home | Observatory => { home.village = Some(village); screen.submit(&home) }
    });
    if changed { super::wake_tasks(1 << (super::ECS_TASK + 1)); }
    if turn == Step::Yield { return turn; }
    match clock.deadline() {
      None => Step::Wait,
      Some(at) if at <= timer.now() => Step::Yield,
      Some(at) => Step::SleepUntil(at),
    }
  }
}
