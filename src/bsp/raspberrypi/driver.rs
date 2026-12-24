// SPDX-License-Identifier: MIT OR Apache-2.0
//
// Copyright (c) 2018-2023 Andre Richter <andre.o.richter@gmail.com>
// Copyright (c) 2025 Bryan Maynard <bsgbryan@gmail.com>
// Modified for HOS; based on Rust Raspberry Pi OS Tutorials.

//! RPi drivers

use core::sync::atomic::{
  AtomicBool,
  Ordering,
};

use crate::{
  bsp::device_driver,
  console,
  driver::{driver_manager, DeviceDriverDescriptor},
  interrupt::InterruptController,
};

use super::{interrupt::controller, memory::map::mmio};

/// Clear inherited timer state before routing either IRQ to the boot core.
/// Called with local IRQs masked, after GPIO, PL011 and exception vector setup.
pub fn enable_irqs() {
  crate::time::init();
  PL011_UART.enable_rx_irq();
  controller().enable_sources();
}

pub fn handle_irq() -> Result<(), u32> {
  let core = crate::smp::current_core();
  if core != 0 { return super::handle_worker_irq(core); }
  controller().dispatch(|| {
    let (rx, tx) = PL011_UART.handle_irq();
    if rx { crate::runtime::wake_console(); }
    if tx { crate::runtime::tx_ready(); }
  }, crate::time::handle_irq)
}

static PL011_UART: device_driver::PL011Uart = unsafe { device_driver::PL011Uart::new(mmio::PL011_UART_START) };

#[cfg(feature = "uart_trial")]
pub(crate) fn uart_drops() -> usize { PL011_UART.drops() }

/// Non-transferable access to the asynchronous half of the console writer.
pub(crate) struct Transmitter(core::marker::PhantomData<*mut ()>);

impl Transmitter {
  pub(crate) fn claim() -> Result<Self, &'static str> {
    static OWNER: device_driver::TxOwner = device_driver::TxOwner::new();
    OWNER.claim(crate::smp::current_core())?;
    Ok(Self(core::marker::PhantomData))
  }

  pub(crate) fn try_tx(&self, byte: u8) -> bool {
    let accepted = PL011_UART.try_tx(byte);
    #[cfg(feature = "uart_trial")]
    crate::runtime::trial::COUNTERS.transmit(accepted);
    accepted
  }
  pub(crate) fn arm(&self) -> bool { PL011_UART.arm_tx() }
  pub(crate) fn disarm(&self) { PL011_UART.disarm_tx(); }
}

static GPIO: device_driver::GPIO = unsafe { device_driver::GPIO::new(mmio::GPIO_START) };

// The UART can be configured before the pins are routed, but is not a usable
// console until both steps have completed. Keep boot enumeration in this order.
pub(crate) static CONSOLE: console::Route = console::Route::new(&PL011_UART);

fn publish() -> Result<(), &'static str> { CONSOLE.publish() }

/// # Safety
/// Only core 0 may install the boot plan, after mapping device memory.
pub unsafe fn init() -> Result<(), &'static str> {
  static INSTALLED: AtomicBool = AtomicBool::new(false);
  if INSTALLED.swap(true, Ordering::Relaxed) { return Err("Already initialized"); }
  let plan = driver_manager();
  plan.register_driver(DeviceDriverDescriptor::new(&PL011_UART, None));
  plan.register_driver(DeviceDriverDescriptor::new(&GPIO, Some(publish)));
  Ok(())
}
