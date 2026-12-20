// SPDX-License-Identifier: MIT OR Apache-2.0

use core::{num::NonZeroU32, time::Duration};

/// A deadline could not be represented or stored.
#[derive(Debug, Eq, PartialEq)]
pub enum TimerError {
  /// Only core zero owns the physical alarm queue.
  WrongCore,
  /// All alarm slots are owned, including completed but unconsumed alarms.
  Full,
  /// The requested interval or its absolute counter value is out of range.
  OutOfRange,
}

pub fn check_owner(core: usize) -> Result<(), TimerError> {
  if core == 0 { Ok(()) } else { Err(TimerError::WrongCore) }
}

/// Round up once, outside the IRQ path. Both fractional factors fit in u32.
pub fn ticks(duration: Duration, frequency: NonZeroU32) -> Result<u64, TimerError> {
  let hz = u64::from(frequency.get());
  let fractional = (u64::from(duration.subsec_nanos()) * hz).div_ceil(1_000_000_000);
  duration.as_secs().checked_mul(hz)
    .and_then(|whole| whole.checked_add(fractional))
    .ok_or(TimerError::OutOfRange)
}

pub fn after(now: u64, duration: Duration, hz: NonZeroU32) -> Result<u64, TimerError> {
  let at = now.checked_add(ticks(duration, hz)?).ok_or(TimerError::OutOfRange)?;
  validate(now, at)?;
  Ok(at)
}

fn validate(now: u64, at: u64) -> Result<(), TimerError> {
  // Armv8 guarantees at least 56 counter bits. Don't arm across a possible wrap.
  if at > now && (at >> 56) != (now >> 56) { return Err(TimerError::OutOfRange); }
  Ok(())
}

#[derive(Clone, Copy)]
enum Slot {
  Free,
  Armed { at: u64, wake: u64 },
  Ready,
}

/// Slot indices stay stable until released by their owning alarm. A small fixed
/// scan bounds IRQ work and expires simultaneous deadlines in one pass.
pub struct Deadlines<const N: usize> {
  slots: [Slot; N],
  programmed: Option<u64>,
}

impl<const N: usize> Deadlines<N> {
  pub const fn new() -> Self {
    Self { slots: [Slot::Free; N], programmed: None }
  }

  pub fn schedule(&mut self, now: u64, at: u64, program: impl FnOnce(Option<u64>)) -> Result<usize, TimerError> {
    validate(now, at)?;
    let id = self.slots.iter().position(|s| matches!(s, Slot::Free)).ok_or(TimerError::Full)?;
    if at <= now {
      self.slots[id] = Slot::Ready;
    } else {
      self.slots[id] = Slot::Armed { at, wake: 0 };
      if self.programmed.is_none_or(|next| at < next) {
        self.programmed = Some(at);
        program(Some(at));
      }
    }
    Ok(id)
  }

  /// Attach a task before unmasking IRQs. An already due alarm needs a wake now.
  pub fn subscribe(&mut self, id: usize, bit: u64) -> u64 {
    match &mut self.slots[id] {
      Slot::Armed { wake, .. } => { *wake |= bit; 0 }
      Slot::Ready => bit,
      Slot::Free => panic!("Cannot subscribe to a free alarm"),
    }
  }

  pub fn ready(&self, id: usize) -> bool { matches!(self.slots[id], Slot::Ready) }

  pub fn release(&mut self, id: usize, program: impl FnOnce(Option<u64>)) {
    let old = core::mem::replace(&mut self.slots[id], Slot::Free);
    if matches!(old, Slot::Armed { at, .. } if Some(at) == self.programmed) {
      self.refresh(None, program);
    }
  }

  pub fn expire(&mut self, now: u64, program: impl FnOnce(Option<u64>)) -> u64 {
    self.refresh(Some(now), program)
  }

  fn refresh(&mut self, now: Option<u64>, program: impl FnOnce(Option<u64>)) -> u64 {
    let mut next: Option<u64> = None;
    let mut ready = 0;
    for slot in &mut self.slots {
      if let Slot::Armed { at, wake } = *slot {
        if now.is_some_and(|t| at <= t) {
          ready |= wake;
          *slot = Slot::Ready;
        } else {
          next = Some(next.map_or(at, |other| other.min(at)));
        }
      }
    }
    if next != self.programmed {
      self.programmed = next;
      program(next);
    }
    ready
  }
}
