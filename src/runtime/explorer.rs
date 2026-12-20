// SPDX-License-Identifier: MIT OR Apache-2.0

//! Core-zero adapter. The filesystem callback only transfers ownership;
//! directory assembly, input and screen publication happen on console turns.

use super::{echo::Echo, scheduler::Step};
use crate::{channel::Mpsc, console::interface::All, ecs::Store,
  explorer::Object, fs::{self, Op, Report}, synchronization::interface::Mutex};

static REPLIES: Mpsc<Report, 1> = Mpsc::new();

fn received(report: Report) {
  // One request at a time. Its reply is consumed before the next submission.
  assert!(REPLIES.try_send(report).is_ok());
  super::wake_console();
}

#[cfg(not(feature = "desktop"))]
use crate::explorer::Browser;

#[cfg(not(feature = "desktop"))]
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
struct Kernel;

#[cfg(feature = "desktop")]
impl crate::explorer::desktop::Services for Kernel {
  fn submit(&mut self, op: Op) -> bool { fs::submit(op, received).is_ok() }

  fn checkpoint(&mut self, save: Option<crate::adventure::State>) -> Result<(), &'static str> {
    super::checkpoint::start(save)
  }

  fn counters(&mut self) -> [usize; 7] { counters() }
}

#[cfg(feature = "desktop")]
pub(super) fn desktop<'a>(uart: &'static dyn All, store: &'a mut Store<Object>,
                          stores: &'a mut crate::adventure::Stores) -> impl FnMut() -> Step + 'a {
  use crate::explorer::{Session, desktop::{Desktop, Event}};
  let timer = crate::time::time_manager();
  let mut apps = Desktop::new(store, stores, timer.frequency().get());
  let mut kernel = Kernel;
  let mut replies = REPLIES.receiver().unwrap();
  let mut echo = Echo::default();
  let mut session_replies = SESSION_REPLIES.receiver().unwrap();
  let mut generation = 0u64;
  let mut saved = None;
  let mut first = true;
  move || {
    if first {
      first = false;
      if apps.begin_session() && !transfer(None) { apps.end_session(false); }
    }
    if let Some(mut report) = session_replies.try_recv() {
      if report.result.is_err() || report.done != report.request.buffer.sectors().len() {
        apps.end_session(false);
      } else if report.request.op == crate::block::Op::Read {
        let available;
        (generation, saved, available) = Session::load(report.request.buffer.sectors());
        if let Some(session) = saved {
          session.restore(&mut apps.village);
          apps.marks = session.marks;
        }
        apps.end_session(available);
      } else {
        generation += 1;
        saved = Session::capture(apps.village, apps.marks);
        apps.end_session(generation != u64::MAX);
      }
    }
    if FAILED.swap(false, core::sync::atomic::Ordering::Relaxed) {
      apps.event(Event::AlarmFailed, timer.now(), &mut kernel);
    }
    if let Some(done) = super::checkpoint::completion() {
      use super::checkpoint::Completion;
      let event = match done {
        Completion::Released(result) => Event::Checkpoint(result),
        Completion::Unreleased => Event::CheckpointLocked,
      };
      apps.event(event, timer.now(), &mut kernel);
    }
    if let Some(report) = replies.try_recv() {
      apps.event(Event::Filesystem(&mut Some(report)), timer.now(), &mut kernel);
    }
    if apps.resume_page() { return Step::Yield; }
    let turn = echo.step(|| {
      if apps.busy() { return None; }
      let raw = uart.try_read_char();
      apps.event(raw.map_or(Event::Repeat, Event::Input), timer.now(), &mut kernel);
      raw
    }, crate::io::echo);
    apps.event(Event::Timer, timer.now(), &mut kernel);
    // Coalesce the batch, but never race a mounted volume or a checkpoint.
    if !apps.busy() && apps.village.available {
      let current = Session::capture(apps.village, apps.marks);
      if current != saved && apps.begin_session() && !transfer(Some((generation + 1, current))) {
        apps.end_session(false);
      }
    }
    if super::SCREEN.lock(|screen| apps.present(screen)) {
      super::wake_tasks(1 << (super::ECS_TASK + 1));
    }
    if turn == Step::Yield { return turn; }
    match apps.deadline() {
      None => Step::Wait,
      Some(at) if at <= timer.now() => Step::Yield,
      Some(at) => Step::SleepUntil(at),
    }
  }
}
