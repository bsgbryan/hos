// SPDX-License-Identifier: MIT OR Apache-2.0
//
// Copyright (c) 2018-2023 Andre Richter <andre.o.richter@gmail.com>
// Copyright (c) 2025 Bryan Maynard <bsgbryan@gmail.com>
// Modified for HOS; based on Rust Raspberry Pi OS Tutorials.

//! PL011 UART driver

use core::fmt;

use tock_registers::{
  interfaces::{
    Readable,
    Writeable,
  },
  register_bitfields,
  register_structs,
  registers::{
    ReadOnly,
    ReadWrite,
    WriteOnly,
  },
};

use crate::{
  bsp::device_driver::{common::MMIODerefWrapper, uart_rx::{RxQueue, RX_INTERRUPTS}, uart_tx},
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

register_bitfields! {
  u32,

  /// Flag Register
  FR [
    /// Transmit FIFO empty
    /// The meaning of this bit depends of the state of the LCR_H::FEN bit
    /// - If FIFO is disabled, this bit (the TXFE bit) is set when the transmit holding register is empty
    /// - If FIFO is enabled, this bit (the TXFE bit) is set when the transmit FIFO is empty
    /// - This bit not indicate if there is data in the transmit shift register
    TXFE OFFSET(7) NUMBITS(1) [],

    /// Transmit FIFO full
    /// The meaning if this bit depends on the state of the LCR_H::FEN bit
    /// - If FIFO is disabled, this bit (the TXFF bit) is set when the transmit holding register is full
    /// - If FIFO is enabled, this bit (the TXFF bit) is set the transmit FIFO is full
    TXFF OFFSET(5) NUMBITS(1) [],

    /// Recieve FIFO empty
    /// The meaning of this bit depends of the state of the LCR_H::FEN bit
    /// - If FIFO is disabled, this bit (the RXFE bit) is set when the receive holding register is empty
    /// - If FIFO is enabled, this bit (the RXFE bit) is set when the recieve FIFO is empty
    RXFE OFFSET(4) NUMBITS(1) [],

    /// UART busy
    /// IF this bit is set to 1 the UART is busy transmitting data
    /// This bit remains set until the complete byte, including all the stop bits, has been sent from the shift register
    /// This bit is set as soon as the transmit FIFO becomes non-empty - regardless of whether the UART is enabled or not
    BUSY OFFSET(3) NUMBITS(1) [],
  ],

  /// Integer Baud Rate Divisor
  IBRD [
    /// The value
    BAUD_DIVINT OFFSET(0) NUMBITS(16) []
  ],

  /// Fractional Baud Rate Divisor
  FBRD [
    /// The value
    BAUD_DIVFRAC OFFSET(0) NUMBITS(6) []
  ],

  /// Line Control Register
  LCR_H [
    /// Word length
    /// These bits indicate the number of data bits transmitted or received in a frame
    #[allow(clippy::enum_variant_names)]
    WLEN OFFSET(5) NUMBITS(2) [
      FiveBit  = 0b00,
      SixBit   = 0b01,
      SevenBit = 0b10,
      EightBit = 0b11
    ],

    /// Enable FIFO
    /// 0 = FIFO is disabled
    /// 1 = FIFO is enabled
    FEN OFFSET(4) NUMBITS(1) [
      FifoDisabled = 0,
      FifoEnabled  = 1
    ]
  ],

  /// Control Register
  CR [
    /// Receive enabled
    /// When this is set to 1 the receive section of the UART is enabled
    /// Data reception occurs for either UART signals or SIR signals, depending of the setting of the SIREN bit
    /// When the UART is disabled in the middle of reception it completes the current character before stopping
    RXE OFFSET(9) NUMBITS(1) [
      Disabled = 0,
      Enabled = 1
    ],

    /// Transmit enabled
    /// If this bit is set to 1 the transmit section of the UART is enabled
    /// Data transmission occurs for either UART signals or SIR signals, depending on the setting of the SIREN bit
    /// When the UART is disabled in the middle of transmission it completes the current character before stopping
    TXE OFFSET(8) NUMBITS(1) [
      Disabled = 0,
      Enabled = 1
    ],

    /// UART enabled
    /// 0 = UART is disabled: If the UART is disabled in the middle of transmission or reception it completes the cirrent character before stopping
    /// 1 = UART is enabled: Data transmission and reception occurs for either UART or SIR signals, depending on the setting of the SIREN bit
    UARTEN OFFSET(0) NUMBITS(1) [
      Disabled = 0,
      Enabled = 1
    ]
  ],

  /// Interrupt Clear Register
  ICR [
    /// Meta field for all pending interrupts
    ALL OFFSET(0) NUMBITS(11) []
  ]
}

register_structs! {
  #[allow(non_snake_case)]
  pub RegisterBlock {
    (0x00 => DR: ReadWrite<u32>),
    (0x04 => _reserved1),
    (0x18 => FR: ReadOnly<u32, FR::Register>),
    (0x1c => _reserved2),
    (0x24 => IBRD: WriteOnly<u32, IBRD::Register>),
    (0x28 => FBRD: WriteOnly<u32, FBRD::Register>),
    (0x2c => LCR_H: WriteOnly<u32, LCR_H::Register>),
    (0x30 => CR: WriteOnly<u32, CR::Register>),
    (0x34 => IFLS: ReadWrite<u32>),
    (0x38 => IMSC: ReadWrite<u32>),
    (0x3c => _reserved3),
    (0x40 => MIS: ReadOnly<u32>),
    (0x44 => ICR: WriteOnly<u32, ICR::Register>),
    (0x48 => @END),
  }
}

impl uart_tx::Registers for RegisterBlock {
  fn full(&self) -> bool { self.FR.matches_all(FR::TXFF::SET) }
  fn write_byte(&self, byte: u8) { self.DR.set(byte as u32); }
  fn mask(&self) -> u32 { self.IMSC.get() }
  fn set_mask(&self, mask: u32) { self.IMSC.set(mask); }
  fn status(&self) -> u32 { self.MIS.get() }
  fn clear(&self, bits: u32) { self.ICR.set(bits); }
}

type Registers = MMIODerefWrapper<RegisterBlock>;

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
      registers: unsafe { Registers::new(mmio_start_addr) },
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
    self.registers.IMSC.set(0);
    self.flush();

    // Turn the UART off temporarily
    self.registers.CR.set(0);

    // Clear all pending interrupts
    self.registers.ICR.write(ICR::ALL::SET);

    // From the PL011 Technical Reference Manual:
    // The LCR_H, IBRD, and FBRD registers form the single 30-bit wide LCR Register that is updated on a single write strobe generated by a LCR_H write
    // So to internally update the contents fothe IBRD or FBRD an LCR_H write must always be performed at the end
    self.registers.IBRD.write(IBRD::BAUD_DIVINT.val(3));
    self.registers.FBRD.write(FBRD::BAUD_DIVFRAC.val(16));
    self.registers.LCR_H.write(
      LCR_H::WLEN::EightBit
      +
      LCR_H::FEN::FifoEnabled
    );

    // Turn the UART on
    self.registers.CR.write(
      CR::UARTEN::Enabled
      +
      CR::TXE::Enabled
      +
      CR::RXE::Enabled
    );
  }

  pub fn enable_rx_irq(&self) {
    self.registers.IFLS.set(uart_tx::thresholds(self.registers.IFLS.get()));
    self.registers.IMSC.set(self.registers.IMSC.get() | RX_INTERRUPTS);
  }

  fn try_read(&self) -> Option<u8> {
    if self.registers.FR.matches_all(FR::RXFE::SET) { return None; }
    Some(self.registers.DR.get() as u8)
  }

  pub(crate) fn try_tx(&self, byte: u8) -> bool {
    uart_tx::try_tx(&*self.registers, byte)
  }

  pub(crate) fn arm_tx(&self) -> bool {
    Local.with_masked(|| uart_tx::arm(&*self.registers))
  }

  pub(crate) fn disarm_tx(&self) {
    Local.with_masked(|| uart_tx::disarm(&*self.registers));
  }

  /// Return (RX queued, TX ready) after releasing the queue lock.
  pub(crate) fn handle_irq(&self) -> (bool, bool) {
    uart_tx::service(&*self.registers, |status| {
      self.rx.lock(|queue| {
        queue.service(status, |pending| self.registers.ICR.set(pending), || self.try_read());
        !queue.is_empty()
      })
    })
  }

  /// Block execution until the last buffered character has been physically put in the TX wire
  fn flush(&self) {
    // Spin until the busy bit is cleared
    while self.registers.FR.matches_all(FR::BUSY::SET) {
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
