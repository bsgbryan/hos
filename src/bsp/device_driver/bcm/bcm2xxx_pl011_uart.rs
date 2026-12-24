// SPDX-License-Identifier: MIT OR Apache-2.0
//
// Copyright (c) 2018-2023 Andre Richter <andre.o.richter@gmail.com>
// Copyright (c) 2025 Bryan Maynard <bsgbryan@gmail.com>
// Modified for HOS; based on Rust Raspberry Pi OS Tutorials.

//! HOS core-0 serial endpoint. Arm PrimeCell UART (PL011) TRM, DDI 0183G,
//! ch. 2 (baud generation and interrupts), ch. 3 (UART register descriptions,
//! programming UARTCR and the combined UARTLCR_H/IBRD/FBRD latch).
//! BCM2711 ARM Peripherals §11: UART0 is the header's PL011, not the mini UART.

use crate::{
  bsp::device_driver::{common::Mmio, uart_rx::{RxQueue, RX_INTERRUPTS}, uart_tx::{self, Registers as _}},
  console::interface::All,
  driver::interface::DeviceDriver,
  exception::asynchronous::Local,
  interrupt::LocalIrq,
  synchronization::{BootLock, interface::Mutex},
};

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

// Round the entire divisor in units of 1/64, so fraction carry is automatic.
// UARTCLK / (16 * baud) * 64. Reject a divisor outside the PL011 range.
const fn divisor(clock: u32, baud: u32) -> u32 {
  assert!(baud != 0, "zero PL011 baud");
  let scaled = (4 * clock as u64 + baud as u64 / 2) / baud as u64;
  assert!(scaled >= 64 && scaled <= 65535 * 64, "PL011 divisor out of range");
  scaled as u32
}

impl Registers {
  fn start(&self) {
    // HOS firmware contract: UARTCLK is 48 MHz. Actual rate: ~923077 baud.
    const RATE: u32 = divisor(48_000_000, 921_600);
    self.set_mask(0);
    // Drain firmware output before disabling: BUSY includes queued bytes,
    // which could otherwise remain stranded while the transmitter is off.
    while self.0.read::<FR>() & BUSY != 0 { crate::cpu::nop(); }
    self.0.write::<CR>(0);
    self.0.write::<LCR_H>(0); // clear FEN to flush inherited FIFO state
    self.clear(CLEAR_ALL);
    self.0.write::<IBRD>(RATE >> 6);
    self.0.write::<FBRD>(RATE & 63);
    self.0.write::<LCR_H>(FIFO_8N1); // commit both halves before UARTEN
    self.0.write::<CR>(UART_TX_RX);
  }

  fn receive(&self) -> Option<u8> {
    if self.0.read::<FR>() & RXFE != 0 { return None; }
    // UARTDR[11:8] are error flags, not payload.
    let word = self.0.read::<DR>();
    #[cfg(feature = "uart_trial")]
    crate::runtime::trial::COUNTERS.received(word);
    Some(word as u8)
  }
}

pub struct PL011Uart {
  registers: Registers,
  rx: BootLock<RxQueue<256>>,
}

impl DeviceDriver for PL011Uart {
  fn compatible(&self) -> &'static str { "BCM PL011 UART" }

  unsafe fn init(&self) -> Result<(), &'static str> {
    self.registers.start();
    Ok(())
  }
}

impl PL011Uart {
  /// # Safety
  /// Supply a uniquely owned device mapping. Core 0 owns foreground I/O
  /// and IRQ dispatch; local IRQ exclusion does not serialize other cores.
  pub const unsafe fn new(base: usize) -> Self {
    Self { registers: Registers(unsafe { Mmio::new(base) }), rx: BootLock::new(RxQueue::new()) }
  }

  /// Boot only, before the interrupt controller is unmasked.
  pub fn enable_rx_irq(&self) {
    let port = &self.registers;
    port.0.write::<IFLS>(uart_tx::thresholds(port.0.read::<IFLS>()));
    port.set_mask(port.mask() | RX_INTERRUPTS);
  }

  pub(crate) fn try_tx(&self, byte: u8) -> bool {
    uart_tx::try_tx(&self.registers, byte)
  }

  #[cfg(feature = "uart_trial")]
  pub(crate) fn drops(&self) -> usize {
    Local.with_masked(|| self.rx.lock(|queue| queue.dropped()))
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
        queue.service(status, |pending| self.registers.clear(pending), || self.registers.receive());
        !queue.is_empty()
      })
    })
  }
}

impl All for PL011Uart {
  fn try_write_char(&self, c: char) -> bool { self.try_tx(c as u8) }

  fn try_read_char(&self) -> Option<char> {
    Local.with_masked(|| self.rx.lock(|queue| queue.pop()))
  }

  fn clear_rx(&self) {
    Local.with_masked(|| {
      self.rx.lock(|queue| queue.clear());
      // Discard at most one maximum PL011 FIFO. Continuous input must not
      // prevent boot from reaching IRQ enable; later arrivals belong to RX.
      for _ in 0..32 {
        if self.registers.receive().is_none() { break; }
      }
    });
  }
}

#[cfg(test)]
mod tests {
  use super::divisor;

  #[test]
  fn rate_rounds_across_integer_boundary_and_accepts_limits() {
    assert_eq!(divisor(48_000_000, 921_600), 3 * 64 + 16);
    assert_eq!(divisor(3199, 100), 128);
    assert_eq!(divisor(16, 1), 64);
    assert_eq!(divisor(16 * 65535, 1), 65535 * 64);
  }

  #[test]
  #[should_panic(expected = "zero PL011 baud")]
  fn rejects_zero_rate() { divisor(1, 0); }

  #[test]
  #[should_panic(expected = "PL011 divisor out of range")]
  fn rejects_unrepresentable_rate() { divisor(u32::MAX, 1); }
}
