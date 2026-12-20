// SPDX-License-Identifier: MIT OR Apache-2.0

//! Boot-core interrupt controllers and targeted boot and worker IPIs.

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

#[cfg(all(not(test), feature = "bsp_rpi3"))]
use bcm::Bcm as Controller;
#[cfg(all(not(test), feature = "bsp_rpi4"))]
use gic::Gic as Controller;

#[cfg(not(test))]
pub(super) fn controller() -> impl InterruptController { Controller(Mmio) }

/// Run on the worker with IRQs masked before advertising it as ready.
#[cfg(not(test))]
pub(crate) fn enable_worker(core: usize) { Controller(Mmio).enable_worker(core); }

#[cfg(not(test))]
pub(crate) fn send_ipi(core: usize) { Controller(Mmio).send_ipi(core); }

/// Wake core 0 after publishing READY. Dispatch only acknowledges the notification.
#[cfg(not(test))]
pub(crate) fn notify_boot() { Controller(Mmio).notify_boot(); }

#[cfg(not(test))]
pub(crate) fn handle_worker_irq(core: usize) -> Result<(), u32> {
  Controller(Mmio).handle_worker_irq(core)
}

fn check_worker(core: usize) { assert!((1..=3).contains(&core), "invalid worker core"); }

fn notify(io: &impl Registers, addr: usize, value: u32) {
  io.sync(); // Publish work before ringing the doorbell.
  io.write(addr, value);
  io.sync();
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

  const CORE0_MAILBOX_CONTROL: usize = 0x4000_0050;
  const CORE0_MAILBOX0_SET: usize = 0x4000_0080;
  const CORE0_MAILBOX0_CLEAR: usize = 0x4000_00c0;
  const MAILBOX0_IRQ: u32 = 1 << 4;

  pub struct Bcm<R>(pub R);

  impl<R: Registers> Bcm<R> {
    pub(crate) fn enable_worker(&self, core: usize) {
      check_worker(core);
      self.0.write(CORE0_TIMER_CONTROL + 4 * core, 0);
      self.enable_mailbox(core);
    }

    fn enable_mailbox(&self, core: usize) {
      self.0.write(CORE0_MAILBOX0_CLEAR + 16 * core, u32::MAX);
      self.0.sync();
      self.0.write(CORE0_MAILBOX_CONTROL + 4 * core, 1);
      self.0.sync();
    }

    pub(crate) fn send_ipi(&self, core: usize) {
      check_worker(core);
      notify(&self.0, CORE0_MAILBOX0_SET + 16 * core, 1);
    }

    pub(crate) fn notify_boot(&self) {
      notify(&self.0, CORE0_MAILBOX0_SET, 1);
    }

    fn acknowledge_mailbox(&self, core: usize, local: u32) {
      if local & MAILBOX0_IRQ != 0 {
        let clear = CORE0_MAILBOX0_CLEAR + 16 * core;
        let pending = self.0.read(clear);
        self.0.sync();
        self.0.write(clear, pending);
        self.0.sync();
      }
    }

    pub(crate) fn handle_worker_irq(&self, core: usize) -> Result<(), u32> {
      check_worker(core);
      let local = self.0.read(CORE0_IRQ_SOURCE + 4 * core);
      self.acknowledge_mailbox(core, local);
      let unknown = local & !MAILBOX0_IRQ;
      if unknown != 0 { return Err(unknown); }
      Ok(())
    }
  }

  impl<R: Registers> InterruptController for Bcm<R> {
    fn enable_sources(&self) {
      // Inherit no GPU IRQ enables from firmware; route the GPU IRQ to core 0.
      self.0.write(BASE + 0x1c, u32::MAX);
      self.0.write(BASE + 0x20, u32::MAX);
      self.0.write(BASE + 0x24, 0xff);
      self.0.sync();
      self.enable_mailbox(0);
      // Route only the non-secure EL1 physical timer to core 0 as an IRQ.
      self.0.write(CORE0_TIMER_CONTROL, CNTPNSIRQ);
      self.0.write(GPU_ROUTING, self.0.read(GPU_ROUTING) & !3);
      self.0.sync();
      self.0.write(ENABLE_2, UART);
      self.0.sync();
    }

    fn dispatch(&self, uart: impl FnOnce(), timer: impl FnOnce()) -> Result<(), u32> {
      let local = self.0.read(CORE0_IRQ_SOURCE);
      self.acknowledge_mailbox(0, local);
      if local == MAILBOX0_IRQ { return Ok(()); } // Mailbox clear is already synchronized.
      let unknown = local & !(GPU_IRQ | CNTPNSIRQ | MAILBOX0_IRQ);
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

  const IPI: u32 = 1;
  const IPI_SHIFT: u32 = IPI * 8; // SGI 1 is byte 1 in both banked words.

  pub struct Gic<R>(pub R);

  impl<R: Registers> Gic<R> {
    pub(crate) fn enable_worker(&self, core: usize) {
      check_worker(core);
      let io = &self.0;
      io.write(CPU, 0);
      io.sync();
      // Only banked distributor registers: SGIs are permanently enabled.
      io.write(DIST + 0x180, 0xffff_0000); // disable inherited PPIs
      self.configure_ipi();
      io.write(CPU + 4, 0xff);
      io.sync();
      io.write(CPU, 1);
      io.sync();
    }

    fn configure_ipi(&self) {
      let io = &self.0;
      io.write(DIST + 0xf10, 0xff << IPI_SHIFT); // CPENDSGIR0: all senders of SGI 1
      let priorities = io.read(DIST + 0x400);
      io.write(DIST + 0x400, (priorities & !(0xff << IPI_SHIFT)) | (0x40 << IPI_SHIFT));
    }

    pub(crate) fn send_ipi(&self, core: usize) {
      check_worker(core);
      self.send_sgi(core);
    }

    pub(crate) fn notify_boot(&self) { self.send_sgi(0); }

    fn send_sgi(&self, core: usize) {
      notify(&self.0, DIST + 0xf00, (1 << (16 + core)) | IPI);
    }

    pub(crate) fn handle_worker_irq(&self, core: usize) -> Result<(), u32> {
      check_worker(core);
      self.service(|id| if id == IPI { Ok(()) } else { Err(id) })
    }

    fn service(&self, handle: impl FnOnce(u32) -> Result<(), u32>) -> Result<(), u32> {
      let token = self.0.read(CPU + 0x0c); // IAR acknowledges exactly once
      let id = token & 0x3ff;
      if id >= 1020 { return Ok(()); } // special IDs must not receive EOI
      let result = handle(id);
      self.0.sync();
      self.0.write(CPU + 0x10, token); // Preserve the SGI sender in the complete token.
      self.0.sync();
      result
    }
  }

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
      self.configure_ipi();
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
      self.service(|id| {
        if id == CNTPNSIRQ as u32 { timer(); }
        else if id == UART as u32 { uart(); }
        else if id != IPI { return Err(id); }
        Ok(())
      })
    }
  }
}
