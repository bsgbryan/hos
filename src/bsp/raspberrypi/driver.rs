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
  driver as generic_driver,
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

/// Non-transferable access to the asynchronous half of the console writer.
pub(crate) struct Transmitter(core::marker::PhantomData<*mut ()>);

impl Transmitter {
  pub(crate) fn claim() -> Result<Self, &'static str> {
    static OWNER: device_driver::TxOwner = device_driver::TxOwner::new();
    OWNER.claim(crate::smp::current_core())?;
    Ok(Self(core::marker::PhantomData))
  }

  pub(crate) fn try_tx(&self, byte: u8) -> bool { PL011_UART.try_tx(byte) }
  pub(crate) fn arm(&self) -> bool { PL011_UART.arm_tx() }
  pub(crate) fn disarm(&self) { PL011_UART.disarm_tx(); }
}

static GPIO: device_driver::GPIO = unsafe { device_driver::GPIO::new(mmio::GPIO_START) };

// This must only be called after a succesful UART driver init
fn post_uart_init() -> Result<(), &'static str> {
  console::register_console(&PL011_UART);
  Ok(())
}

// This must only be called after a successful GPIO driver init
fn post_gpio_init() -> Result<(), &'static str> {
  GPIO.map_pl011_uart();
  Ok(())
}

fn driver_uart() -> Result<(), &'static str> {
  let uart_descriptor = generic_driver::DeviceDriverDescriptor::new(
    &PL011_UART,
    Some(post_uart_init),
  );

  generic_driver::driver_manager().register_driver(uart_descriptor);

  Ok(())
}

fn driver_gpio() -> Result<(), &'static str> {
  let gpio_descriptor = generic_driver::DeviceDriverDescriptor::new(
    &GPIO,
    Some(post_gpio_init),
  );

  generic_driver::driver_manager().register_driver(gpio_descriptor);

  Ok(())
}

pub unsafe fn init() -> Result<(), &'static str> {
  static INIT_DONE: AtomicBool = AtomicBool::new(false);

  if INIT_DONE.load(Ordering::Relaxed) {
    return Err("Already initialized");
  }

  driver_uart()?;
  driver_gpio()?;

  INIT_DONE.store(true, Ordering::Relaxed);

  Ok(())
}
