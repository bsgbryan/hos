// SPDX-License-Identifier: MIT OR Apache-2.0

//! Core-zero adapter. The filesystem callback only transfers ownership;
//! directory assembly, input and screen publication happen on console turns.

use super::{echo::Echo, scheduler::Step};
use crate::{channel::Mpsc, console::interface::All, ecs::Store,
  explorer::{Browser, Object}, fs::{self, Op, Report}, synchronization::interface::Mutex};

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
      if let Some(op) = browser.input(crate::explorer::Command::Refresh) { submit(&mut browser, op); }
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
static SESSION_REPLIES: Mpsc<crate::block::Report, 1> = Mpsc::new();

// Read the marker and both banks once. Thereafter only write the inactive
// bank, with at most one request in flight and no filesystem lease involved.
#[cfg(feature = "desktop")]
fn transfer(write: Option<(u64, Option<crate::explorer::Session>)>) -> bool {
  use crate::{block::{self, Buffer, Request, Target}, explorer::Session};
  let Some(frame) = crate::memory::alloc_frame() else { return false; };
  let Ok(mut buffer) = Buffer::new(frame, if write.is_some() { 1 } else { 3 }) else { return false; };
  let (op, start) = if let Some((generation, value)) = write {
    buffer.sectors()[0] = Session::encode(value, generation);
    (block::Op::Write, 129 + generation % 2)
  } else { (block::Op::Read, 128) };
  block::submit(Request { op, start, buffer, tag: 0, target: Target::Sd, complete: |report| {
    assert!(SESSION_REPLIES.try_send(report).is_ok());
    super::wake_console();
  }}).is_ok()
}

#[cfg(feature = "desktop")]
pub(super) fn desktop<'a>(uart: &'static dyn All, store: &'a mut Store<Object>,
                          stores: &'a mut crate::adventure::Stores) -> impl FnMut() -> Step + 'a {
  use crate::{adventure::{Controls, Game}, explorer::{Bookmark, Place::*, Prompt, Session, View, Village, pad::Pad}, sim::Clock};
  let timer = crate::time::time_manager();
  let mut game = Game::new(stores).expect("arcade schema");
  let mut clock = Clock::new(timer.frequency().get()).expect("arcade frequency");
  let mut controls = Controls::default();
  let mut browser = Browser::new(store).expect("explorer schema");
  let mut replies = REPLIES.receiver().unwrap();
  let mut echo = Echo::default();
  let mut village = Village::START;
  let mut pad = Pad::default();
  let hz = timer.frequency().get();
  let mut home = View::new();
  let mut marks = [Bookmark::ROOT; 2];
  let mut session_replies = SESSION_REPLIES.receiver().unwrap();
  let mut generation = 0u64;
  let mut saved = None;
  let mut first = true;
  let mut pending = false;
  move || {
    if first {
      first = false;
      pending = transfer(None);
      village.available = pending;
    }
    if let Some(mut report) = session_replies.try_recv() {
      pending = false;
      if report.result.is_err() || report.done != report.request.buffer.sectors().len() {
        village.available = false;
      } else if report.request.op == crate::block::Op::Read {
        (generation, saved, village.available) = Session::load(report.request.buffer.sectors());
        if let Some(session) = saved {
          session.restore(&mut village);
          marks = session.marks;
        }
      } else {
        generation += 1;
        saved = Session::capture(village, marks);
        village.available = generation != u64::MAX;
      }
    }
    if FAILED.swap(false, core::sync::atomic::Ordering::Relaxed) {
      clock.pause();
      pad.release();
    }
    if let Some(result) = super::checkpoint::poll() { controls.finish(&mut game, result); }
    if let Some(report) = replies.try_recv()
      && let Some(op) = browser.reply(&mut village, report) { submit(&mut browser, op); }
    if browser.resume_page() { return Step::Yield; }
    if village.place == Workshop && pad.panel.is_some_and(|p| p.keyboard) && !browser.view().busy {
      pad.follow(village, browser.view());
    }
    let turn = echo.step(|| {
      if pending || browser.view().busy || controls.busy() { return None; }
      // Real input always cancels an outstanding hold before a synthetic step.
      // Returning None for the synthetic event excludes it from serial echo.
      let raw = uart.try_read_char();
      let from_panel = pad.panel.is_some();
      let action = if let Some(key) = raw {
        pad.uart(key, village, browser.view(), timer.now(), hz)
      } else {
        let button = pad.due(timer.now(), hz)?;
        pad.button(button, village, browser.view())
      };
      if village.place == Arcade && pad.panel.is_some() { clock.pause(); }
      let Some(key) = action else { return raw; };
      match village.place {
        Home => {
          village.walk(key);
          match village.place {
            Library | Workshop => {
              let op = browser.activate(village, &marks);
              submit(&mut browser, op);
            }
            Observatory => village.counters = counters(),
            _ => {}
          }
        }
        Library | Workshop => {
          let op = if key == 'q' && browser.view().prompt == Prompt::None {
            browser.suspend(&mut village, &mut marks)
          } else { browser.desktop_key(key) };
          if let Some(op) = op { submit(&mut browser, op); }
          if from_panel { pad.follow(village, browser.view()); }
        }
        Settings => Session::settings(&mut village, &mut marks, key),
        Arcade if key != 'q' => {
          controls.key(&mut game, &mut clock, timer.now(), key, super::checkpoint::start);
        }
        Observatory if key == 'r' => village.counters = counters(),
        _ if key == 'q' => { clock.pause(); village.place = Home; }
        _ => {}
      }
      raw
    }, crate::io::echo);
    if village.place == Arcade && clock.advance(timer.now(), |action| game.step(action)).is_err() {
      clock.pause();
    }
    // Coalesce an echo batch; never persist a partial listing or a draft.
    if !pending && village.available && !browser.view().busy && !controls.busy() {
      let current = Session::capture(village, marks);
      if current != saved {
        pending = transfer(Some((generation + 1, current)));
        village.available = pending;
      }
    }
    let changed = !pending && !browser.view().busy && super::SCREEN.lock(|screen| match village.place {
      _ if pad.panel.is_some() => {
        let mut snapshot = if matches!(village.place, Library | Workshop) { *browser.view() } else { View::new() };
        snapshot.panel = pad.panel;
        screen.submit(&snapshot)
      }
      Arcade => screen.submit_game(controls.view(&game), clock.deadline().is_some()),
      Library | Workshop => screen.submit(browser.view()),
      Home | Observatory | Settings => { home.village = Some(village); screen.submit(&home) }
    });
    if changed { super::wake_tasks(1 << (super::ECS_TASK + 1)); }
    if turn == Step::Yield { return turn; }
    let repeat = if pending || browser.view().busy || controls.busy() { None } else { pad.deadline() };
    match clock.deadline().into_iter().chain(repeat).min() {
      None => Step::Wait,
      Some(at) if at <= timer.now() => Step::Yield,
      Some(at) => Step::SleepUntil(at),
    }
  }
}
