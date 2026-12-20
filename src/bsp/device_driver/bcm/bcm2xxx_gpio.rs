// SPDX-License-Identifier: MIT OR Apache-2.0
//
// Copyright (c) 2018-2023 Andre Richter <andre.o.richter@gmail.com>
// Copyright (c) 2025 Bryan Maynard <bsgbryan@gmail.com>
// Modified for HOS; based on Rust Raspberry Pi OS Tutorials.

//! HOS boot route: GPIO14/TXD0 and GPIO15/RXD0, both ALT0.
//! Broadcom BCM2835 ARM Peripherals §6 (GPFSEL1, GPPUD, GPPUDCLK0),
//! BCM2711 ARM Peripherals §5 (GPFSEL1, GPIO_PUP_PDN_CNTRL_REG0).

use crate::{bsp::device_driver::common::Mmio, driver::interface::DeviceDriver};

#[cfg(feature = "bsp_rpi3")]
type Bank = Mmio<0x9c>;
#[cfg(feature = "bsp_rpi4")]
type Bank = Mmio<0xe8>;

// Both pins share a word in each field layout. Replace only that pair.
const fn uart_pair(word: u32, width: u32, pins_per_word: u32, code: u32) -> u32 {
  let shift = (14 % pins_per_word) * width;
  let mask = (1 << (2 * width)) - 1;
  (word & !(mask << shift)) | ((code | (code << width)) << shift)
}

pub struct GPIO(Bank);

impl GPIO {
  /// # Safety
  /// Supply the mapped GPIO bank exclusively to the boot core. No other
  /// writer may change mux or pull state during driver initialization.
  pub const unsafe fn new(base: usize) -> Self { Self(unsafe { Bank::new(base) }) }

  #[cfg(feature = "bsp_rpi3")]
  fn bias(&self) {
    const GPPUD: usize = 0x94;
    const GPPUDCLK0: usize = 0x98;
    // Legacy latch requires setup and hold (150 cycles each). HOS assumes
    // at least 150 MHz for this clock; the system timer is live before IRQs.
    let wait = || crate::time::time_manager().spin_for(core::time::Duration::from_micros(1));
    self.0.write::<GPPUD>(0); // no pull
    wait();
    self.0.write::<GPPUDCLK0>((1 << 14) | (1 << 15));
    wait();
    self.0.write::<GPPUD>(0);
    self.0.write::<GPPUDCLK0>(0);
  }

  #[cfg(feature = "bsp_rpi4")]
  fn bias(&self) {
    const PULL0: usize = 0xe4;
    let inherited = self.0.read::<PULL0>();
    self.0.write::<PULL0>(uart_pair(inherited, 2, 16, 0b01)); // pull up
  }
}

impl DeviceDriver for GPIO {
  fn compatible(&self) -> &'static str { "BCM GPIO" }

  unsafe fn init(&self) -> Result<(), &'static str> {
    const FSEL1: usize = 0x04;
    let inherited = self.0.read::<FSEL1>();
    self.0.write::<FSEL1>(uart_pair(inherited, 3, 10, 0b100));
    self.bias();
    Ok(())
  }
}
