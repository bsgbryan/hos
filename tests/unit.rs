// SPDX-License-Identifier: MIT OR Apache-2.0
//! Host tests of the same primitives used in the bare-metal image.

#[path = "../src/interrupt.rs"]
mod interrupt;
#[path = "../src/channel.rs"]
mod channel;
#[path = "../src/memory/arena.rs"]
mod arena;
#[path = "../src/memory/pool.rs"]
mod pool;
#[path = "../src/memory/fdt.rs"]
mod fdt;
#[path = "../src/memory/physical.rs"]
mod physical;

#[test]
fn guard_requires_level_three_translation_faults_for_both_accesses() {
  assert_eq!(check_translation(0, Unmapped, 15, 15), Ok(()));
  for bad in [0, 1, 13, 31, 0xff00_0000_0000_0000] {
    assert!(check_translation(0, Unmapped, bad, 15).is_err());
    assert!(check_translation(0, Unmapped, 15, bad).is_err());
  }
}

#[path = "../src/bsp/raspberrypi/interrupt.rs"]
mod controllers;
#[path = "../src/bsp/device_driver/uart_rx.rs"]
mod uart_rx;
#[path = "../src/bsp/device_driver/uart_tx.rs"]
mod uart_tx;
#[path = "../src/block.rs"]
mod block;
#[path = "../src/ecs.rs"]
mod ecs;
#[path = "../src/sim.rs"]
mod sim;
#[path = "../apps/adventure/src/adventure.rs"]
mod adventure;
#[path = "../apps/adventure/src/scene.rs"]
mod scene;
#[path = "../src/raster.rs"]
mod raster;
#[path = "../apps/explorer/src/explorer.rs"]
mod explorer;
#[path = "../apps/explorer/src/library.rs"]
mod library;
#[path = "../apps/explorer/src/reader.rs"]
mod reader;
#[path = "../src/graphics.rs"]
mod graphics;
#[path = "../src/fs.rs"]
mod fs;
#[path = "../src/io.rs"]
mod io;
mod irq;
#[path = "../src/runtime/scheduler.rs"]
mod scheduler;
#[path = "../src/runtime/trial.rs"]
mod trial;
#[path = "../src/runtime/echo.rs"]
mod echo;
mod runtime;
#[path = "../src/time/deadline.rs"]
mod deadline;
mod time;

#[path = "../src/common.rs"]
mod common;
#[path = "../src/synchronization.rs"]
mod synchronization;
#[path = "../src/smp.rs"]
mod smp;

#[test]
fn shared_lock_serializes_updates_and_releases_after_unwind() {
  let lock = synchronization::SpinLock::new(0);
  std::thread::scope(|scope| {
    for _ in 0..4 {
      scope.spawn(|| for _ in 0..1000 { lock.lock(|value| *value += 1); });
    }
  });
  assert!(std::panic::catch_unwind(AssertUnwindSafe(|| lock.lock(|_| panic!("test")))).is_err());
  assert_eq!(lock.lock(|v| *v), 4000);
}


// Exercise the real driver manager without a serial device on the host.
use std::println as info;

#[path = "../src/driver.rs"]
mod driver;

use common::{*, BootMapping::*};
use std::{num::NonZeroU32, panic::AssertUnwindSafe, time::Duration};
use synchronization::{BootLock, interface::Mutex};

#[test]
fn drivers_initialize_in_order_and_publish_only_after_success() {
  use driver::{DeviceDriverDescriptor, DriverManager, interface::DeviceDriver};
  use std::sync::Mutex as Log;
  static EVENTS: Log<Vec<&str>> = Log::new(Vec::new());

  struct Device(&'static str);
  impl DeviceDriver for Device {
    fn compatible(&self) -> &'static str { self.0 }
    unsafe fn init(&self) -> Result<(), &'static str> {
      EVENTS.lock().unwrap().push(self.0);
      if self.0 == "broken" { Err("init failed") } else { Ok(()) }
    }
  }
  fn publish() -> Result<(), &'static str> {
    EVENTS.lock().unwrap().push("publish");
    Ok(())
  }

  let manager = DriverManager::new();
  manager.register_driver(DeviceDriverDescriptor::new(&Device("uart"), Some(publish)));
  manager.register_driver(DeviceDriverDescriptor::new(&Device("gpio"), None));
  manager.register_driver(DeviceDriverDescriptor::new(&Device("broken"), Some(publish)));
  manager.register_driver(DeviceDriverDescriptor::new(&Device("skipped"), None));
  let result = std::panic::catch_unwind(AssertUnwindSafe(|| manager.init_drivers()));
  assert!(result.is_err());
  assert_eq!(*EVENTS.lock().unwrap(), ["uart", "publish", "gpio", "broken"]);
}

#[test]
fn global_driver_manager_has_stable_identity() {
  assert!(std::ptr::eq(driver::driver_manager(), driver::driver_manager()));
  driver::driver_manager().enumerate();
}

#[test]
fn accepts_initial_and_active_downward_stack() {
  for sp in [0x80000, 0x7ff00, 0x10010] {
    assert_eq!(check_stack(0x10000, 0x80000, sp, 0x80000), Ok(()));
  }
}

#[test]
fn rejects_exhausted_reversed_or_displaced_stack() {
  for sp in [0, 0xfff0, 0x10000] {
    assert!(check_stack(0x10000, 0x80000, sp, 0x80000).is_err());
  }
  for (bottom, top, sp, code) in [
    (0, 128, 0, 128), (16, 128, 0, 128), (0, 128, 144, 128),
    (128, 16, 32, 16), (0, 128, 64, 144), (0, 128, 64, 112),
  ] {
    assert!(check_stack(bottom, top, sp, code).is_err());
  }
}

#[test]
fn rejects_misaligned_stack_and_bounds() {
  assert!(check_stack(1, 128, 64, 128).is_err());
  assert!(check_stack(0, 120, 64, 120).is_err());
  assert!(check_stack(0, 128, 72, 128).is_err());
}

#[test]
fn accepts_identity_pages_with_attributes_and_offsets() {
  let ram = 0xff00_0000_0007_f000;
  assert!(check_translation(0x7ffff, Ram, ram, ram).is_ok());
  assert!(check_translation(0x80000, Code, 0xff00_0000_0008_0000, 0x1f).is_ok());
  let uart = 0x0400_0000_fe20_1000;
  assert!(check_translation(0xfe20_1000, Device, uart, uart).is_ok());
}

#[test]
fn rejects_faults_wrong_pages_and_wrong_permissions() {
  let ram = 0xff00_0000_0000_0000;
  for (mapping, read, write) in [
    (Ram, 1, ram), (Ram, ram, 1), (Code, 1, 0x1f), (Code, ram, ram),
    (Ram, ram | 0x1000, ram), (Ram, ram, ram | 0x1000), (Code, ram, 0x0f),
    (Device, ram, ram), (Ram, 0x0400_0000_0000_0000, ram),
  ] {
    assert!(check_translation(0, mapping, read, write).is_err());
  }
}

#[test]
fn timer_handles_zero_whole_and_fractional_seconds() {
  let hz = NonZeroU32::new(3).unwrap();
  assert_eq!(counter_duration(0, hz), Duration::ZERO);
  assert_eq!(counter_duration(6, hz), Duration::from_secs(2));
  assert_eq!(counter_duration(8, hz), Duration::new(2, 666_666_666));
}

#[test]
fn timer_does_not_overflow_on_long_uptime() {
  for hz in [1, 19_200_000, 62_500_000, u32::MAX] {
    let ticks = u64::MAX - 1;
    let duration = counter_duration(ticks, NonZeroU32::new(hz).unwrap());
    assert_eq!(duration.as_nanos(), u128::from(ticks) * 1_000_000_000 / u128::from(hz));
  }
}

#[test]
fn layout_sizes_round_up_in_the_selected_unit() {
  for (bytes, size, unit) in [
    (0, 0, "Byte"), (1023, 1023, "Byte"), (1024, 1, "KiB"),
    (65536, 64, "KiB"), (65537, 65, "KiB"), (1 << 20, 1, "MiB"),
    (0x1010000, 17, "MiB"), ((1 << 30) + 1, 2, "GiB"),
  ] {
    assert_eq!(size_human_readable_ceil(bytes), (size, unit));
  }
}

#[test]
fn boot_lock_keeps_mutations_and_releases_after_callback() {
  let state = BootLock::new(0);
  state.lock(|value| *value += 1);
  assert_eq!(state.lock(|value| *value), 1);
}

#[test]
fn reentry_cannot_alias_or_leave_lock_stuck_after_unwind() {
  let state = BootLock::new(0);
  let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
    state.lock(|_| state.lock(|value| *value = 1));
  }));
  assert!(result.is_err());
  assert_eq!(state.lock(|value| *value), 0);
}
