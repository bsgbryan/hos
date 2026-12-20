// SPDX-License-Identifier: MIT OR Apache-2.0
//
// Copyright (c) 2018-2023 Andre Richter <andre.o.richter@gmail.com>
// Copyright (c) 2025 Bryan Maynard <bsgbryan@gmail.com>
// Modified for HOS; based on Rust Raspberry Pi OS Tutorials.

//! PL011 UART driver

use core::fmt;

use crate::{
  bsp::device_driver::{common::Mmio, uart_rx::{RxQueue, RX_INTERRUPTS}, uart_tx},
  exception::asynchronous::Local,
  interrupt::LocalIrq,
  console,
  cpu,
  driver,
  synchronization::{
    BootLock,
    self,
  },
};

// Arm PrimeCell UART (PL011), DDI 0183, chapter 3: register summary.
const DR: usize = 0x00;
const FR: usize = 0x18;
const IBRD: usize = 0x24;
const FBRD: usize = 0x28;
const LCR_H: usize = 0x2c;
const CR: usize = 0x30;
const IFLS: usize = 0x34;
const IMSC: usize = 0x38;
const MIS: usize = 0x40;
const ICR: usize = 0x44;

const BUSY: u32 = 1 << 3;
const RXFE: u32 = 1 << 4;
const TXFF: u32 = 1 << 5;
const FIFO_8N1: u32 = (0b11 << 5) | (1 << 4);
const UART_TX_RX: u32 = (1 << 9) | (1 << 8) | 1;
const CLEAR_ALL: u32 = 0x7ff;

struct Registers(Mmio<0x48>);

impl uart_tx::Registers for Registers {
  fn full(&self) -> bool { self.0.read::<FR>() & TXFF != 0 }
  fn write_byte(&self, byte: u8) { self.0.write::<DR>(byte as u32); }
  fn mask(&self) -> u32 { self.0.read::<IMSC>() }
  fn set_mask(&self, mask: u32) { self.0.write::<IMSC>(mask); }
  fn status(&self) -> u32 { self.0.read::<MIS>() }
  fn clear(&self, bits: u32) { self.0.write::<ICR>(bits); }
}

pub struct PL011Uart {
  registers: Registers,
  rx: BootLock<RxQueue<256>>,
}

impl PL011Uart {
  pub const COMPATIBLE: &'static str = "BCM PL011 UART";

  /// # Safety
  /// The caller must provide the uniquely owned PL011 register block.
  pub const unsafe fn new(mmio_start_addr: usize) -> Self {
    Self {
      registers: Registers(unsafe { Mmio::new(mmio_start_addr) }),
      rx: BootLock::new(RxQueue::new()),
    }
  }

  /// Set up baud rate and characteristics
  /// 
  /// This results in 8N1 and 921_600 baud
  /// The calculation for the BRD is (we set the clocks to 48 MHz in config.txt): `(48_000_000 / 16) / 921_600 = 3.2552083`
  /// This means `3` (the integer part) goes into `IBRD`
  /// The `FBRD` calculation (according to the PL011 Technical Reference Manual) is: `INTEGER((0.2552083 * 64) + 0.5) = 16`
  /// So the generated baud rate divisor is `3 + 16/64 = 3.25` - which results in a generated baud rate of `48_000_000 / (16 * 3.25) = 923_077`
  fn configure(&self) {
    let regs = &self.registers.0;
    regs.write::<IMSC>(0);
    self.flush();
    regs.write::<CR>(0);
    regs.write::<ICR>(CLEAR_ALL);

    // LCR_H latches both divisor registers, so it must be written last.
    regs.write::<IBRD>(3);
    regs.write::<FBRD>(16);
    regs.write::<LCR_H>(FIFO_8N1);
    regs.write::<CR>(UART_TX_RX);
  }

  pub fn enable_rx_irq(&self) {
    let regs = &self.registers.0;
    regs.write::<IFLS>(uart_tx::thresholds(regs.read::<IFLS>()));
    regs.write::<IMSC>(regs.read::<IMSC>() | RX_INTERRUPTS);
  }

  fn try_read(&self) -> Option<u8> {
    if self.registers.0.read::<FR>() & RXFE != 0 { return None; }
    Some(self.registers.0.read::<DR>() as u8)
  }

  pub(crate) fn try_tx(&self, byte: u8) -> bool {
    uart_tx::try_tx(&self.registers, byte)
  }

  pub(crate) fn arm_tx(&self) -> bool {
    Local.with_masked(|| uart_tx::arm(&self.registers))
  }

  pub(crate) fn disarm_tx(&self) {
    Local.with_masked(|| uart_tx::disarm(&self.registers));
  }

  /// Return (RX queued, TX ready) after releasing the queue lock.
  pub(crate) fn handle_irq(&self) -> (bool, bool) {
    uart_tx::service(&self.registers, |status| {
      self.rx.lock(|queue| {
        queue.service(status, |pending| self.registers.0.write::<ICR>(pending), || self.try_read());
        !queue.is_empty()
      })
    })
  }

  /// Block execution until the last buffered character has been physically put in the TX wire
  fn flush(&self) {
    // Spin until the busy bit is cleared
    while self.registers.0.read::<FR>() & BUSY != 0 {
      cpu::nop();
    }
  }

}

// TX belongs to foreground code. The IRQ only reads DR and never needs this writer.
impl fmt::Write for &PL011Uart {
  fn write_str(&mut self, s: &str) -> fmt::Result {
    // Boot and panic diagnostics remain synchronous; scheduled echo never spins.
    for c in s.chars() {
      while !console::interface::Write::try_write_char(*self, c) { cpu::nop(); }
    }
    Ok(())
  }
}

use synchronization::interface::Mutex;

impl driver::interface::DeviceDriver for PL011Uart {
  fn compatible(&self) -> &'static str {
    Self::COMPATIBLE
  }

  unsafe fn init(&self) -> Result<(), &'static str> {
    self.configure();

    Ok(())
  }
}

impl console::interface::Write for PL011Uart {
  fn try_write_char(&self, c: char) -> bool {
    self.try_tx(c as u8)
  }

  fn write_fmt(&self, args: core::fmt::Arguments) -> fmt::Result {
    let mut writer = self;
    fmt::Write::write_fmt(&mut writer, args)
  }
}

impl console::interface::Read for PL011Uart {
  fn try_read_char(&self) -> Option<char> {
    Local.with_masked(|| self.rx.lock(|queue| queue.pop()))
  }

  fn clear_rx(&self) {
    Local.with_masked(|| {
      self.rx.lock(|queue| queue.clear());
      while self.try_read().is_some() {}
    });
  }
}

impl console::interface::Statistics for PL011Uart {}
impl console::interface::All for PL011Uart {}
