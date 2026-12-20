// SPDX-License-Identifier: MIT OR Apache-2.0
//
// Copyright (c) 2018-2023 Andre Richter <andre.o.richter@gmail.com>
// Copyright (c) 2025 Bryan Maynard <bsgbryan@gmail.com>
// Modified for HOS; based on Rust Raspberry Pi OS Tutorials.

//! GPIO driver

use crate::{
  bsp::device_driver::common::Mmio,
  driver,
  synchronization::{BootLock, interface::Mutex},
};

// BCM2835 ARM Peripherals §6 and BCM2711 ARM Peripherals §5 (GPIO).
const GPFSEL1: usize = 0x04;
const UART_FIELDS: u32 = (0b111 << 12) | (0b111 << 15);
const UART_ALT0: u32 = (0b100 << 12) | (0b100 << 15);

#[cfg(feature = "bsp_rpi3")]
type Registers = Mmio<0x9c>;
#[cfg(feature = "bsp_rpi4")]
type Registers = Mmio<0xe8>;

struct GPIOInner {
  registers: Registers,
}

pub struct GPIO {
  inner: BootLock<GPIOInner>,
}

impl GPIOInner {
  #[cfg(feature = "bsp_rpi3")]
  fn configure_pulls(&mut self) {
    use core::time::Duration;
    const GPPUD: usize = 0x94;
    const GPPUDCLK0: usize = 0x98;
    const DELAY: Duration = Duration::from_micros(1);

    self.registers.write::<GPPUD>(0);
    crate::time::time_manager().spin_for(DELAY);
    self.registers.write::<GPPUDCLK0>((1 << 14) | (1 << 15));
    crate::time::time_manager().spin_for(DELAY);
    self.registers.write::<GPPUD>(0);
    self.registers.write::<GPPUDCLK0>(0);
  }

  #[cfg(feature = "bsp_rpi4")]
  fn configure_pulls(&mut self) {
    const GPIO_PUP_PDN_CNTRL_REG0: usize = 0xe4;
    // Preserve the existing full-register write: pull up 14/15, no pulls on 0–13.
    self.registers.write::<GPIO_PUP_PDN_CNTRL_REG0>((1 << 28) | (1 << 30));
  }

  fn map_pl011_uart(&mut self) {
    // ALT0: GPIO14 TXD0, GPIO15 RXD0. Leave other pin functions untouched.
    let old = self.registers.read::<GPFSEL1>();
    self.registers.write::<GPFSEL1>((old & !UART_FIELDS) | UART_ALT0);
    self.configure_pulls();
  }
}

impl GPIO {
  pub const COMPATIBLE: &'static str = "BCM GPIO";

  /// # Safety
  /// The caller must provide the uniquely owned, mapped GPIO register block.
  pub const unsafe fn new(mmio_start_addr: usize) -> Self {
    Self {
      inner: BootLock::new(GPIOInner {
        registers: unsafe { Registers::new(mmio_start_addr) },
      }),
    }
  }

  pub fn map_pl011_uart(&self) {
    self.inner.lock(|i| i.map_pl011_uart())
  }
}

impl driver::interface::DeviceDriver for GPIO {
  fn compatible(&self) -> &'static str { Self::COMPATIBLE }
}
