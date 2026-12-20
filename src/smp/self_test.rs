// SPDX-License-Identifier: MIT OR Apache-2.0

//! Test-only barriers keep all three leases alive while core zero checks them.

use super::*;
use crate::{interrupt::LocalIrq, memory, time};
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering::*};

static ADDRESS: [AtomicUsize; WORKERS] = [const { AtomicUsize::new(0) }; WORKERS];
static RELEASE: AtomicBool = AtomicBool::new(false);
static FINISHED: AtomicUsize = AtomicUsize::new(0);
static RELAY: AtomicUsize = AtomicUsize::new(0);

fn until(ready: impl Fn() -> bool) {
  let clock = time::time_manager();
  let start = clock.now();
  while !ready() {
    assert!(clock.now().wrapping_sub(start) < u64::from(clock.frequency().get()) * 2, "SMP timeout");
    core::hint::spin_loop();
  }
}

fn exercise(core: usize, state: usize) -> Option<usize> {
  assert_eq!(current_core(), core);
  assert!(!crate::exception::asynchronous::Local.masked());
  if state == 0 {
    assert_eq!(FINISHED.fetch_or(1 << core, AcqRel) & (1 << core), 0);
    return None;
  }
  assert_eq!(state, core);
  assert!(matches!(time::time_manager().schedule_at(0), Err(time::TimerError::WrongCore)));
  let frame = memory::alloc_frame().unwrap();
  ADDRESS[core - 1].store(frame.address(), Release);
  until(|| RELEASE.load(Acquire));
  drop(frame);
  Some(0)
}

fn relay(core: usize, expected: usize) -> Option<usize> {
  assert_eq!(current_core(), expected);
  assert_eq!(RELAY.fetch_add(1, AcqRel), core - 1);
  if core < WORKERS { submit(core + 1, relay, core + 1).unwrap(); }
  None
}

pub(crate) fn test_workers() {
  assert_eq!(current_core(), 0);
  assert_eq!(online_mask(), 15);
  assert_eq!(submit(0, relay, 0), Err(SubmitError::InvalidCore));
  assert_eq!(submit(4, relay, 0), Err(SubmitError::InvalidCore));
  let before = memory::frame_stats();
  for core in 1..=WORKERS { submit(core, exercise, core).unwrap(); }
  until(|| ADDRESS.iter().all(|a| a.load(Acquire) != 0));
  let addresses = ADDRESS.each_ref().map(|a| a.load(Acquire));
  for (index, address) in addresses.iter().enumerate() {
    assert!(!addresses[..index].contains(address));
    assert!(*address >= crate::bsp::memory::kernel_end());
  }
  assert_eq!(memory::frame_stats().free + WORKERS, before.free);
  RELEASE.store(true, Release);
  until(|| FINISHED.load(Acquire) == 0xe);
  assert_eq!(memory::frame_stats().free, before.free);
  crate::info!("SMP: three concurrent leases released and jobs resumed");
  // Let workers return to WFI. Use the normal one-shot timer, never an idle tick.
  time::time_manager().sleep_for(core::time::Duration::from_millis(20)).unwrap();
  submit(1, relay, 1).unwrap();
  until(|| RELAY.load(Acquire) == WORKERS);
  crate::info!("SMP: targeted relay 0 -> 1 -> 2 -> 3 verified");
}
