// SPDX-License-Identifier: MIT OR Apache-2.0

//! Boot-core interrupt controllers. The register backend is substituted in host tests.

use crate::interrupt::InterruptController;

pub(super) trait Registers {
  fn read(&self, addr: usize) -> u32;
  fn write(&self, addr: usize, value: u32);
  fn sync(&self);
}

#[cfg(not(test))]
struct Mmio;

#[cfg(not(test))]
impl Registers for Mmio {
  // Only constructed here, for the aligned controller registers in the BSP device mapping.
  fn read(&self, addr: usize) -> u32 { unsafe { (addr as *const u32).read_volatile() } }
  fn write(&self, addr: usize, value: u32) { unsafe { (addr as *mut u32).write_volatile(value) } }
  fn sync(&self) { aarch64_cpu::asm::barrier::dsb(aarch64_cpu::asm::barrier::SY); }
}

#[cfg(not(test))]
pub(super) fn controller() -> impl InterruptController {
  #[cfg(feature = "bsp_rpi3")]
  { bcm::Bcm(Mmio) }
  #[cfg(feature = "bsp_rpi4")]
  { gic::Gic(Mmio) }
}

#[cfg(any(test, feature = "bsp_rpi3"))]
pub(super) mod bcm {
  use super::*;

  pub const BASE: usize = 0x3f00_b200;
  pub const GPU_ROUTING: usize = 0x4000_000c;
  const CORE0_TIMER_CONTROL: usize = 0x4000_0040;
  const CNTPNSIRQ: u32 = 1 << 1;
  const CORE0_IRQ_SOURCE: usize = 0x4000_0060;
  const GPU_IRQ: u32 = 1 << 8;
  const PENDING_2: usize = BASE + 0x08;
  const ENABLE_2: usize = BASE + 0x14;
  const UART: u32 = 1 << (57 - 32);

  pub struct Bcm<R>(pub R);

  impl<R: Registers> InterruptController for Bcm<R> {
    fn enable_sources(&self) {
      // Inherit no GPU IRQ enables from firmware; route the GPU IRQ to core 0.
      self.0.write(BASE + 0x1c, u32::MAX);
      self.0.write(BASE + 0x20, u32::MAX);
      self.0.write(BASE + 0x24, 0xff);
      self.0.sync();
      // Route only the non-secure EL1 physical timer to core 0 as an IRQ.
      self.0.write(CORE0_TIMER_CONTROL, CNTPNSIRQ);
      self.0.write(GPU_ROUTING, self.0.read(GPU_ROUTING) & !3);
      self.0.sync();
      self.0.write(ENABLE_2, UART);
      self.0.sync();
    }

    fn dispatch(&self, uart: impl FnOnce(), timer: impl FnOnce()) -> Result<(), u32> {
      let local = self.0.read(CORE0_IRQ_SOURCE);
      let unknown = local & !(GPU_IRQ | CNTPNSIRQ);
      if unknown != 0 { return Err(unknown); }
      // Both level sources may be asserted in the same snapshot.
      if local & CNTPNSIRQ != 0 { timer(); }
      if local & GPU_IRQ != 0 {
        self.0.sync();
        let pending = self.0.read(PENDING_2);
        if pending & UART != 0 {
          self.0.sync();
          uart();
        } else {
          let basic = self.0.read(BASE);
          if basic != 0 || pending != 0 { return Err(basic | pending); }
        }
      }
      // No EOI register. Deassert both peripheral sources before ERET.
      self.0.sync();
      Ok(())
    }
  }
}

#[cfg(any(test, feature = "bsp_rpi4"))]
pub(super) mod gic {
  use super::*;

  pub const DIST: usize = 0xff84_1000;
  pub const CPU: usize = 0xff84_2000;
  // BCM2711 UART0 uses SPI 121. The GIC's first 32 IDs are SGIs and PPIs.
  const UART: usize = 32 + 121;
  const CNTPNSIRQ: usize = 30; // PPI 14, banked per CPU
  const BANK: usize = (UART / 32) * 4;
  const BIT: u32 = 1 << (UART % 32);

  pub struct Gic<R>(pub R);

  impl<R: Registers> InterruptController for Gic<R> {
    fn enable_sources(&self) {
      let io = &self.0;
      io.write(CPU, 0);
      io.write(DIST, 0);
      io.sync();
      // Disable inherited PPIs and SPIs. GICD_TYPER gives the last implemented bank.
      for bank in 0..=(io.read(DIST + 4) & 31) as usize {
        io.write(DIST + 0x180 + bank * 4, u32::MAX);
      }
      io.write(DIST + 0x280, 1 << CNTPNSIRQ);
      io.write(DIST + 0x280 + BANK, BIT); // clear stale pending state
      let config = DIST + 0xc00 + (UART / 16) * 4;
      io.write(config, io.read(config) & !(2 << (2 * (UART % 16)))); // level-sensitive
      // PPIs are private: program priority, never their read-only target byte.
      for (id, base, value) in [(CNTPNSIRQ, 0x400, 0x40), (UART, 0x400, 0x80), (UART, 0x800, 1)] {
        let addr = DIST + base + (id & !3);
        let shift = (id % 4) * 8;
        io.write(addr, (io.read(addr) & !(0xff << shift)) | (value << shift));
      }
      io.write(DIST + 0x100, 1 << CNTPNSIRQ);
      io.write(DIST + 0x100 + BANK, BIT);
      io.write(CPU + 4, 0xff); // priority mask
      io.sync();
      io.write(DIST, 1);
      io.write(CPU, 1);
      io.sync();
    }

    fn dispatch(&self, uart: impl FnOnce(), timer: impl FnOnce()) -> Result<(), u32> {
      let token = self.0.read(CPU + 0x0c); // IAR acknowledges exactly once
      let id = token & 0x3ff;
      if id >= 1020 { return Ok(()); } // special IDs must not receive EOI
      let result = if id == CNTPNSIRQ as u32 {
        timer();
        Ok(())
      } else if id == UART as u32 {
        uart();
        Ok(())
      } else {
        Err(id)
      };
      self.0.sync();
      self.0.write(CPU + 0x10, token); // EOIR needs the complete acknowledgement
      self.0.sync();
      result
    }
  }
}
