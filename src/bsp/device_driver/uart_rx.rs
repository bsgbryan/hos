// SPDX-License-Identifier: MIT OR Apache-2.0

//! Fixed-capacity receive queue. The ISR produces bytes, foreground code consumes them.

// PL011 RX and receive-timeout bits are shared by IMSC, MIS and ICR.
pub const RX_TIMEOUT: u32 = 1 << 6;
pub const RX_INTERRUPTS: u32 = (1 << 4) | RX_TIMEOUT;
// Bound IRQ latency even if input keeps arriving while the FIFO is drained.
const MAX_BATCH: usize = 32;

pub struct RxQueue<const N: usize> {
  bytes: [u8; N],
  head: usize,
  len: usize,
  dropped: usize,
}

impl<const N: usize> Default for RxQueue<N> {
  fn default() -> Self { Self::new() }
}

impl<const N: usize> RxQueue<N> {
  pub const fn new() -> Self {
    assert!(N.is_power_of_two());
    Self { bytes: [0; N], head: 0, len: 0, dropped: 0 }
  }

  /// Clear only timeout before draining. RX is level-sensitive: leaving it
  /// asserted allows another IRQ if the FIFO is still full after this batch.
  pub fn service(&mut self, status: u32, clear: impl FnOnce(u32), mut read: impl FnMut() -> Option<u8>) {
    let pending = status & RX_INTERRUPTS;
    if pending == 0 { return; }
    if pending & RX_TIMEOUT != 0 { clear(RX_TIMEOUT); }
    for _ in 0..MAX_BATCH {
      let Some(byte) = read() else { break; };
      if self.len == N {
        self.dropped = self.dropped.saturating_add(1);
      } else {
        self.bytes[(self.head + self.len) & (N - 1)] = byte;
        self.len += 1;
      }
    }
  }

  pub fn is_empty(&self) -> bool { self.len == 0 }

  pub fn pop(&mut self) -> Option<char> {
    if self.is_empty() { return None; }
    let byte = self.bytes[self.head];
    self.head = (self.head + 1) & (N - 1);
    self.len -= 1;
    Some(if byte == b'\r' { '\n' } else { byte as char })
  }

  pub fn clear(&mut self) { self.len = 0; }

  #[cfg(any(test, feature = "uart_trial"))]
  pub fn dropped(&self) -> usize { self.dropped }
}
