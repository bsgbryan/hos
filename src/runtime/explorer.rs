// SPDX-License-Identifier: MIT OR Apache-2.0

//! Core-zero adapter. The filesystem callback only transfers ownership;
//! directory assembly, input and screen publication happen on console turns.

use super::{echo::Echo, scheduler::Step};
use crate::{channel::Mpsc, console::interface::All, ecs::Store,
  explorer::{Browser, Command, Object, permitted}, fs::{self, Op, Report}, synchronization::interface::Mutex};

static REPLIES: Mpsc<Report, 1> = Mpsc::new();

fn received(report: Report) {
  // One request at a time. Its reply is consumed before the next submission.
  assert!(REPLIES.try_send(report).is_ok());
  super::wake_console();
}

fn submit(browser: &mut Browser<'_>, op: Op) {
  if !permitted(&op) {
    browser.fail("Read only");
  } else if fs::submit(op, received).is_err() {
    browser.fail("Storage queue full");
  }
}

pub(super) fn task<'a>(uart: &'static dyn All, store: &'a mut Store<Object>) -> impl FnMut() -> Step + 'a {
  let mut browser = Browser::new(store).expect("explorer schema");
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
      if let Some(command) = Command::key(key) {
        if let Some(op) = browser.input(command) { submit(&mut browser, op); }
        changed = true;
      }
      Some(key)
    }, crate::io::echo);
    if changed && super::SCREEN.lock(|screen| screen.submit(browser.view())) {
      super::wake_tasks(1 << (super::ECS_TASK + 1));
    }
    turn
  }
}
