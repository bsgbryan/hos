// SPDX-License-Identifier: MIT OR Apache-2.0

use super::{Action, Error, Game, INITIAL, INPUTS, Input};

/// Simulation rate, independent of UART activity and render frequency.
pub const HZ: u64 = 50;


/// Single-owner fixed-step driver. Deadlines use a fractional accumulator to
/// avoid drift. One overdue step per turn; after four late steps discard wall
/// time debt, never invent simulation ticks. Pause clears queued input; movement
/// can be preloaded while stopped. Identical consumed actions replay identically.
pub struct Clock {
  frequency: u64,
  deadline: Option<u64>,
  fraction: u64,
  late: u8,
  queue: [Action; INPUTS],
  head: usize,
  len: usize,
  rejected: usize,
  rebases: usize,
}

impl Clock {
  /// Begin stopped. Reject counters too slow to represent distinct ticks.
  pub fn new(frequency: u32) -> Result<Self, Error> {
    if u64::from(frequency) < HZ { return Err(Error::Deadline); }
    Ok(Self { frequency: frequency.into(), deadline: None, fraction: 0, late: 0,
      queue: [Action::Idle; INPUTS], head: 0, len: 0, rejected: 0, rebases: 0 })
  }

  /// Next absolute counter deadline; None means no timer is needed.
  pub fn deadline(&self) -> Option<u64> { self.deadline }
  /// Number of movements rejected due to queue pressure.
  pub fn rejected(&self) -> usize { self.rejected }
  /// Number of times overdue wall-time debt was discarded.
  pub fn rebases(&self) -> usize { self.rebases }

  fn schedule(&mut self, base: u64) -> Result<(), Error> {
    // Initial carry HZ-1 rounds the cumulative rational deadline upward.
    let numerator = self.frequency + self.fraction;
    self.fraction = numerator % HZ;
    // Match the timer manager: never schedule across a possible 56-bit wrap.
    self.deadline = base.checked_add(numerator / HZ).filter(|&n| n >> 56 == base >> 56);
    self.deadline.ok_or(Error::Deadline).map(|_| ())
  }

  /// Disarm after pause or alarm exhaustion. Resume explicitly with Play.
  pub fn pause(&mut self) {
    self.deadline = None;
    self.len = 0;
    self.head = 0;
  }

  /// Consume a controller event. A repeated Play does not postpone a deadline.
  pub fn input(&mut self, game: &mut Game<'_>, now: u64, input: Input) -> Result<(), Error> {
    self.control(now, input, || game.restore(INITIAL))
  }

  pub(crate) fn control(&mut self, now: u64, input: Input,
                        reset: impl FnOnce() -> Result<(), Error>) -> Result<(), Error> {
    match input {
      Input::Play if self.deadline.is_none() => {
        self.fraction = HZ - 1;
        self.late = 0;
        self.schedule(now)?;
      }
      Input::Play => {}
      Input::Pause => self.pause(),
      Input::Reset => { self.pause(); reset()?; }
      Input::Move(action) => {
        if self.len == INPUTS {
          self.rejected = self.rejected.saturating_add(1);
          return Err(Error::Full);
        }
        self.queue[(self.head + self.len) % INPUTS] = action;
        self.len += 1;
      }
    }
    Ok(())
  }

  /// Run at most one due step. A counter boundary stops the clock; a step
  /// already completed before scheduling failed remains in the recording.
  pub fn poll(&mut self, game: &mut Game<'_>, now: u64) -> Result<bool, Error> {
    self.advance(now, |action| game.step(action))
  }

  pub(crate) fn advance(&mut self, now: u64,
                        step: impl FnOnce(Action) -> Result<(), Error>) -> Result<bool, Error> {
    let Some(at) = self.deadline else { return Ok(false) };
    if now < at { return Ok(false); }
    let action = if self.len == 0 { Action::Idle } else { self.queue[self.head] };
    if let Err(error) = step(action) { self.pause(); return Err(error); }
    if self.len != 0 {
      self.head = (self.head + 1) % INPUTS;
      self.len -= 1;
    }
    self.schedule(at)?;
    if self.deadline.is_some_and(|next| next <= now) {
      self.late += 1;
      if self.late == 4 {
        self.late = 0;
        self.rebases = self.rebases.saturating_add(1);
        self.fraction = HZ - 1;
        self.schedule(now)?;
      }
    } else { self.late = 0; }
    Ok(true)
  }
}
