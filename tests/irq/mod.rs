// SPDX-License-Identifier: MIT OR Apache-2.0

mod ipi;

use crate::{
  controllers::{Registers, bcm::Bcm, gic::Gic},
  interrupt::{InterruptController, LocalIrq},
  uart_rx::{RX_INTERRUPTS, RxQueue},
};
use std::{cell::{Cell, RefCell}, collections::BTreeMap, panic::AssertUnwindSafe};

#[derive(Default)]
struct Core {
  masked: Cell<bool>,
  sleeps: Cell<usize>,
  pending: Cell<bool>,
  delivered: Cell<bool>,
}

impl LocalIrq for Core {
  fn masked(&self) -> bool { self.masked.get() }
  fn mask(&self) { assert!(!self.masked.replace(true)); }
  fn unmask(&self) {
    assert!(self.masked.replace(false));
    if self.pending.replace(false) { self.delivered.set(true); }
  }
  fn wait(&self) {
    assert!(self.masked(), "check-to-WFI window must be masked");
    let count = self.sleeps.get() + 1;
    assert!(count <= 2, "lost wakeup");
    self.sleeps.set(count);
    // First wait may return spuriously. On the second a device asserts IRQ.
    if count == 2 { self.pending.set(true); }
  }
}

#[test]
fn critical_sections_restore_mask_on_nesting_and_unwind() {
  let core = Core::default();
  core.with_masked(|| {
    assert!(core.masked());
    core.with_masked(|| assert!(core.masked()));
    assert!(core.masked());
  });
  assert!(!core.masked());
  let result = std::panic::catch_unwind(AssertUnwindSafe(|| core.with_masked(|| panic!("exit"))));
  assert!(result.is_err());
  assert!(!core.masked());
  core.mask();
  core.with_masked(|| assert!(core.masked()));
  assert!(core.masked());
}

#[test]
fn ready_data_skips_idle_and_preserves_irq_state() {
  let core = Core::default();
  assert_eq!(core.wait_for(|| { assert!(core.masked()); Some(42) }), 42);
  assert!(!core.masked());
  assert_eq!(core.sleeps.get(), 0);
}

#[test]
fn interrupt_between_empty_check_and_wait_is_not_lost() {
  let core = Core::default();
  core.wait_for(|| {
    assert!(core.masked());
    if core.delivered.get() { return Some(()); }
    core.pending.set(true);
    None
  });
  assert_eq!(core.sleeps.get(), 1);
  assert!(!core.masked());
}

#[test]
fn spurious_wakeup_rechecks_queue_before_waiting_again() {
  let core = Core::default();
  core.wait_for(|| core.delivered.get().then_some(()));
  assert_eq!(core.sleeps.get(), 2);
  assert!(!core.masked());
}

#[test]
#[should_panic(expected = "Blocking wait requires enabled IRQs")]
fn blocking_in_irq_context_is_rejected() {
  let core = Core::default();
  core.mask();
  core.wait_for(|| Some(()));
}

fn receive<const N: usize>(queue: &mut RxQueue<N>, bytes: &[u8]) {
  let mut input = bytes.iter().copied();
  queue.service(0x10, |_| panic!("RX clears on drain"), || input.next());
  assert_eq!(input.next(), None);
}

#[test]
fn queue_wraps_at_full_capacity_and_preserves_byte_order() {
  let mut queue = RxQueue::<4>::default();
  assert_eq!(queue.pop(), None);
  receive(&mut queue, b"ab\r\n");
  assert_eq!(queue.pop(), Some('a'));
  assert_eq!(queue.pop(), Some('b'));
  receive(&mut queue, &[0, 255]);
  assert_eq!(std::iter::from_fn(|| queue.pop()).collect::<String>(), "\n\n\0\u{ff}");
  assert_eq!(queue.dropped(), 0);
}

#[test]
fn overflow_drains_hardware_drops_newest_and_recovers_after_clear() {
  let mut queue = RxQueue::<2>::new();
  receive(&mut queue, b"abcd");
  assert_eq!(queue.dropped(), 2);
  assert_eq!(queue.pop(), Some('a'));
  assert_eq!(queue.pop(), Some('b'));
  receive(&mut queue, b"e");
  queue.clear();
  assert_eq!(queue.pop(), None);
  receive(&mut queue, b"f");
  assert_eq!(queue.pop(), Some('f'));
  assert_eq!(queue.dropped(), 2);
}

#[test]
fn timeout_only_and_combined_irqs_acknowledge_only_timeout_before_drain() {
  assert_eq!(RX_INTERRUPTS, 0x50);
  for status in [0x40, 0x50, 0x7ff] {
    let mut queue = RxQueue::<4>::new();
    let cleared = Cell::new(0);
    let mut bytes = b"z".iter().copied();
    queue.service(status, |bits| cleared.set(bits), || {
      assert_eq!(cleared.get(), 0x40);
      bytes.next()
    });
    assert_eq!(queue.pop(), Some('z'));
    assert_eq!(queue.pop(), None);
  }
}

#[test]
fn unrelated_and_empty_interrupts_produce_no_data() {
  let mut queue = RxQueue::<1>::new();
  for status in [0, 0x20, 0x7af] {
    queue.service(status, |_| panic!("unrelated clear"), || panic!("unrelated read"));
  }
  receive(&mut queue, b"");
  assert_eq!(queue.pop(), None);
}

#[test]
fn continuous_input_is_serviced_in_bounded_batches() {
  let mut queue = RxQueue::<64>::new();
  let mut bytes = (0..40).map(|i| b'A' + i);
  queue.service(0x10, |_| unreachable!(), || bytes.next());
  assert_eq!(bytes.len(), 8);
  queue.service(0x10, |_| unreachable!(), || bytes.next());
  for i in 0..40 { assert_eq!(queue.pop(), Some((b'A' + i) as char)); }
  assert_eq!(queue.pop(), None);
}

#[derive(Debug, PartialEq)]
enum Op { Read(usize), Write(usize, u32), Sync, Uart, Timer }
use Op::*;

#[derive(Default)]
struct Bus {
  values: RefCell<BTreeMap<usize, u32>>,
  ops: RefCell<Vec<Op>>,
}

impl Registers for Bus {
  fn read(&self, addr: usize) -> u32 {
    self.ops.borrow_mut().push(Read(addr));
    *self.values.borrow().get(&addr).unwrap_or(&0)
  }
  fn write(&self, addr: usize, value: u32) {
    self.ops.borrow_mut().push(Write(addr, value));
    self.values.borrow_mut().insert(addr, value);
  }
  fn sync(&self) { self.ops.borrow_mut().push(Sync); }
}

#[test]
fn bcm_clears_and_enables_boot_mailbox_zero_and_routes_uart_and_physical_timer() {
  let ctl = Bcm(Bus::default());
  ctl.0.values.borrow_mut().insert(0x4000_000c, 0xf);
  ctl.enable_sources();
  assert_eq!(ctl.0.ops.take(), [
    Write(0x3f00_b21c, u32::MAX), Write(0x3f00_b220, u32::MAX), Write(0x3f00_b224, 0xff),
    Sync, Write(0x4000_00c0, u32::MAX), Sync, Write(0x4000_0050, 1), Sync,
    Write(0x4000_0040, 2), Read(0x4000_000c), Write(0x4000_000c, 0xc), Sync,
    Write(0x3f00_b214, 1 << 25), Sync,
  ]);
}

#[test]
fn bcm_dispatches_pending_uart_and_distinguishes_spurious_from_unknown() {
  let ctl = Bcm(Bus::default());
  assert_eq!(ctl.dispatch(|| unreachable!(), || unreachable!()), Ok(()));
  ctl.0.values.borrow_mut().insert(0x4000_0060, 0x100);
  assert_eq!(ctl.dispatch(|| unreachable!(), || unreachable!()), Ok(()));
  ctl.0.values.borrow_mut().insert(0x4000_0060, 0x104);
  assert_eq!(ctl.dispatch(|| unreachable!(), || unreachable!()), Err(4));
  ctl.0.values.borrow_mut().insert(0x4000_0060, 0x100);
  ctl.0.values.borrow_mut().insert(0x3f00_b200, 4);
  assert_eq!(ctl.dispatch(|| unreachable!(), || unreachable!()), Err(4));
  ctl.0.values.borrow_mut().insert(0x3f00_b208, 1 << 25);
  ctl.0.ops.take();
  ctl.dispatch(|| ctl.0.ops.borrow_mut().push(Uart), || unreachable!()).unwrap();
  assert_eq!(ctl.0.ops.take(), [Read(0x4000_0060), Sync, Read(0x3f00_b208), Sync, Uart, Sync]);
}

#[test]
fn gic_programs_spi_121_level_priority_and_cpu_without_changing_neighbors() {
  let ctl = Gic(Bus::default());
  ctl.0.values.borrow_mut().extend([
    (0xff84_141c, 0xabcd_1234), (0xff84_1004, 6), (0xff84_1c24, u32::MAX),
    (0xff84_1498, 0xaabb_ccdd), (0xff84_1898, 0x1122_3344), (0xff84_1400, 0xabcd_ff12),
  ]);
  ctl.enable_sources();
  let regs = ctl.0.values.borrow();
  for bank in 0..7 { assert_eq!(regs[&(0xff84_1180 + bank * 4)], u32::MAX); }
  assert!(!regs.contains_key(&0xff84_119c));
  assert_eq!(regs[&0xff84_1f10], 0xff00);
  assert_eq!(regs[&0xff84_1400], 0xabcd_4012);
  assert!(!regs.contains_key(&0xff84_1800));
  assert_eq!(regs[&0xff84_1280], 1 << 30);
  assert_eq!(regs[&0xff84_1100], 1 << 30);
  assert_eq!(regs[&0xff84_141c], 0xab40_1234);
  assert!(!regs.contains_key(&0xff84_181c));
  assert_eq!(regs[&0xff84_1290], 1 << 25);
  assert_eq!(regs[&0xff84_1c24], u32::MAX ^ (2 << 18));
  assert_eq!(regs[&0xff84_1498], 0xaabb_80dd);
  assert_eq!(regs[&0xff84_1898], 0x1122_0144);
  assert_eq!(regs[&0xff84_1110], 1 << 25);
  assert_eq!(regs[&0xff84_2004], 0xff);
  let ops = ctl.0.ops.take();
  assert!(ops.starts_with(&[Write(0xff84_2000, 0), Write(0xff84_1000, 0), Sync]));
  assert!(ops.ends_with(&[Sync, Write(0xff84_1000, 1), Write(0xff84_2000, 1), Sync]));
}

#[test]
fn gic_completes_original_token_after_service_even_for_unexpected_sources() {
  let ctl = Gic(Bus::default());
  ctl.0.values.borrow_mut().insert(0xff84_200c, 153);
  ctl.dispatch(|| ctl.0.ops.borrow_mut().push(Uart), || unreachable!()).unwrap();
  assert_eq!(ctl.0.ops.take(), [Read(0xff84_200c), Uart, Sync, Write(0xff84_2010, 153), Sync]);
  ctl.0.values.borrow_mut().insert(0xff84_200c, 0x803);
  assert_eq!(ctl.dispatch(|| unreachable!(), || unreachable!()), Err(3));
  assert_eq!(ctl.0.ops.take(), [Read(0xff84_200c), Sync, Write(0xff84_2010, 0x803), Sync]);
}

#[test]
fn gic_special_ids_are_not_completed_or_delivered() {
  let ctl = Gic(Bus::default());
  for id in 1020..=1023 {
    ctl.0.values.borrow_mut().insert(0xff84_200c, id);
    assert_eq!(ctl.dispatch(|| unreachable!(), || unreachable!()), Ok(()));
    assert_eq!(ctl.0.ops.take(), [Read(0xff84_200c)]);
  }
}

#[test]
fn bcm_timer_does_not_need_a_gpu_interrupt() {
  let ctl = Bcm(Bus::default());
  ctl.0.values.borrow_mut().insert(0x4000_0060, 2);
  ctl.dispatch(|| unreachable!(), || ctl.0.ops.borrow_mut().push(Timer)).unwrap();
  assert_eq!(ctl.0.ops.take(), [Read(0x4000_0060), Timer, Sync]);
}

#[test]
fn bcm_dispatches_both_sources_in_one_entry() {
  let ctl = Bcm(Bus::default());
  ctl.0.values.borrow_mut().extend([(0x4000_0060, 0x102), (0x3f00_b208, 1 << 25)]);
  ctl.dispatch(|| ctl.0.ops.borrow_mut().push(Uart), || ctl.0.ops.borrow_mut().push(Timer)).unwrap();
  assert_eq!(ctl.0.ops.take(), [Read(0x4000_0060), Timer, Sync, Read(0x3f00_b208), Sync, Uart, Sync]);
}

#[test]
fn gic_timer_ppi_is_serviced_before_eoi() {
  let ctl = Gic(Bus::default());
  ctl.0.values.borrow_mut().insert(0xff84_200c, 30);
  ctl.dispatch(|| unreachable!(), || ctl.0.ops.borrow_mut().push(Timer)).unwrap();
  assert_eq!(ctl.0.ops.take(), [Read(0xff84_200c), Timer, Sync, Write(0xff84_2010, 30), Sync]);
}
