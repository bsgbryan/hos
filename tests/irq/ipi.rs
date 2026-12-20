// SPDX-License-Identifier: MIT OR Apache-2.0

use super::{AssertUnwindSafe, Bcm, Bus, Gic, InterruptController, Op::*};

#[test]
fn boot_notifications_are_ordered_and_target_only_core_zero() {
  let bcm = Bcm(Bus::default());
  bcm.notify_boot();
  assert_eq!(bcm.0.ops.take(), [Sync, Write(0x4000_0080, 1), Sync]);
  let gic = Gic(Bus::default());
  gic.notify_boot();
  assert_eq!(gic.0.ops.take(), [Sync, Write(0xff84_1f00, 0x0001_0001), Sync]);
}

#[test]
fn bcm_boot_acknowledges_only_observed_bits_even_with_unknown_local_sources() {
  let ctl = Bcm(Bus::default());
  for (local, bits, result) in [(0x10, 1, Ok(())), (0x10, 0, Ok(())), (0x34, 0x8000_0001, Err(0x24))] {
    ctl.0.values.borrow_mut().extend([(0x4000_0060, local), (0x4000_00c0, bits)]);
    assert_eq!(ctl.dispatch(|| unreachable!(), || unreachable!()), result);
    assert_eq!(ctl.0.ops.take(), [
      Read(0x4000_0060), Read(0x4000_00c0), Sync, Write(0x4000_00c0, bits), Sync,
    ]);
  }
}

#[test]
fn bcm_boot_acknowledges_mailbox_and_services_both_level_sources_in_one_snapshot() {
  let ctl = Bcm(Bus::default());
  ctl.0.values.borrow_mut().extend([
    (0x4000_0060, 0x112), (0x4000_00c0, 1), (0x3f00_b208, 1 << 25),
  ]);
  ctl.dispatch(|| ctl.0.ops.borrow_mut().push(Uart), || ctl.0.ops.borrow_mut().push(Timer)).unwrap();
  assert_eq!(ctl.0.ops.take(), [
    Read(0x4000_0060), Read(0x4000_00c0), Sync, Write(0x4000_00c0, 1), Sync,
    Timer, Sync, Read(0x3f00_b208), Sync, Uart, Sync,
  ]);
}

#[test]
fn gic_boot_completes_each_sgi_with_sender_intact_between_device_irqs() {
  let ctl = Gic(Bus::default());
  for token in [0x401, 30, 0x801, 0xc01, 153, 1] {
    ctl.0.values.borrow_mut().insert(0xff84_200c, token);
    ctl.dispatch(|| ctl.0.ops.borrow_mut().push(Uart), || ctl.0.ops.borrow_mut().push(Timer)).unwrap();
    let mut expected = vec![Read(0xff84_200c)];
    match token {
      30 => expected.push(Timer),
      153 => expected.push(Uart),
      _ => (),
    }
    expected.extend([Sync, Write(0xff84_2010, token), Sync]);
    assert_eq!(ctl.0.ops.take(), expected);
  }
}

#[test]
fn bcm_enables_only_the_workers_mailbox_zero_after_clearing_stale_bits() {
  let ctl = Bcm(Bus::default());
  for (core, timer, clear, control) in [
    (1, 0x4000_0044, 0x4000_00d0, 0x4000_0054),
    (2, 0x4000_0048, 0x4000_00e0, 0x4000_0058),
    (3, 0x4000_004c, 0x4000_00f0, 0x4000_005c),
  ] {
    ctl.enable_worker(core);
    assert_eq!(ctl.0.ops.take(), [Write(timer, 0), Write(clear, u32::MAX), Sync, Write(control, 1), Sync]);
  }
}

#[test]
fn notifications_are_ordered_and_target_exactly_one_worker() {
  let bcm = Bcm(Bus::default());
  let gic = Gic(Bus::default());
  for (core, mailbox, sgi) in [
    (1, 0x4000_0090, 0x0002_0001),
    (2, 0x4000_00a0, 0x0004_0001),
    (3, 0x4000_00b0, 0x0008_0001),
  ] {
    bcm.send_ipi(core);
    assert_eq!(bcm.0.ops.take(), [Sync, Write(mailbox, 1), Sync]);
    gic.send_ipi(core);
    assert_eq!(gic.0.ops.take(), [Sync, Write(0xff84_1f00, sgi), Sync]);
  }
}

#[test]
fn bcm_clears_observed_mailbox_bits_even_with_an_unexpected_source() {
  let ctl = Bcm(Bus::default());
  for (core, source, clear) in [
    (1, 0x4000_0064, 0x4000_00d0),
    (2, 0x4000_0068, 0x4000_00e0),
    (3, 0x4000_006c, 0x4000_00f0),
  ] {
    for (local, bits, result) in [(0x10, 1, Ok(())), (0x132, 0x8000_0001, Err(0x122))] {
      ctl.0.values.borrow_mut().extend([(source, local), (clear, bits)]);
      assert_eq!(ctl.handle_worker_irq(core), result);
      assert_eq!(ctl.0.ops.take(), [Read(source), Read(clear), Sync, Write(clear, bits), Sync]);
    }
  }
}

#[test]
fn bcm_spurious_and_unrelated_irqs_leave_mailboxes_untouched() {
  let ctl = Bcm(Bus::default());
  for (local, result) in [(0, Ok(())), (2, Err(2)), (0x120, Err(0x120))] {
    ctl.0.values.borrow_mut().insert(0x4000_0068, local);
    assert_eq!(ctl.handle_worker_irq(2), result);
    assert_eq!(ctl.0.ops.take(), [Read(0x4000_0068)]);
  }
}

#[test]
fn gic_worker_uses_only_cpu_and_banked_registers_and_preserves_neighbor_priorities() {
  let ctl = Gic(Bus::default());
  for core in 1..=3 {
    ctl.0.values.borrow_mut().insert(0xff84_1400, 0xabcd_ff12);
    ctl.enable_worker(core);
    assert_eq!(ctl.0.ops.take(), [
      Write(0xff84_2000, 0), Sync, Write(0xff84_1180, 0xffff_0000),
      Write(0xff84_1f10, 0xff00), Read(0xff84_1400), Write(0xff84_1400, 0xabcd_4012),
      Write(0xff84_2004, 0xff), Sync, Write(0xff84_2000, 1), Sync,
    ]);
  }
}

#[test]
fn gic_worker_accepts_only_sgi_one_and_completes_the_full_token_once() {
  let ctl = Gic(Bus::default());
  for (token, result) in [
    (1, Ok(())), (0xc01, Ok(())), (0x802, Err(2)), (0, Err(0)),
    (30, Err(30)), (153, Err(153)), (1019, Err(1019)),
  ] {
    ctl.0.values.borrow_mut().insert(0xff84_200c, token);
    assert_eq!(ctl.handle_worker_irq(1), result);
    assert_eq!(ctl.0.ops.take(), [Read(0xff84_200c), Sync, Write(0xff84_2010, token), Sync]);
  }
}

#[test]
fn gic_worker_does_not_complete_special_ids() {
  let ctl = Gic(Bus::default());
  for id in 1020..=1023 {
    ctl.0.values.borrow_mut().insert(0xff84_200c, id);
    assert_eq!(ctl.handle_worker_irq(3), Ok(()));
    assert_eq!(ctl.0.ops.take(), [Read(0xff84_200c)]);
  }
}

#[test]
fn invalid_workers_are_rejected_before_any_register_access() {
  let bcm = Bcm(Bus::default());
  let gic = Gic(Bus::default());
  for core in [0, 4, usize::MAX] {
    let calls: [&dyn Fn(); 6] = [
      &|| bcm.enable_worker(core), &|| bcm.send_ipi(core), &|| { let _ = bcm.handle_worker_irq(core); },
      &|| gic.enable_worker(core), &|| gic.send_ipi(core), &|| { let _ = gic.handle_worker_irq(core); },
    ];
    for call in calls {
      assert!(std::panic::catch_unwind(AssertUnwindSafe(call)).is_err());
    }
    assert!(bcm.0.ops.take().is_empty());
    assert!(gic.0.ops.take().is_empty());
  }
}
