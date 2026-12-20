// SPDX-License-Identifier: MIT OR Apache-2.0
//
// Copyright (c) 2018-2023 Andre Richter <andre.o.richter@gmail.com>
// Copyright (c) 2025 Bryan Maynard <bsgbryan@gmail.com>
// Modified for HOS; based on Rust Raspberry Pi OS Tutorials.

//! Fixed boot plan. Freeze before touching hardware: a failed step may have
//! irreversible side effects, so neither partial retries nor late joins are safe.

use crate::{info, synchronization::{BootLock, interface::Mutex}};

pub mod interface {
  pub trait DeviceDriver {
    fn compatible(&self) -> &'static str;
    /// # Safety
    /// Boot core only, once, with device mappings live and IRQs masked.
    unsafe fn init(&self) -> Result<(), &'static str>;
  }
}

type Hook = unsafe fn() -> Result<(), &'static str>;

#[derive(Clone, Copy)]
pub struct DeviceDriverDescriptor {
  device: &'static (dyn interface::DeviceDriver + Sync),
  after: Option<Hook>,
}

impl DeviceDriverDescriptor {
  pub const fn new(device: &'static (dyn interface::DeviceDriver + Sync), after: Option<Hook>) -> Self {
    Self { device, after }
  }
}

type Steps = [Option<DeviceDriverDescriptor>; 5];
struct Plan {
  steps: Steps,
  frozen: bool,
}

pub struct DriverManager(BootLock<Plan>);

pub fn driver_manager() -> &'static DriverManager {
  static BOOT: DriverManager = DriverManager::new();
  &BOOT
}

impl Default for DriverManager {
  fn default() -> Self { Self::new() }
}

impl DriverManager {
  pub const fn new() -> Self {
    Self(BootLock::new(Plan { steps: [None; 5], frozen: false }))
  }

  pub fn register_driver(&self, step: DeviceDriverDescriptor) {
    self.0.lock(|plan| {
      assert!(!plan.frozen, "driver plan already started");
      let slot = plan.steps.iter_mut().find(|slot| slot.is_none()).expect("driver plan full");
      *slot = Some(step);
    });
  }

  pub fn init_drivers(&self) {
    let steps = self.0.lock(|plan| {
      assert!(!plan.frozen, "driver plan already started");
      plan.frozen = true;
      plan.steps
    });
    // Never hold a registry borrow across hardware, callbacks or diagnostics.
    for step in steps.into_iter().flatten() {
      let name = step.device.compatible();
      // SAFETY: kernel_init runs the frozen BSP plan before IRQs or workers.
      unsafe { step.device.init() }.unwrap_or_else(|e| panic!("Error initializing {name} driver: {e}"));
      if let Some(after) = step.after {
        unsafe { after() }.unwrap_or_else(|e| panic!("Error during {name} driver post-init callback: {e}"));
      }
    }
  }

  pub fn enumerate(&self) {
    let steps = self.0.lock(|plan| plan.steps);
    for (index, step) in steps.into_iter().flatten().enumerate() {
      info!("\t{}: {}", index + 1, step.device.compatible());
    }
  }
}
