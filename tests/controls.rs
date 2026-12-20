// SPDX-License-Identifier: MIT OR Apache-2.0
//! Standalone: rustc --edition=2024 --test -O -D warnings tests/controls.rs -o /tmp/hos-controls

#[path = "../src/_arch/aarch64/cpu/boot_controls.rs"]
mod boot;
#[path = "../src/_arch/aarch64/memory/mmu_controls.rs"]
mod mmu;
#[path = "../src/_arch/aarch64/timer_controls.rs"]
mod timer;
#[path = "../src/time/deadline.rs"]
mod deadline;

use deadline::{Deadlines, TimerError};
use std::{hint::black_box, time::{Duration, Instant}};

#[test]
fn unit_el2_return_and_physical_timer() {
  assert_eq!(boot::CNTHCTL_EL2, 3);
  assert_eq!(boot::HCR_EL2, 0x8000_0000);
  assert_eq!(boot::SPSR_EL2, 0x3c5);
  assert_eq!(timer::frequency(u64::MAX).get(), u32::MAX);
  assert_eq!(timer::control(None), 0);
  for at in [0, 1, u64::MAX] {
    assert_eq!(timer::control(Some(at)), 1);
  }
}

#[test]
fn unit_translation_register_images() {
  assert_eq!((mmu::mair::DEVICE, mmu::mair::NORMAL), (0, 1));
  assert_eq!(mmu::MAIR, 0xff04);
  assert_eq!(mmu::tcr(32), 0x0002_0080_7520); // Both Pi maps span 4 GiB.
  assert_eq!(mmu::tcr(29), 0x0002_0080_7523);
  assert_eq!(mmu::tcr(48), 0x0002_0080_7510);
  assert_eq!(mmu::ttbr0(0xabcd_1234_5678_9abf), 0x1234_5678_9abe);
  assert_eq!(mmu::MMU, 1);
  assert_eq!(mmu::MMU_AND_CACHES, 0x1005);
}

#[test]
#[should_panic(expected = "Missing counter frequency")]
fn diagnostics_zero_frequency_even_with_upper_bits_set() {
  timer::frequency(1 << 32);
}

#[test]
fn diagnostics_reject_unknown_granules_and_partial_enablement() {
  for field in 0..16 {
    let value = 0xffff_ffff_f0ff_ffff | (field << 24);
    assert_eq!(mmu::supports_64k(value), field == 0);
  }
  for bits in 0..8 {
    let value = !0x1005 | (bits & 1) | ((bits & 2) << 1) | ((bits & 4) << 10);
    assert_eq!(mmu::enabled(value), bits == 7);
  }
}

#[test]
fn integration_deadlines_rearm_then_disable() {
  assert_eq!(deadline::check_owner(0), Ok(()));
  assert_eq!(deadline::check_owner(1), Err(TimerError::WrongCore));
  let hz = timer::frequency(1_000_000);
  let at = deadline::after(10, Duration::from_nanos(1001), hz).unwrap();
  let mut queue = Deadlines::<2>::new();
  let mut writes = Vec::new();
  let mut program = |next| writes.push((next, timer::control(next)));
  let later = queue.schedule(10, 30, &mut program).unwrap();
  let first = queue.schedule(10, at, &mut program).unwrap();
  assert_eq!(queue.subscribe(first, 4), 0);
  assert_eq!(queue.expire(12, &mut program), 4);
  assert!(queue.ready(first));
  queue.release(later, &mut program);
  assert_eq!(writes, [(Some(30), 1), (Some(12), 1), (Some(30), 1), (None, 0)]);
}

#[test]
fn stress_queue_recovery_and_register_isolation() {
  let mut queue = Deadlines::<1>::new();
  let mut state = 1_u64;
  for now in 0..100_000 {
    state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
    assert_eq!(mmu::ttbr0(state), (state << 16 >> 17) << 1);
    assert_eq!(mmu::enabled(state), state & 0x1005 == 0x1005);
    let mut ctl = 0;
    let id = queue.schedule(now, now + 1, |next| ctl = timer::control(next)).unwrap();
    assert_eq!(ctl, 1);
    assert_eq!(queue.schedule(now, now + 2, |_| panic!()), Err(TimerError::Full));
    queue.release(id, |next| ctl = timer::control(next));
    assert_eq!(ctl, 0);
  }
}

#[test]
fn performance_no_reprogramming_for_unchanged_earliest_deadline() {
  // Budget: exactly two comparator updates regardless of later alarm churn.
  let mut queue = Deadlines::<2>::new();
  let mut updates = 0;
  let mut program = |next| { black_box(timer::control(next)); updates += 1; };
  let first = queue.schedule(0, 1, &mut program).unwrap();
  for at in 2..100_002 {
    let id = queue.schedule(0, at, &mut program).unwrap();
    queue.release(id, &mut program);
  }
  queue.release(first, &mut program);
  assert_eq!(updates, 2);
}

#[test]
fn performance_host_settings_budget() {
  // Loose regression ceiling: 1 us per settings batch, not a hardware latency claim.
  let start = Instant::now();
  for i in 0..1_000_000 {
    let raw = black_box(i);
    black_box((mmu::ttbr0(raw), mmu::supports_64k(raw), mmu::enabled(raw),
               mmu::tcr(black_box(32)), timer::control(black_box(Some(raw)))));
  }
  let elapsed = start.elapsed();
  eprintln!("1M host settings batches: {elapsed:?}");
  assert!(elapsed < Duration::from_secs(1));
}
